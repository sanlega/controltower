//! Notifications: ntfy, Telegram and generic webhooks, triggered by device state changes,
//! failed bulk operations and failed scheduled tasks. Channel secrets are AES-GCM encrypted.

use std::time::Duration;

use axum::Json;
use axum::extract::{Path, State};
use axum::http::StatusCode;
use serde::Deserialize;
use serde_json::{Value, json};

use crate::app::AppState;
use crate::audit;
use crate::auth::AuthUser;
use crate::db::now;
use crate::error::{ApiError, ApiResult};

pub const EVENTS: [&str; 5] = [
    "device_down",
    "device_up",
    "power_change",
    "bulk_failed",
    "task_failed",
];
const KINDS: [&str; 3] = ["ntfy", "telegram", "webhook"];

#[derive(sqlx::FromRow)]
struct Channel {
    id: String,
    kind: String,
    name: String,
    target: String,
    secret_enc: Option<Vec<u8>>,
    events: String,
    enabled: bool,
}

impl Channel {
    fn to_json(&self) -> Value {
        json!({
            "id": self.id, "kind": self.kind, "name": self.name, "target": self.target,
            "events": serde_json::from_str::<Value>(&self.events).unwrap_or(json!([])),
            "enabled": self.enabled, "has_secret": self.secret_enc.is_some(),
        })
    }
}

fn aad(id: &str) -> String {
    format!("notify:{id}")
}

fn client() -> reqwest::Client {
    reqwest::Client::builder()
        .timeout(Duration::from_secs(15))
        .user_agent("amt-control")
        .build()
        .expect("static client config")
}

/// Deliver one message. Errors never include the URL: a Telegram URL carries the bot token.
async fn send(
    st: &AppState,
    ch: &Channel,
    event: &str,
    title: &str,
    body: &str,
) -> Result<(), String> {
    let secret = match &ch.secret_enc {
        Some(enc) => Some(st.crypto.decrypt(enc, &aad(&ch.id))?),
        None => None,
    };
    let http = client();
    let rq = match ch.kind.as_str() {
        "ntfy" => {
            // JSON publishing keeps UTF-8 titles intact (headers would need ASCII).
            let u =
                reqwest::Url::parse(&ch.target).map_err(|_| "URL de ntfy inválida".to_string())?;
            let topic = u.path().trim_matches('/').to_string();
            let mut root = u.clone();
            root.set_path("/");
            let rq = http
                .post(root)
                .json(&json!({ "topic": topic, "title": title, "message": body, "tags": [event] }));
            match &secret {
                Some(tok) => rq.bearer_auth(tok),
                None => rq,
            }
        }
        "telegram" => {
            let tok = secret.ok_or("falta el token del bot")?;
            http.post(format!("https://api.telegram.org/bot{tok}/sendMessage"))
                .json(&json!({ "chat_id": ch.target, "text": format!("{title}\n{body}") }))
        }
        _ => {
            let rq = http
                .post(&ch.target)
                .json(&json!({ "event": event, "title": title, "message": body, "at": now() }));
            match &secret {
                Some(tok) => rq.bearer_auth(tok),
                None => rq,
            }
        }
    };
    let r = rq.send().await.map_err(|e| e.without_url().to_string())?;
    if !r.status().is_success() {
        return Err(format!("el servicio respondió {}", r.status()));
    }
    Ok(())
}

/// Fire-and-forget: send `title`/`body` to every enabled channel subscribed to `event`.
pub fn notify(st: &AppState, event: &'static str, title: String, body: String) {
    let st = st.clone();
    tokio::spawn(async move {
        let chans: Vec<Channel> = match sqlx::query_as(
            "SELECT * FROM notification_channels WHERE enabled = 1 AND EXISTS (SELECT 1 FROM json_each(events) WHERE value = ?)",
        )
        .bind(event)
        .fetch_all(&st.db)
        .await
        {
            Ok(c) => c,
            Err(e) => return tracing::warn!(error = %e, "notificaciones: no se pudieron leer los canales"),
        };
        for ch in chans {
            if let Err(e) = send(&st, &ch, event, &title, &body).await {
                tracing::warn!(channel = %ch.name, error = %e, "notificación no enviada");
            }
        }
    });
}

/// Which event (if any) a status change triggers. `prev` = (amt_state, power_state) before the poll.
fn transition(pa: &str, pp: &str, amt: &str, power: &str) -> Option<&'static str> {
    let (was_up, is_up) = (pa == "online", amt == "online");
    if was_up && !is_up {
        Some("device_down")
    } else if !was_up && is_up && pa != "unknown" {
        Some("device_up")
    } else if was_up && is_up && pp != power && pp != "unknown" && power != "unknown" {
        Some("power_change")
    } else {
        None
    }
}

/// Called after every status poll: notify AMT down/up and power changes.
pub async fn on_status_change(
    st: &AppState,
    id: &str,
    prev: Option<(String, String)>,
    amt: &str,
    power: &str,
) {
    let Some((pa, pp)) = prev else { return };
    let Some(event) = transition(&pa, &pp, amt, power) else {
        return;
    };
    let name: String = sqlx::query_scalar("SELECT name FROM devices WHERE id = ?")
        .bind(id)
        .fetch_optional(&st.db)
        .await
        .ok()
        .flatten()
        .unwrap_or_else(|| id.to_string());
    let (title, body) = match event {
        "device_down" => (
            format!("{name}: AMT no responde"),
            format!("Estado AMT: {amt}"),
        ),
        "device_up" => (
            format!("{name}: AMT vuelve a responder"),
            format!("Energía: {power}"),
        ),
        _ => (
            format!("{name}: {pp} → {power}"),
            "Cambio de estado de energía".to_string(),
        ),
    };
    notify(st, event, title, body);
}

// ---------- API ----------

#[derive(Deserialize)]
pub struct ChannelInput {
    kind: Option<String>,
    name: Option<String>,
    target: Option<String>,
    /// Token (ntfy/webhook) or bot token (Telegram). "" clears it; absent keeps it.
    secret: Option<String>,
    events: Option<Vec<String>>,
    enabled: Option<bool>,
}

fn validate(i: &ChannelInput, kind: &str) -> ApiResult<()> {
    if !KINDS.contains(&kind) {
        return Err(ApiError::bad_request(
            "tipo de canal: ntfy, telegram o webhook",
        ));
    }
    if let Some(t) = &i.target {
        let ok = match kind {
            "telegram" => !t.trim().is_empty() && t.len() < 64,
            _ => reqwest::Url::parse(t).is_ok_and(|u| matches!(u.scheme(), "http" | "https")),
        };
        if !ok {
            return Err(ApiError::bad_request(if kind == "telegram" {
                "indica el chat_id de Telegram"
            } else {
                "indica una URL http(s) válida"
            }));
        }
    }
    if i.events
        .as_ref()
        .is_some_and(|e| e.iter().any(|x| !EVENTS.contains(&x.as_str())))
    {
        return Err(ApiError::bad_request(format!(
            "eventos válidos: {}",
            EVENTS.join(", ")
        )));
    }
    if i.name
        .as_ref()
        .is_some_and(|n| n.trim().is_empty() || n.len() > 100)
    {
        return Err(ApiError::bad_request("nombre obligatorio (máx. 100)"));
    }
    Ok(())
}

async fn get_channel(st: &AppState, id: &str) -> ApiResult<Channel> {
    sqlx::query_as("SELECT * FROM notification_channels WHERE id = ?")
        .bind(id)
        .fetch_optional(&st.db)
        .await?
        .ok_or_else(|| ApiError::not_found("canal no encontrado"))
}

pub async fn list(State(st): State<AppState>, _u: AuthUser) -> ApiResult<Json<Value>> {
    let rows: Vec<Channel> =
        sqlx::query_as("SELECT * FROM notification_channels ORDER BY created_at")
            .fetch_all(&st.db)
            .await?;
    Ok(Json(
        json!({ "channels": rows.iter().map(Channel::to_json).collect::<Vec<_>>(), "events": EVENTS }),
    ))
}

pub async fn create(
    State(st): State<AppState>,
    u: AuthUser,
    Json(i): Json<ChannelInput>,
) -> ApiResult<(StatusCode, Json<Value>)> {
    let kind = i.kind.clone().unwrap_or_default();
    validate(&i, &kind)?;
    let (Some(name), Some(target)) = (&i.name, &i.target) else {
        return Err(ApiError::bad_request("nombre y destino son obligatorios"));
    };
    if kind == "telegram" && i.secret.as_deref().unwrap_or("").is_empty() {
        return Err(ApiError::bad_request("Telegram necesita el token del bot"));
    }
    let id = uuid::Uuid::new_v4().to_string();
    let secret = i
        .secret
        .as_deref()
        .filter(|s| !s.is_empty())
        .map(|s| st.crypto.encrypt(s, &aad(&id)));
    let events = serde_json::to_string(
        &i.events
            .clone()
            .unwrap_or_else(|| EVENTS.iter().map(|s| s.to_string()).collect()),
    )
    .unwrap();
    sqlx::query("INSERT INTO notification_channels (id, kind, name, target, secret_enc, events, enabled, created_at) VALUES (?, ?, ?, ?, ?, ?, ?, ?)")
        .bind(&id)
        .bind(&kind)
        .bind(name.trim())
        .bind(target.trim())
        .bind(secret)
        .bind(events)
        .bind(i.enabled.unwrap_or(true))
        .bind(now())
        .execute(&st.db)
        .await?;
    audit::record(
        &st.db,
        Some(&u.username),
        None,
        "notify.create",
        "success",
        None,
        &uuid::Uuid::new_v4().to_string(),
        Some(json!({"kind": kind, "name": name})),
    )
    .await;
    Ok((
        StatusCode::CREATED,
        Json(get_channel(&st, &id).await?.to_json()),
    ))
}

pub async fn update(
    State(st): State<AppState>,
    u: AuthUser,
    Path(id): Path<String>,
    Json(i): Json<ChannelInput>,
) -> ApiResult<Json<Value>> {
    let old = get_channel(&st, &id).await?;
    validate(&i, &old.kind)?;
    let events = i.events.as_ref().map(|e| serde_json::to_string(e).unwrap());
    sqlx::query("UPDATE notification_channels SET name = COALESCE(?, name), target = COALESCE(?, target), events = COALESCE(?, events), enabled = COALESCE(?, enabled) WHERE id = ?")
        .bind(i.name.as_deref().map(str::trim))
        .bind(i.target.as_deref().map(str::trim))
        .bind(events)
        .bind(i.enabled)
        .bind(&id)
        .execute(&st.db)
        .await?;
    if let Some(s) = &i.secret {
        let enc = (!s.is_empty()).then(|| st.crypto.encrypt(s, &aad(&id)));
        sqlx::query("UPDATE notification_channels SET secret_enc = ? WHERE id = ?")
            .bind(enc)
            .bind(&id)
            .execute(&st.db)
            .await?;
    }
    audit::record(
        &st.db,
        Some(&u.username),
        None,
        "notify.update",
        "success",
        None,
        &uuid::Uuid::new_v4().to_string(),
        Some(json!({"name": old.name})),
    )
    .await;
    Ok(Json(get_channel(&st, &id).await?.to_json()))
}

pub async fn delete(
    State(st): State<AppState>,
    u: AuthUser,
    Path(id): Path<String>,
) -> ApiResult<StatusCode> {
    let old = get_channel(&st, &id).await?;
    sqlx::query("DELETE FROM notification_channels WHERE id = ?")
        .bind(&id)
        .execute(&st.db)
        .await?;
    audit::record(
        &st.db,
        Some(&u.username),
        None,
        "notify.delete",
        "success",
        None,
        &uuid::Uuid::new_v4().to_string(),
        Some(json!({"name": old.name})),
    )
    .await;
    Ok(StatusCode::NO_CONTENT)
}

/// POST /notifications/channels/{id}/test — send a test message now and report the result.
pub async fn test(
    State(st): State<AppState>,
    _u: AuthUser,
    Path(id): Path<String>,
) -> ApiResult<Json<Value>> {
    let ch = get_channel(&st, &id).await?;
    send(&st, &ch, "test", "AMT Control", "Notificación de prueba")
        .await
        .map_err(|e| {
            ApiError::new(
                StatusCode::BAD_GATEWAY,
                "notify_failed",
                format!("no se pudo enviar: {e}"),
            )
        })?;
    Ok(Json(json!({ "ok": true })))
}

#[cfg(test)]
mod tests {
    use super::transition;

    #[test]
    fn status_transitions() {
        assert_eq!(
            transition("online", "on", "timeout", "unknown"),
            Some("device_down")
        );
        assert_eq!(
            transition("timeout", "unknown", "online", "on"),
            Some("device_up")
        );
        // First poll after start/creation is not a recovery.
        assert_eq!(transition("unknown", "unknown", "online", "on"), None);
        assert_eq!(
            transition("online", "on", "online", "off"),
            Some("power_change")
        );
        assert_eq!(transition("online", "on", "online", "on"), None);
        assert_eq!(transition("timeout", "unknown", "offline", "unknown"), None);
    }
}
