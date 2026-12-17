//! Devices: persistence, encrypted credentials, policy-checked connections and CRUD API.

pub mod ops;
pub mod wol;

use std::collections::HashMap;
use std::net::SocketAddr;
use std::sync::Arc;

use axum::Json;
use axum::extract::{Path, State};
use axum::http::StatusCode;
use serde::{Deserialize, Serialize};
use serde_json::json;
use tokio::sync::Mutex;

use crate::amt::{AmtError, WsmanClient};
use crate::app::{AppState, Event};
use crate::audit;
use crate::auth::AuthUser;
use crate::config::Config;
use crate::db::now;
use crate::error::{ApiError, ApiResult};
use crate::security::Crypto;
use crate::security::netpolicy::valid_hostname;

#[derive(Debug, Clone, Serialize, sqlx::FromRow)]
pub struct DeviceRow {
    pub id: String,
    pub name: String,
    pub host: String,
    pub username: String,
    pub wsman_port: i64,
    pub redirection_port: i64,
    pub tls: bool,
    pub kvm_transport: String,
    pub keyboard_layout: String,
    pub amt_version: Option<String>,
    pub model: Option<String>,
    pub notes: String,
    pub settings: String,
    pub source: String,
    pub created_at: String,
    pub updated_at: String,
}

#[derive(Debug, Clone, Serialize, sqlx::FromRow)]
pub struct StatusRow {
    pub amt_state: String,
    pub power_state: String,
    pub available_actions: String,
    pub error_message: Option<String>,
    pub latency_ms: Option<i64>,
    pub last_poll_at: Option<String>,
    pub last_ok_at: Option<String>,
}

impl StatusRow {
    pub fn to_json(&self) -> serde_json::Value {
        json!({
            "amt_state": self.amt_state,
            "power_state": self.power_state,
            "available_actions": serde_json::from_str::<serde_json::Value>(&self.available_actions).unwrap_or(json!([])),
            "error_message": self.error_message,
            "latency_ms": self.latency_ms,
            "last_poll_at": self.last_poll_at,
            "last_ok_at": self.last_ok_at,
        })
    }
}

/// Everything needed to talk to one device. Holds the decrypted password: never serialise or log.
pub struct DeviceConn {
    pub row: DeviceRow,
    pub password: String,
    pub rfb_password: Option<String>,
    pub wsman_addr: SocketAddr,
    pub redir_addr: SocketAddr,
}

#[derive(Default)]
pub struct DeviceHandle {
    /// Serialises state-changing operations (power, boot, KVM enable, media) per device.
    pub op: Arc<Mutex<()>>,
    client: Mutex<Option<(String, Arc<WsmanClient>)>>,
}

pub struct DeviceManager {
    db: sqlx::SqlitePool,
    crypto: Crypto,
    cfg: Arc<Config>,
    handles: std::sync::Mutex<HashMap<String, Arc<DeviceHandle>>>,
}

impl DeviceManager {
    pub fn new(db: sqlx::SqlitePool, crypto: Crypto, cfg: Arc<Config>) -> Self {
        DeviceManager {
            db,
            crypto,
            cfg,
            handles: Default::default(),
        }
    }

    pub fn handle(&self, id: &str) -> Arc<DeviceHandle> {
        self.handles
            .lock()
            .unwrap()
            .entry(id.to_string())
            .or_default()
            .clone()
    }

    pub fn forget(&self, id: &str) {
        self.handles.lock().unwrap().remove(id);
    }

    pub async fn row(&self, id: &str) -> Result<DeviceRow, ApiError> {
        sqlx::query_as::<_, DeviceRow>("SELECT * FROM devices WHERE id = ?")
            .bind(id)
            .fetch_optional(&self.db)
            .await?
            .ok_or_else(|| ApiError::not_found("dispositivo no encontrado"))
    }

    /// Load, decrypt and resolve through the network policy (checked on every new connection).
    pub async fn conn(&self, id: &str) -> Result<DeviceConn, ApiError> {
        let row = self.row(id).await?;
        let (enc, rfb_enc): (Vec<u8>, Option<Vec<u8>>) = sqlx::query_as(
            "SELECT password_enc, rfb_password_enc FROM device_credentials WHERE device_id = ?",
        )
        .bind(id)
        .fetch_optional(&self.db)
        .await?
        .ok_or_else(|| {
            ApiError::conflict("no_credentials", "el dispositivo no tiene credenciales")
        })?;
        let password = self.crypto.decrypt(&enc, id).map_err(ApiError::internal)?;
        let rfb_password = rfb_enc
            .map(|e| self.crypto.decrypt(&e, &format!("{id}:rfb")))
            .transpose()
            .map_err(ApiError::internal)?;
        let p = &self.cfg.policy;
        let wsman_addr = p
            .resolve(&row.host, row.wsman_port as u16)
            .await
            .map_err(|e| ApiError::from(AmtError::Policy(e)))?;
        let redir_port = if row.kvm_transport == "rfb" {
            5900
        } else {
            row.redirection_port as u16
        };
        let redir_addr = p
            .resolve(&row.host, redir_port)
            .await
            .map_err(|e| ApiError::from(AmtError::Policy(e)))?;
        Ok(DeviceConn {
            row,
            password,
            rfb_password,
            wsman_addr,
            redir_addr,
        })
    }

    /// WS-Man client, cached per device while address and credentials are unchanged (keeps the Digest nonce).
    pub async fn client(&self, id: &str) -> Result<(Arc<WsmanClient>, DeviceRow), ApiError> {
        let c = self.conn(id).await?;
        let key = format!("{}|{}|{}", c.wsman_addr, c.row.updated_at, c.row.tls);
        let h = self.handle(id);
        let mut g = h.client.lock().await;
        if let Some((k, cl)) = g.as_ref()
            && *k == key
        {
            return Ok((cl.clone(), c.row));
        }
        let cl = Arc::new(WsmanClient::new(
            c.wsman_addr,
            c.row.tls,
            &c.row.username,
            &c.password,
            self.cfg.wsman_timeout,
        )?);
        *g = Some((key, cl.clone()));
        Ok((cl, c.row))
    }
}

// ---------- API ----------

#[derive(Debug, Deserialize)]
pub struct DeviceInput {
    pub name: Option<String>,
    pub host: Option<String>,
    pub username: Option<String>,
    pub password: Option<String>,
    pub rfb_password: Option<String>,
    pub wsman_port: Option<u16>,
    pub redirection_port: Option<u16>,
    pub tls: Option<bool>,
    pub kvm_transport: Option<String>,
    pub keyboard_layout: Option<String>,
    pub notes: Option<String>,
    pub tags: Option<Vec<String>>,
    pub group_ids: Option<Vec<String>>,
    /// MAC for Wake-on-LAN ("" clears it; unset falls back to the AMT inventory).
    pub wol_mac: Option<String>,
}

fn validate(st: &AppState, i: &DeviceInput, creating: bool) -> ApiResult<()> {
    let need = |o: &Option<String>, f: &str| -> ApiResult<()> {
        match o {
            Some(v) if !v.trim().is_empty() => Ok(()),
            Some(_) => Err(ApiError::bad_request(format!("{f} no puede estar vacío"))),
            None if creating => Err(ApiError::bad_request(format!("{f} es obligatorio"))),
            None => Ok(()),
        }
    };
    need(&i.name, "name")?;
    need(&i.host, "host")?;
    need(&i.username, "username")?;
    need(&i.password, "password")?;
    if i.name.as_ref().is_some_and(|n| n.len() > 100) {
        return Err(ApiError::bad_request("name: máximo 100 caracteres"));
    }
    if let Some(h) = &i.host
        && h.parse::<std::net::IpAddr>().is_err()
        && !valid_hostname(h)
    {
        return Err(ApiError::bad_request("host: IP o hostname inválido"));
    }
    for p in [i.wsman_port, i.redirection_port].into_iter().flatten() {
        if !st.cfg.policy.port_allowed(p) {
            return Err(ApiError::bad_request(format!(
                "puerto {p} no permitido por AMT_ALLOWED_PORTS"
            )));
        }
    }
    if i.kvm_transport
        .as_ref()
        .is_some_and(|t| t != "intel" && t != "rfb")
    {
        return Err(ApiError::bad_request(
            "kvm_transport debe ser 'intel' o 'rfb'",
        ));
    }
    if i.keyboard_layout
        .as_ref()
        .is_some_and(|t| !["physical", "us", "es"].contains(&t.as_str()))
    {
        return Err(ApiError::bad_request(
            "keyboard_layout debe ser physical, us o es",
        ));
    }
    if i.username.as_ref().is_some_and(|u| u.len() > 255)
        || i.password.as_ref().is_some_and(|p| p.len() > 255)
    {
        return Err(ApiError::bad_request("usuario/contraseña demasiado largos"));
    }
    if i.wol_mac
        .as_ref()
        .is_some_and(|m| !m.is_empty() && wol::parse_mac(m).is_none())
    {
        return Err(ApiError::bad_request(
            "MAC inválida (formato aa:bb:cc:dd:ee:ff)",
        ));
    }
    Ok(())
}

/// Store or clear the Wake-on-LAN MAC inside the device's settings JSON.
async fn set_wol_mac(tx: &mut sqlx::SqliteConnection, id: &str, i: &DeviceInput) -> ApiResult<()> {
    match i.wol_mac.as_deref().map(str::trim) {
        None => {}
        Some("") => {
            sqlx::query(
                "UPDATE devices SET settings = json_remove(settings, '$.wol_mac') WHERE id = ?",
            )
            .bind(id)
            .execute(&mut *tx)
            .await?;
        }
        Some(m) => {
            let mac = wol::parse_mac(m).map(wol::format_mac);
            sqlx::query(
                "UPDATE devices SET settings = json_set(settings, '$.wol_mac', ?) WHERE id = ?",
            )
            .bind(mac)
            .bind(id)
            .execute(&mut *tx)
            .await?;
        }
    }
    Ok(())
}

pub async fn view(st: &AppState, row: DeviceRow) -> ApiResult<serde_json::Value> {
    let status = sqlx::query_as::<_, StatusRow>(
        "SELECT amt_state, power_state, available_actions, error_message, latency_ms, last_poll_at, last_ok_at FROM device_status WHERE device_id = ?",
    )
    .bind(&row.id)
    .fetch_optional(&st.db)
    .await?;
    let tags: Vec<String> = sqlx::query_scalar(
        "SELECT t.name FROM device_tags t JOIN device_tag_members m ON m.tag_id = t.id WHERE m.device_id = ? ORDER BY t.name",
    )
    .bind(&row.id)
    .fetch_all(&st.db)
    .await?;
    let groups: Vec<(String, String, String)> = sqlx::query_as(
        "SELECT g.id, g.name, g.color FROM device_groups g JOIN device_group_members m ON m.group_id = g.id WHERE m.device_id = ? ORDER BY g.name",
    )
    .bind(&row.id)
    .fetch_all(&st.db)
    .await?;
    let caps: Option<(String, String)> =
        sqlx::query_as("SELECT data, updated_at FROM device_capabilities WHERE device_id = ?")
            .bind(&row.id)
            .fetch_optional(&st.db)
            .await?;
    let sessions = st.sessions.for_device(&row.id);
    let has_rfb: bool = sqlx::query_scalar(
        "SELECT rfb_password_enc IS NOT NULL FROM device_credentials WHERE device_id = ?",
    )
    .bind(&row.id)
    .fetch_optional(&st.db)
    .await?
    .unwrap_or(false);
    let mut v = serde_json::to_value(&row).map_err(ApiError::internal)?;
    v["settings"] = serde_json::from_str(&row.settings).unwrap_or(json!({}));
    v["status"] = status.map(|s| s.to_json()).unwrap_or(
        json!({ "amt_state": "unknown", "power_state": "unknown", "available_actions": [] }),
    );
    v["tags"] = json!(tags);
    v["groups"] = json!(
        groups
            .into_iter()
            .map(|(id, name, color)| json!({"id": id, "name": name, "color": color}))
            .collect::<Vec<_>>()
    );
    v["capabilities"] = caps
        .as_ref()
        .and_then(|(d, _)| serde_json::from_str(d).ok())
        .unwrap_or(json!(null));
    v["capabilities_updated_at"] = json!(caps.map(|c| c.1));
    v["sessions"] = json!(sessions);
    v["has_rfb_password"] = json!(has_rfb);
    v["media"] = st.media.mount_status(&row.id);
    Ok(v)
}

pub async fn list(
    State(st): State<AppState>,
    _u: AuthUser,
) -> ApiResult<Json<Vec<serde_json::Value>>> {
    let rows = sqlx::query_as::<_, DeviceRow>("SELECT * FROM devices ORDER BY name COLLATE NOCASE")
        .fetch_all(&st.db)
        .await?;
    let mut out = Vec::with_capacity(rows.len());
    for r in rows {
        out.push(view(&st, r).await?);
    }
    Ok(Json(out))
}

pub async fn get_one(
    State(st): State<AppState>,
    _u: AuthUser,
    Path(id): Path<String>,
) -> ApiResult<Json<serde_json::Value>> {
    let row = st.devices.row(&id).await?;
    Ok(Json(view(&st, row).await?))
}

pub async fn create(
    State(st): State<AppState>,
    u: AuthUser,
    Json(i): Json<DeviceInput>,
) -> ApiResult<(StatusCode, Json<serde_json::Value>)> {
    validate(&st, &i, true)?;
    let host = i.host.clone().unwrap();
    st.cfg
        .policy
        .resolve(&host, i.wsman_port.unwrap_or(16992))
        .await
        .map_err(|e| ApiError::forbidden(format!("destino no permitido: {e}")))?;
    let id = insert_device(&st, &i, "panel").await?;
    let row = st.devices.row(&id).await?;
    audit::record(
        &st.db,
        Some(&u.username),
        Some((&id, &row.name)),
        "device.create",
        "success",
        None,
        &uuid::Uuid::new_v4().to_string(),
        None,
    )
    .await;
    st.emit(Event::DevicesChanged);
    Ok((StatusCode::CREATED, Json(view(&st, row).await?)))
}

pub async fn insert_device(st: &AppState, i: &DeviceInput, source: &str) -> ApiResult<String> {
    let id = uuid::Uuid::new_v4().to_string();
    let ts = now();
    let mut tx = st.db.begin().await?;
    sqlx::query(
        "INSERT INTO devices (id, name, host, username, wsman_port, redirection_port, tls, kvm_transport, keyboard_layout, notes, source, created_at, updated_at)
         VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?)",
    )
    .bind(&id)
    .bind(i.name.as_deref().unwrap().trim())
    .bind(i.host.as_deref().unwrap().trim())
    .bind(i.username.as_deref().unwrap().trim())
    .bind(i.wsman_port.unwrap_or(if i.tls == Some(true) { 16993 } else { 16992 }) as i64)
    .bind(i.redirection_port.unwrap_or(if i.tls == Some(true) { 16995 } else { 16994 }) as i64)
    .bind(i.tls.unwrap_or(false))
    .bind(i.kvm_transport.as_deref().unwrap_or("intel"))
    .bind(i.keyboard_layout.as_deref().unwrap_or("physical"))
    .bind(i.notes.as_deref().unwrap_or(""))
    .bind(source)
    .bind(&ts)
    .bind(&ts)
    .execute(&mut *tx)
    .await?;
    sqlx::query("INSERT INTO device_credentials (device_id, password_enc, rfb_password_enc, updated_at) VALUES (?, ?, ?, ?)")
        .bind(&id)
        .bind(st.crypto.encrypt(i.password.as_deref().unwrap(), &id))
        .bind(i.rfb_password.as_deref().filter(|p| !p.is_empty()).map(|p| st.crypto.encrypt(p, &format!("{id}:rfb"))))
        .bind(&ts)
        .execute(&mut *tx)
        .await?;
    sqlx::query("INSERT INTO device_status (device_id) VALUES (?)")
        .bind(&id)
        .execute(&mut *tx)
        .await?;
    set_tags_groups(&mut tx, &id, i).await?;
    set_wol_mac(&mut tx, &id, i).await?;
    tx.commit().await?;
    Ok(id)
}

async fn set_tags_groups(
    tx: &mut sqlx::Transaction<'_, sqlx::Sqlite>,
    id: &str,
    i: &DeviceInput,
) -> ApiResult<()> {
    if let Some(tags) = &i.tags {
        sqlx::query("DELETE FROM device_tag_members WHERE device_id = ?")
            .bind(id)
            .execute(&mut **tx)
            .await?;
        for t in tags
            .iter()
            .map(|t| t.trim())
            .filter(|t| !t.is_empty() && t.len() <= 50)
        {
            sqlx::query("INSERT OR IGNORE INTO device_tags (id, name) VALUES (?, ?)")
                .bind(uuid::Uuid::new_v4().to_string())
                .bind(t)
                .execute(&mut **tx)
                .await?;
            sqlx::query("INSERT OR IGNORE INTO device_tag_members (tag_id, device_id) SELECT id, ? FROM device_tags WHERE name = ?")
                .bind(id)
                .bind(t)
                .execute(&mut **tx)
                .await?;
        }
        sqlx::query(
            "DELETE FROM device_tags WHERE id NOT IN (SELECT tag_id FROM device_tag_members)",
        )
        .execute(&mut **tx)
        .await?;
    }
    if let Some(gs) = &i.group_ids {
        sqlx::query("DELETE FROM device_group_members WHERE device_id = ?")
            .bind(id)
            .execute(&mut **tx)
            .await?;
        for g in gs {
            let r = sqlx::query("INSERT INTO device_group_members (group_id, device_id) SELECT id, ? FROM device_groups WHERE id = ?")
                .bind(id)
                .bind(g)
                .execute(&mut **tx)
                .await?;
            if r.rows_affected() == 0 {
                return Err(ApiError::bad_request(format!("grupo {g} no existe")));
            }
        }
    }
    Ok(())
}

pub async fn update(
    State(st): State<AppState>,
    u: AuthUser,
    Path(id): Path<String>,
    Json(i): Json<DeviceInput>,
) -> ApiResult<Json<serde_json::Value>> {
    validate(&st, &i, false)?;
    let old = st.devices.row(&id).await?;
    if let Some(h) = &i.host {
        st.cfg
            .policy
            .resolve(h, i.wsman_port.unwrap_or(old.wsman_port as u16))
            .await
            .map_err(|e| ApiError::forbidden(format!("destino no permitido: {e}")))?;
    }
    let ts = now();
    let mut tx = st.db.begin().await?;
    sqlx::query(
        "UPDATE devices SET name = COALESCE(?, name), host = COALESCE(?, host), username = COALESCE(?, username),
            wsman_port = COALESCE(?, wsman_port), redirection_port = COALESCE(?, redirection_port), tls = COALESCE(?, tls),
            kvm_transport = COALESCE(?, kvm_transport), keyboard_layout = COALESCE(?, keyboard_layout), notes = COALESCE(?, notes),
            updated_at = ? WHERE id = ?",
    )
    .bind(i.name.as_deref().map(str::trim))
    .bind(i.host.as_deref().map(str::trim))
    .bind(i.username.as_deref().map(str::trim))
    .bind(i.wsman_port.map(i64::from))
    .bind(i.redirection_port.map(i64::from))
    .bind(i.tls)
    .bind(&i.kvm_transport)
    .bind(&i.keyboard_layout)
    .bind(&i.notes)
    .bind(&ts)
    .bind(&id)
    .execute(&mut *tx)
    .await?;
    if let Some(p) = &i.password {
        sqlx::query(
            "UPDATE device_credentials SET password_enc = ?, updated_at = ? WHERE device_id = ?",
        )
        .bind(st.crypto.encrypt(p, &id))
        .bind(&ts)
        .bind(&id)
        .execute(&mut *tx)
        .await?;
    }
    if let Some(p) = &i.rfb_password {
        let enc = (!p.is_empty()).then(|| st.crypto.encrypt(p, &format!("{id}:rfb")));
        sqlx::query("UPDATE device_credentials SET rfb_password_enc = ?, updated_at = ? WHERE device_id = ?")
            .bind(enc)
            .bind(&ts)
            .bind(&id)
            .execute(&mut *tx)
            .await?;
    }
    set_tags_groups(&mut tx, &id, &i).await?;
    set_wol_mac(&mut tx, &id, &i).await?;
    tx.commit().await?;
    let row = st.devices.row(&id).await?;
    let changed: Vec<&str> = [
        ("name", i.name.is_some()),
        ("host", i.host.is_some()),
        ("username", i.username.is_some()),
        ("password", i.password.is_some()),
        (
            "ports",
            i.wsman_port.is_some() || i.redirection_port.is_some(),
        ),
        ("tls", i.tls.is_some()),
        ("kvm_transport", i.kvm_transport.is_some()),
        ("keyboard_layout", i.keyboard_layout.is_some()),
        ("tags", i.tags.is_some()),
        ("groups", i.group_ids.is_some()),
        ("wol_mac", i.wol_mac.is_some()),
    ]
    .into_iter()
    .filter_map(|(k, v)| v.then_some(k))
    .collect();
    audit::record(
        &st.db,
        Some(&u.username),
        Some((&id, &old.name)),
        "device.update",
        "success",
        None,
        &uuid::Uuid::new_v4().to_string(),
        Some(json!({ "fields": changed })),
    )
    .await;
    st.emit(Event::DevicesChanged);
    Ok(Json(view(&st, row).await?))
}

pub async fn delete(
    State(st): State<AppState>,
    u: AuthUser,
    Path(id): Path<String>,
) -> ApiResult<StatusCode> {
    let row = st.devices.row(&id).await?;
    st.sessions.close_device(&id, "dispositivo eliminado");
    st.media.unmount(&id).await;
    sqlx::query("DELETE FROM devices WHERE id = ?")
        .bind(&id)
        .execute(&st.db)
        .await?;
    st.devices.forget(&id);
    audit::record(
        &st.db,
        Some(&u.username),
        Some((&id, &row.name)),
        "device.delete",
        "success",
        None,
        &uuid::Uuid::new_v4().to_string(),
        None,
    )
    .await;
    st.emit(Event::DevicesChanged);
    Ok(StatusCode::NO_CONTENT)
}

/// Import AMT_DEFAULT_* once. Later panel edits (or deletion) are never overwritten.
pub async fn import_env_device(st: &AppState) -> Result<(), String> {
    let Some(d) = st.cfg.default_device.clone() else {
        return Ok(());
    };
    let done: Option<String> =
        sqlx::query_scalar("SELECT value FROM app_settings WHERE key = 'env_device_imported'")
            .fetch_optional(&st.db)
            .await
            .map_err(|e| e.to_string())?;
    if done.is_some() {
        return Ok(());
    }
    let i = DeviceInput {
        name: Some(d.name),
        host: Some(d.host),
        username: Some(d.username),
        password: Some(d.password),
        rfb_password: None,
        wsman_port: None,
        redirection_port: None,
        tls: Some(d.tls),
        kvm_transport: None,
        keyboard_layout: None,
        notes: Some("Importado desde variables de entorno".into()),
        tags: None,
        group_ids: None,
        wol_mac: None,
    };
    validate(st, &i, true).map_err(|e| e.message)?;
    let id = insert_device(st, &i, "env").await.map_err(|e| e.message)?;
    sqlx::query("INSERT INTO app_settings (key, value) VALUES ('env_device_imported', ?)")
        .bind(&id)
        .execute(&st.db)
        .await
        .map_err(|e| e.to_string())?;
    tracing::info!(device_id = %id, "dispositivo inicial importado desde el entorno");
    Ok(())
}
