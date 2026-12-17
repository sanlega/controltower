//! Device operations shared by the per-device API, the poller and bulk operations.

use std::time::{Duration, Instant};

use axum::Json;
use axum::extract::{Path, Query, State};
use serde::Deserialize;
use serde_json::{Value, json};

use crate::amt::boot::{self, BootTarget};
use crate::amt::power::{self, PowerAction, PowerState};
use crate::amt::{AmtError, capabilities, events, inventory};
use crate::app::{AppState, Event};
use crate::audit;
use crate::auth::AuthUser;
use crate::db::now;
use crate::error::{ApiError, ApiResult};

pub fn amt_state_of(e: &AmtError) -> &'static str {
    match e {
        AmtError::Timeout => "timeout",
        AmtError::Offline => "offline",
        AmtError::Auth => "auth_failed",
        AmtError::Unsupported(_) | AmtError::Policy(_) => "incompatible",
        _ => "protocol_error",
    }
}

fn state_name(s: PowerState) -> &'static str {
    match s {
        PowerState::On => "on",
        PowerState::Sleep => "sleep",
        PowerState::Hibernate => "hibernate",
        PowerState::Off => "off",
        PowerState::Unknown => "unknown",
    }
}

async fn store_status(
    st: &AppState,
    id: &str,
    amt_state: &str,
    power: Option<&power::PowerInfo>,
    err: Option<String>,
    latency: Option<i64>,
) {
    let ts = now();
    let ok = amt_state == "online";
    let power_state = power.map(|p| state_name(p.state)).unwrap_or("unknown");
    let actions = power
        .map(|p| serde_json::to_string(&p.available).unwrap_or_default())
        .unwrap_or_else(|| "[]".into());
    let prev: Option<(String, String)> =
        sqlx::query_as("SELECT amt_state, power_state FROM device_status WHERE device_id = ?")
            .bind(id)
            .fetch_optional(&st.db)
            .await
            .ok()
            .flatten();
    let r = sqlx::query(
        "INSERT INTO device_status (device_id, amt_state, power_state, available_actions, error_message, latency_ms, last_poll_at, last_ok_at)
         VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, CASE WHEN ?8 THEN ?7 END)
         ON CONFLICT(device_id) DO UPDATE SET amt_state = ?2,
            power_state = CASE WHEN ?8 THEN ?3 ELSE device_status.power_state END,
            available_actions = CASE WHEN ?8 THEN ?4 ELSE '[]' END,
            error_message = ?5, latency_ms = ?6, last_poll_at = ?7,
            last_ok_at = CASE WHEN ?8 THEN ?7 ELSE device_status.last_ok_at END",
    )
    .bind(id)
    .bind(amt_state)
    .bind(power_state)
    .bind(&actions)
    .bind(&err)
    .bind(latency)
    .bind(&ts)
    .bind(ok)
    .execute(&st.db)
    .await;
    if r.is_ok() {
        let at = time::OffsetDateTime::now_utc().unix_timestamp();
        if let Err(e) = sqlx::query("INSERT INTO device_status_history (device_id, at, amt_state, power_state, latency_ms) VALUES (?, ?, ?, ?, ?)")
            .bind(id)
            .bind(at)
            .bind(amt_state)
            .bind(power_state)
            .bind(latency)
            .execute(&st.db)
            .await
        {
            tracing::warn!(error = %e, "no se pudo guardar el historial de estado");
        }
        crate::notify::on_status_change(st, id, prev, amt_state, power_state).await;
    }
    match r {
        Ok(_) => {
            let row = sqlx::query_as::<_, super::StatusRow>(
                "SELECT amt_state, power_state, available_actions, error_message, latency_ms, last_poll_at, last_ok_at FROM device_status WHERE device_id = ?",
            )
            .bind(id)
            .fetch_optional(&st.db)
            .await
            .ok()
            .flatten();
            if let Some(row) = row {
                st.emit(Event::DeviceStatus {
                    device_id: id.to_string(),
                    status: row.to_json(),
                });
            }
        }
        Err(e) => tracing::error!(error = %e, "no se pudo guardar el estado"),
    }
}

/// Poll power state once and persist it. Returns the AMT state string.
pub async fn refresh_status(st: &AppState, id: &str) -> Result<Value, ApiError> {
    let (c, _) = match st.devices.client(id).await {
        Ok(c) => c,
        Err(e) => {
            if e.code == "network_policy" {
                store_status(st, id, "incompatible", None, Some(e.message.clone()), None).await;
            }
            return Err(e);
        }
    };
    let t = Instant::now();
    match power::query(&c).await {
        Ok(p) => {
            store_status(
                st,
                id,
                "online",
                Some(&p),
                None,
                Some(t.elapsed().as_millis() as i64),
            )
            .await;
            Ok(json!({ "amt_state": "online", "power": p }))
        }
        Err(e) => {
            store_status(st, id, amt_state_of(&e), None, Some(e.to_string()), None).await;
            Err(e.into())
        }
    }
}

/// Discover capabilities, store them and the AMT version.
pub async fn refresh_capabilities(
    st: &AppState,
    id: &str,
) -> ApiResult<capabilities::Capabilities> {
    let (c, _) = st.devices.client(id).await?;
    let caps = match capabilities::discover(&c).await {
        Ok(c) => c,
        Err(e) => {
            store_status(st, id, amt_state_of(&e), None, Some(e.to_string()), None).await;
            return Err(e.into());
        }
    };
    save_caps(st, id, &caps).await?;
    if let Some(p) = &caps.power {
        store_status(st, id, "online", Some(p), None, None).await;
    }
    Ok(caps)
}

async fn save_caps(st: &AppState, id: &str, caps: &capabilities::Capabilities) -> ApiResult<()> {
    let data = serde_json::to_string(caps).map_err(ApiError::internal)?;
    sqlx::query("INSERT INTO device_capabilities (device_id, data, updated_at) VALUES (?, ?, ?) ON CONFLICT(device_id) DO UPDATE SET data = excluded.data, updated_at = excluded.updated_at")
        .bind(id)
        .bind(data)
        .bind(now())
        .execute(&st.db)
        .await?;
    // Note: updated_at of devices is not touched, so the cached WS-Man client survives.
    sqlx::query("UPDATE devices SET amt_version = COALESCE(?, amt_version) WHERE id = ?")
        .bind(&caps.amt_version)
        .bind(id)
        .execute(&st.db)
        .await?;
    Ok(())
}

pub async fn refresh_inventory(st: &AppState, id: &str) -> ApiResult<Value> {
    let (c, _) = st.devices.client(id).await?;
    let inv = inventory::collect(&c).await?;
    let ts = now();
    let data = serde_json::to_string(&inv).map_err(ApiError::internal)?;
    sqlx::query("INSERT INTO device_inventory (device_id, data, updated_at) VALUES (?, ?, ?) ON CONFLICT(device_id) DO UPDATE SET data = excluded.data, updated_at = excluded.updated_at")
        .bind(id)
        .bind(data)
        .bind(&ts)
        .execute(&st.db)
        .await?;
    let model = match (&inv.manufacturer, &inv.model) {
        (Some(m), Some(md)) if !md.starts_with(m.as_str()) => Some(format!("{m} {md}")),
        (_, Some(md)) => Some(md.clone()),
        _ => None,
    };
    sqlx::query("UPDATE devices SET model = COALESCE(?, model), amt_version = COALESCE(?, amt_version) WHERE id = ?")
        .bind(model)
        .bind(&inv.amt_version)
        .bind(id)
        .execute(&st.db)
        .await?;
    Ok(json!({ "data": inv, "updated_at": ts }))
}

/// Request a power change. Holds the device op lock while waiting for the transition in the background.
pub async fn power_action(
    st: &AppState,
    id: &str,
    action: PowerAction,
    user: &str,
    corr: &str,
) -> ApiResult<Value> {
    let (c, row) = st.devices.client(id).await?;
    let h = st.devices.handle(id);
    let guard = h.op.clone().try_lock_owned().map_err(|_| {
        ApiError::conflict("busy", "hay otra operación en curso en este dispositivo")
    })?;
    let res: Result<power::PowerInfo, AmtError> = async {
        let before = power::query(&c).await?;
        if !before.available.contains(&action) {
            return Err(AmtError::Unsupported(format!(
                "la acción {action:?} no está disponible en el estado actual ({}); disponibles: {:?}",
                state_name(before.state),
                before.available
            )));
        }
        power::request(&c, action).await?;
        Ok(before)
    }
    .await;
    let dev = Some((id, row.name.as_str()));
    let act = format!(
        "power.{}",
        serde_json::to_value(action)
            .unwrap()
            .as_str()
            .unwrap_or("?")
    );
    match res {
        Err(e) => {
            audit::record(
                &st.db,
                Some(user),
                dev,
                &act,
                "failure",
                Some(e.code()),
                corr,
                None,
            )
            .await;
            Err(e.into())
        }
        Ok(before) => {
            audit::record(&st.db, Some(user), dev, &act, "accepted", None, corr, None).await;
            let st2 = st.clone();
            let id2 = id.to_string();
            let user2 = user.to_string();
            let corr2 = corr.to_string();
            let name = row.name.clone();
            tokio::spawn(async move {
                let _guard = guard;
                watch_transition(&st2, &id2, &name, action, before.state, &user2, &corr2).await;
            });
            Ok(
                json!({ "accepted": true, "action": action, "previous_state": state_name(before.state), "correlation_id": corr,
                       "note": "AMT aceptó la orden; el estado final se notificará cuando se confirme" }),
            )
        }
    }
}

async fn watch_transition(
    st: &AppState,
    id: &str,
    name: &str,
    action: PowerAction,
    before: PowerState,
    user: &str,
    corr: &str,
) {
    let want_on = matches!(
        action,
        PowerAction::On | PowerAction::Reset | PowerAction::PowerCycle | PowerAction::GracefulReset
    );
    let is_restart = matches!(
        action,
        PowerAction::Reset | PowerAction::PowerCycle | PowerAction::GracefulReset
    );
    if is_restart {
        sqlx::query("UPDATE device_status SET power_state = 'restarting' WHERE device_id = ?")
            .bind(id)
            .execute(&st.db)
            .await
            .ok();
    }
    let deadline = Instant::now() + st.cfg.power_transition_timeout;
    let mut confirmed = false;
    let mut last = before;
    let mut saw_off = false;
    // Resets may never show "off" to WS-Man; accept "on" after a short delay for those.
    let started = Instant::now();
    while Instant::now() < deadline {
        tokio::time::sleep(Duration::from_secs(2)).await;
        let Ok((c, _)) = st.devices.client(id).await else {
            continue;
        };
        let Ok(p) = power::query(&c).await else {
            continue;
        };
        last = p.state;
        saw_off |= p.state == PowerState::Off;
        let done = if want_on {
            p.state == PowerState::On
                && (!is_restart || saw_off || started.elapsed() > Duration::from_secs(6))
        } else {
            p.state == PowerState::Off
        };
        if done {
            store_status(st, id, "online", Some(&p), None, None).await;
            confirmed = true;
            break;
        }
    }
    if !confirmed {
        let _ = refresh_status(st, id).await;
    }
    let action_s = serde_json::to_value(action)
        .unwrap()
        .as_str()
        .unwrap_or("?")
        .to_string();
    audit::record(
        &st.db,
        Some(user),
        Some((id, name)),
        &format!("power.{action_s}.transition"),
        if confirmed { "success" } else { "failure" },
        (!confirmed).then_some("transition_timeout"),
        corr,
        Some(json!({ "final_state": state_name(last) })),
    )
    .await;
    st.emit(Event::PowerTransition {
        device_id: id.into(),
        action: action_s,
        state: state_name(last).into(),
        confirmed,
    });
}

/// Full boot sequence: validate, configure override, then power on (if off) or reset (if on).
pub async fn boot_action(
    st: &AppState,
    id: &str,
    target: BootTarget,
    opts: boot::BootOptions,
    apply_power: bool,
    user: &str,
    corr: &str,
) -> ApiResult<Value> {
    let (c, row) = st.devices.client(id).await?;
    let h = st.devices.handle(id);
    let guard = h.op.clone().try_lock_owned().map_err(|_| {
        ApiError::conflict("busy", "hay otra operación en curso en este dispositivo")
    })?;
    let act = format!(
        "boot.{}",
        serde_json::to_value(target)
            .unwrap()
            .as_str()
            .unwrap_or("?")
    );
    let res: Result<(PowerState, Option<PowerAction>, bool), AmtError> = async {
        let caps = boot::capabilities(&c).await?;
        let sol = boot::configure(&c, target, &caps, opts).await?;
        if !apply_power || target == BootTarget::Normal {
            return Ok((PowerState::Unknown, None, sol));
        }
        let p = power::query(&c).await?;
        let action = if p.state == PowerState::On {
            [PowerAction::Reset, PowerAction::PowerCycle]
                .into_iter()
                .find(|a| p.available.contains(a))
        } else {
            p.available
                .contains(&PowerAction::On)
                .then_some(PowerAction::On)
        }
        .ok_or_else(|| {
            AmtError::Unsupported("no hay acción de encendido/reinicio disponible".into())
        })?;
        power::request(&c, action).await?;
        Ok((p.state, Some(action), sol))
    }
    .await;
    let dev = Some((id, row.name.as_str()));
    match res {
        Err(e) => {
            audit::record(
                &st.db,
                Some(user),
                dev,
                &act,
                "failure",
                Some(e.code()),
                corr,
                None,
            )
            .await;
            Err(e.into())
        }
        Ok((before, action, use_sol)) => {
            audit::record(
                &st.db,
                Some(user),
                dev,
                &act,
                "accepted",
                None,
                corr,
                Some(json!({ "power_action": action, "use_sol": use_sol, "progress_events": opts.progress_events })),
            )
            .await;
            if let Some(action) = action {
                let (st2, id2, user2, corr2, name) = (
                    st.clone(),
                    id.to_string(),
                    user.to_string(),
                    corr.to_string(),
                    row.name.clone(),
                );
                tokio::spawn(async move {
                    let _guard = guard;
                    watch_transition(&st2, &id2, &name, action, before, &user2, &corr2).await;
                });
            }
            Ok(
                json!({ "accepted": true, "target": target, "power_action": action, "use_sol": use_sol, "correlation_id": corr,
                       "note": "Override configurado y verificado en AMT; que el equipo arranque en el destino se comprueba en la consola KVM" }),
            )
        }
    }
}

// ---------- HTTP handlers ----------

pub async fn test(
    State(st): State<AppState>,
    u: AuthUser,
    Path(id): Path<String>,
) -> ApiResult<Json<Value>> {
    let corr = uuid::Uuid::new_v4().to_string();
    let row = st.devices.row(&id).await?;
    let r = refresh_capabilities(&st, &id).await;
    audit::record(
        &st.db,
        Some(&u.username),
        Some((&id, &row.name)),
        "device.test",
        if r.is_ok() { "success" } else { "failure" },
        r.as_ref().err().map(|e| e.code.as_str()),
        &corr,
        None,
    )
    .await;
    Ok(Json(json!({ "ok": true, "capabilities": r? })))
}

pub async fn status(
    State(st): State<AppState>,
    _u: AuthUser,
    Path(id): Path<String>,
) -> ApiResult<Json<Value>> {
    let _ = refresh_status(&st, &id).await;
    let row = st.devices.row(&id).await?;
    Ok(Json(super::view(&st, row).await?["status"].clone()))
}

pub async fn get_capabilities(
    State(st): State<AppState>,
    _u: AuthUser,
    Path(id): Path<String>,
    Query(q): Query<RefreshQ>,
) -> ApiResult<Json<Value>> {
    if q.refresh.unwrap_or(false) {
        return Ok(Json(
            serde_json::to_value(refresh_capabilities(&st, &id).await?)
                .map_err(ApiError::internal)?,
        ));
    }
    let cached: Option<String> =
        sqlx::query_scalar("SELECT data FROM device_capabilities WHERE device_id = ?")
            .bind(&id)
            .fetch_optional(&st.db)
            .await?;
    match cached {
        Some(d) => Ok(Json(serde_json::from_str(&d).map_err(ApiError::internal)?)),
        None => Ok(Json(
            serde_json::to_value(refresh_capabilities(&st, &id).await?)
                .map_err(ApiError::internal)?,
        )),
    }
}

#[derive(Deserialize)]
pub struct RefreshQ {
    refresh: Option<bool>,
}

pub async fn get_inventory(
    State(st): State<AppState>,
    _u: AuthUser,
    Path(id): Path<String>,
    Query(q): Query<RefreshQ>,
) -> ApiResult<Json<Value>> {
    st.devices.row(&id).await?;
    if !q.refresh.unwrap_or(false) {
        let cached: Option<(String, String)> =
            sqlx::query_as("SELECT data, updated_at FROM device_inventory WHERE device_id = ?")
                .bind(&id)
                .fetch_optional(&st.db)
                .await?;
        if let Some((d, ts)) = cached {
            return Ok(Json(
                json!({ "data": serde_json::from_str::<Value>(&d).map_err(ApiError::internal)?, "updated_at": ts }),
            ));
        }
        return Ok(Json(json!({ "data": null, "updated_at": null })));
    }
    Ok(Json(refresh_inventory(&st, &id).await?))
}

pub async fn all_inventory(State(st): State<AppState>, _u: AuthUser) -> ApiResult<Json<Value>> {
    let rows: Vec<(String, String, String, String)> = sqlx::query_as(
        "SELECT d.id, d.name, i.data, i.updated_at FROM devices d JOIN device_inventory i ON i.device_id = d.id ORDER BY d.name COLLATE NOCASE",
    )
    .fetch_all(&st.db)
    .await?;
    Ok(Json(json!(rows
        .into_iter()
        .map(|(id, name, d, ts)| json!({ "device_id": id, "name": name, "data": serde_json::from_str::<Value>(&d).unwrap_or(Value::Null), "updated_at": ts }))
        .collect::<Vec<_>>())))
}

pub async fn get_events(
    State(st): State<AppState>,
    _u: AuthUser,
    Path(id): Path<String>,
) -> ApiResult<Json<Value>> {
    let (c, _) = st.devices.client(&id).await?;
    Ok(Json(json!(events::read(&c, 500).await?)))
}

#[derive(Deserialize)]
pub struct PowerReq {
    pub action: PowerAction,
    #[serde(default)]
    pub confirm: bool,
}

pub async fn post_power(
    State(st): State<AppState>,
    u: AuthUser,
    Path(id): Path<String>,
    Json(r): Json<PowerReq>,
) -> ApiResult<Json<Value>> {
    if r.action.is_destructive() && !r.confirm {
        return Err(ApiError::bad_request(
            "acción destructiva: envía confirm=true",
        ));
    }
    Ok(Json(
        power_action(
            &st,
            &id,
            r.action,
            &u.username,
            &uuid::Uuid::new_v4().to_string(),
        )
        .await?,
    ))
}

#[derive(Deserialize)]
pub struct BootReq {
    pub target: BootTarget,
    #[serde(default = "yes")]
    pub apply_power: bool,
    #[serde(default)]
    pub confirm: bool,
    #[serde(flatten)]
    pub opts: boot::BootOptions,
}
fn yes() -> bool {
    true
}

pub async fn post_boot(
    State(st): State<AppState>,
    u: AuthUser,
    Path(id): Path<String>,
    Json(r): Json<BootReq>,
) -> ApiResult<Json<Value>> {
    if r.apply_power && r.target != BootTarget::Normal && !r.confirm {
        return Err(ApiError::bad_request(
            "el arranque reinicia/enciende el equipo: envía confirm=true",
        ));
    }
    Ok(Json(
        boot_action(
            &st,
            &id,
            r.target,
            r.opts,
            r.apply_power,
            &u.username,
            &uuid::Uuid::new_v4().to_string(),
        )
        .await?,
    ))
}

pub async fn kvm_enable(
    State(st): State<AppState>,
    u: AuthUser,
    Path(id): Path<String>,
) -> ApiResult<Json<Value>> {
    let (c, row) = st.devices.client(&id).await?;
    let h = st.devices.handle(&id);
    let _g = h.op.try_lock().map_err(|_| {
        ApiError::conflict("busy", "hay otra operación en curso en este dispositivo")
    })?;
    let corr = uuid::Uuid::new_v4().to_string();
    match capabilities::enable_redirection(&c).await {
        Ok(caps) => {
            save_caps(&st, &id, &caps).await?;
            audit::record(
                &st.db,
                Some(&u.username),
                Some((&id, &row.name)),
                "kvm.enable",
                "success",
                None,
                &corr,
                None,
            )
            .await;
            Ok(Json(
                serde_json::to_value(caps).map_err(ApiError::internal)?,
            ))
        }
        Err(e) => {
            audit::record(
                &st.db,
                Some(&u.username),
                Some((&id, &row.name)),
                "kvm.enable",
                "failure",
                Some(e.code()),
                &corr,
                None,
            )
            .await;
            Err(e.into())
        }
    }
}

/// PATCH /devices/{id}/amt-config — change AMT's redirection/KVM/consent settings.
pub async fn amt_config(
    State(st): State<AppState>,
    u: AuthUser,
    Path(id): Path<String>,
    Json(cfg): Json<capabilities::AmtConfig>,
) -> ApiResult<Json<Value>> {
    let (c, row) = st.devices.client(&id).await?;
    let h = st.devices.handle(&id);
    let _g = h.op.try_lock().map_err(|_| {
        ApiError::conflict("busy", "hay otra operación en curso en este dispositivo")
    })?;
    let corr = uuid::Uuid::new_v4().to_string();
    let details = json!({
        "sol": cfg.sol, "ider": cfg.ider, "kvm": cfg.kvm, "opt_in": cfg.opt_in,
        "kvm_session_timeout_min": cfg.kvm_session_timeout_min,
    });
    let r = capabilities::configure(&c, &cfg).await;
    audit::record(
        &st.db,
        Some(&u.username),
        Some((&id, &row.name)),
        "amt.configure",
        if r.is_ok() { "success" } else { "failure" },
        r.as_ref().err().map(|e| e.code()),
        &corr,
        Some(details),
    )
    .await;
    let caps = r?;
    save_caps(&st, &id, &caps).await?;
    Ok(Json(
        serde_json::to_value(caps).map_err(ApiError::internal)?,
    ))
}
