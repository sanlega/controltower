//! Network boot (PXE) of the uploaded ISOs: proxyDHCP + TFTP chain to iPXE, then iPXE pulls
//! kernel/initrd/root image straight out of the ISO over HTTP. Who boots what is decided by
//! assignments (MAC → image); unknown machines are ignored or offered a menu.

pub mod dhcp;
pub mod http;
pub mod iso;
pub mod nbd;
pub mod profiles;
pub mod tftp;

use std::collections::BTreeMap;
use std::net::{IpAddr, Ipv4Addr, SocketAddr};
use std::sync::{Mutex, RwLock};

use axum::Json;
use axum::extract::{Path, State};
use axum::http::StatusCode;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use crate::amt::boot::{BootOptions, BootTarget};
use crate::app::AppState;
use crate::auth::AuthUser;
use crate::db::now;
use crate::devices::wol::{format_mac, parse_mac};
use crate::error::{ApiError, ApiResult};

const KEY: &str = "pxe";
const SECRET_KEY: &str = "pxe_secret";
const STATUS_KEY: &str = "pxe_status";

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(default, deny_unknown_fields)]
pub struct Settings {
    /// Answer PXE clients at all (listeners stay bound either way).
    pub enabled: bool,
    /// LAN address PXE clients use to reach this server; None = detect.
    pub server_ip: Option<Ipv4Addr>,
    /// "ignore": only machines with an assignment boot from the network. "menu": others get a menu.
    pub unknown_clients: String,
    /// iPXE build for UEFI: ipxe.efi (own drivers) or snponly.efi (firmware's network driver).
    pub efi_binary: String,
    pub menu_timeout_seconds: u32,
}

impl Default for Settings {
    fn default() -> Self {
        Settings {
            enabled: false,
            server_ip: None,
            unknown_clients: "ignore".into(),
            efi_binary: "snponly.efi".into(),
            menu_timeout_seconds: 20,
        }
    }
}

#[derive(Default)]
pub struct Pxe {
    settings: RwLock<Settings>,
    secret: RwLock<String>,
    /// Listener name → "ok …" or the bind error.
    status: Mutex<BTreeMap<&'static str, String>>,
}

impl Pxe {
    pub fn settings(&self) -> Settings {
        self.settings.read().unwrap().clone()
    }
    fn set_status(&self, k: &'static str, v: String) {
        self.status.lock().unwrap().insert(k, v);
    }
    /// Unguessable per-image path key: HMAC-like sha256(secret:image).
    pub fn key(&self, image_id: &str) -> String {
        crate::security::sha256_hex(&format!("{}:{image_id}", self.secret.read().unwrap()))[..32]
            .to_string()
    }
    pub async fn load(&self, db: &sqlx::SqlitePool) {
        let get = |k: &'static str| {
            sqlx::query_scalar::<_, String>("SELECT value FROM app_settings WHERE key = ?")
                .bind(k)
                .fetch_optional(db)
        };
        if let Ok(Some(v)) = get(KEY).await
            && let Ok(s) = serde_json::from_str(&v)
        {
            *self.settings.write().unwrap() = s;
        }
        // Both processes may start at once: insert-if-missing, then read the winner back.
        let _ = sqlx::query("INSERT OR IGNORE INTO app_settings (key, value) VALUES (?, ?)")
            .bind(SECRET_KEY)
            .bind(crate::security::random_token())
            .execute(db)
            .await;
        let Ok(Some(secret)) = get(SECRET_KEY).await else {
            return;
        };
        *self.secret.write().unwrap() = secret;
    }
}

/// The server's LAN address: the setting, else the local address that routes to the first
/// allowed IPv4 network (works under `network_mode: host`).
pub fn server_ip(st: &AppState) -> Option<Ipv4Addr> {
    st.pxe.settings().server_ip.or_else(|| lan_ip(st))
}

/// Local address that routes to the first allowed network: None when this process is not
/// on the LAN (e.g. a Docker bridge network), where PXE clients can't reach it.
fn lan_ip(st: &AppState) -> Option<Ipv4Addr> {
    st.cfg.policy.cidrs.iter().find_map(|n| {
        let ipnet::IpNet::V4(n) = n else { return None };
        let probe = std::net::UdpSocket::bind("0.0.0.0:0").ok()?;
        probe
            .connect((Ipv4Addr::from(u32::from(n.network()) + 1), 9))
            .ok()?;
        match probe.local_addr().ok()?.ip() {
            IpAddr::V4(ip) if n.contains(&ip) => Some(ip),
            _ => None,
        }
    })
}

/// Base URL of the PXE HTTP listener as clients see it.
pub fn http_url(st: &AppState) -> Option<String> {
    let port = st.cfg.pxe_http_bind?.port();
    Some(format!("http://{}:{port}", server_ip(st)?))
}

fn in_allowed(st: &AppState, ip: IpAddr) -> bool {
    st.cfg.policy.cidrs.iter().any(|n| n.contains(&ip))
}

pub async fn log(st: &AppState, mac: Option<&str>, ip: Option<IpAddr>, kind: &str, detail: &str) {
    let _ =
        sqlx::query("INSERT INTO pxe_events (ts, mac, ip, kind, detail) VALUES (?, ?, ?, ?, ?)")
            .bind(now())
            .bind(mac)
            .bind(ip.map(|i| i.to_string()))
            .bind(kind)
            .bind(detail)
            .execute(&st.db)
            .await;
    let _ =
        sqlx::query("DELETE FROM pxe_events WHERE id <= (SELECT MAX(id) - 1000 FROM pxe_events)")
            .execute(&st.db)
            .await;
}

/// Active assignment for a MAC: (assignment id, image id, once).
pub async fn assignment_for(st: &AppState, mac: &str) -> Option<(String, String, bool)> {
    sqlx::query_as(
        "SELECT id, image_id, once FROM pxe_assignments WHERE mac = ? AND consumed_at IS NULL",
    )
    .bind(mac)
    .fetch_optional(&st.db)
    .await
    .ok()
    .flatten()
}

/// Bind the PXE listeners. Failures are recorded in the status (shown in the UI), not fatal.
pub fn spawn(st: AppState) {
    if !st.cfg.pxe_listen {
        return;
    }
    for port in [67u16, 4011] {
        let st = st.clone();
        tokio::spawn(async move { dhcp_loop(st, port).await });
    }
    // Pick up settings saved by the web process and publish our status for its UI.
    let s1 = st.clone();
    tokio::spawn(async move {
        loop {
            s1.pxe.load(&s1.db).await;
            let _ = sqlx::query("INSERT INTO app_settings (key, value) VALUES (?, ?) ON CONFLICT(key) DO UPDATE SET value = excluded.value")
                .bind(STATUS_KEY)
                .bind(service_status(&s1).to_string())
                .execute(&s1.db)
                .await;
            tokio::time::sleep(std::time::Duration::from_secs(5)).await;
        }
    });
    let s2 = st.clone();
    tokio::spawn(async move { tftp_loop(s2).await });
    let s3 = st.clone();
    tokio::spawn(async move {
        match tokio::net::TcpListener::bind(("0.0.0.0", nbd::PORT)).await {
            Ok(l) => {
                s3.pxe
                    .set_status("nbd", format!("ok 0.0.0.0:{}", nbd::PORT));
                nbd::listen(s3, l).await;
            }
            Err(e) => s3
                .pxe
                .set_status("nbd", format!("error al escuchar en {}: {e}", nbd::PORT)),
        }
    });
    if let Some(bind) = st.cfg.pxe_http_bind {
        tokio::spawn(async move {
            match tokio::net::TcpListener::bind(bind).await {
                Ok(l) => {
                    st.pxe.set_status("http", format!("ok {bind}"));
                    let app = http::router(st.clone())
                        .into_make_service_with_connect_info::<SocketAddr>();
                    if let Err(e) = axum::serve(l, app).await {
                        st.pxe.set_status("http", format!("error: {e}"));
                    }
                }
                Err(e) => st
                    .pxe
                    .set_status("http", format!("error al escuchar en {bind}: {e}")),
            }
        });
    }
}

fn bind_udp(port: u16) -> std::io::Result<tokio::net::UdpSocket> {
    let s = std::net::UdpSocket::bind(("0.0.0.0", port))?;
    s.set_broadcast(true)?;
    s.set_nonblocking(true)?;
    tokio::net::UdpSocket::from_std(s)
}

async fn dhcp_loop(st: AppState, port: u16) {
    let name = if port == 67 { "dhcp" } else { "dhcp_4011" };
    let sock = match bind_udp(port) {
        Ok(s) => s,
        Err(e) => {
            st.pxe
                .set_status(name, format!("error al escuchar en UDP {port}: {e}"));
            return;
        }
    };
    st.pxe.set_status(name, format!("ok UDP {port}"));
    let mut buf = [0u8; 1500];
    loop {
        let Ok((n, from)) = sock.recv_from(&mut buf).await else {
            continue;
        };
        let Some(req) = dhcp::parse(&buf[..n]) else {
            continue;
        };
        if let Err(e) = answer_dhcp(&st, &sock, port, from, &req).await {
            tracing::debug!(error = %e, "proxyDHCP sin respuesta");
        }
    }
}

async fn answer_dhcp(
    st: &AppState,
    sock: &tokio::net::UdpSocket,
    port: u16,
    from: SocketAddr,
    req: &dhcp::Req,
) -> Result<(), String> {
    let s = st.pxe.settings();
    if !s.enabled || !req.is_pxe() {
        return Ok(());
    }
    let reply_type = match (port, req.msg_type) {
        (67, dhcp::DISCOVER) => dhcp::OFFER,
        // On 67 only REQUESTs aimed at us; on 4011 every REQUEST is for the boot server.
        (67, dhcp::REQUEST) => return Ok(()),
        (_, dhcp::REQUEST) => dhcp::ACK,
        _ => return Ok(()),
    };
    let mac = format_mac(req.mac());
    let assigned = assignment_for(st, &mac).await.is_some();
    if !assigned && s.unknown_clients != "menu" {
        return Ok(());
    }
    let ip = server_ip(st).ok_or("no se conoce la IP del servidor")?;
    let base = http_url(st).ok_or("el servidor HTTP de PXE está desactivado")?;
    let script = format!("{base}/pxe/boot.ipxe?mac={mac}");
    let Some(file) = dhcp::boot_file(req, &script, &s.efi_binary) else {
        log(
            st,
            Some(&mac),
            None,
            "dhcp",
            &format!("arquitectura no soportada ({:?})", req.arch),
        )
        .await;
        return Ok(());
    };
    let pkt = dhcp::reply(req, reply_type, ip, &file);
    let dests = if port == 67 {
        let directed =
            st.cfg
                .policy
                .cidrs
                .iter()
                .find_map(|n| match (n, n.contains(&IpAddr::V4(ip))) {
                    (ipnet::IpNet::V4(n), true) if n.prefix_len() < 31 => Some(n.broadcast()),
                    _ => None,
                });
        dhcp::destinations(req, directed)
    } else {
        vec![from]
    };
    for d in dests {
        sock.send_to(&pkt, d).await.map_err(|e| e.to_string())?;
    }
    let what = if reply_type == dhcp::OFFER {
        "oferta"
    } else {
        "ack 4011"
    };
    log(st, Some(&mac), None, "dhcp", &format!("{what} → {file}")).await;
    Ok(())
}

async fn tftp_loop(st: AppState) {
    let sock = match bind_udp(69) {
        Ok(s) => s,
        Err(e) => {
            st.pxe
                .set_status("tftp", format!("error al escuchar en UDP 69: {e}"));
            return;
        }
    };
    st.pxe.set_status("tftp", "ok UDP 69".into());
    let mut buf = [0u8; 1500];
    loop {
        let Ok((n, from)) = sock.recv_from(&mut buf).await else {
            continue;
        };
        if !st.pxe.settings().enabled || !in_allowed(&st, from.ip()) {
            continue;
        }
        let (st, pkt) = (st.clone(), buf[..n].to_vec());
        tokio::spawn(async move {
            let r = tftp::serve(&st.cfg.pxe_ipxe_dir, from, &pkt).await;
            let detail = match &r {
                Ok(f) => format!("enviado {f}"),
                Err(e) => format!("error: {e}"),
            };
            log(&st, None, Some(from.ip()), "tftp", &detail).await;
        });
    }
}

// ---------- API (under /api/v1/pxe, session required) ----------

/// Status of the listening process (this one, or the APP_MODE=pxe one).
fn service_status(st: &AppState) -> Value {
    json!({
        "listeners": st.pxe.status.lock().unwrap().clone(),
        "lan_ip": lan_ip(st),
        "server_ip": server_ip(st),
        "http_url": http_url(st),
        "at": now(),
    })
}

async fn view(st: &AppState) -> Value {
    let service = if st.cfg.pxe_listen {
        Some(service_status(st))
    } else {
        sqlx::query_scalar::<_, String>("SELECT value FROM app_settings WHERE key = ?")
            .bind(STATUS_KEY)
            .fetch_optional(&st.db)
            .await
            .ok()
            .flatten()
            .and_then(|v| serde_json::from_str::<Value>(&v).ok())
    };
    // The PXE process rewrites its status every 5 s: older means it is not running.
    let running = service.as_ref().is_some_and(|s| {
        s["at"]
            .as_str()
            .and_then(|t| {
                time::OffsetDateTime::parse(t, &time::format_description::well_known::Rfc3339).ok()
            })
            .is_some_and(|t| time::OffsetDateTime::now_utc() - t < time::Duration::seconds(30))
    });
    let files: Vec<Value> = tftp::FILES
        .iter()
        .chain(std::iter::once(&"wimboot"))
        .map(|f| json!({ "name": f, "present": st.cfg.pxe_ipxe_dir.join(f).is_file() }))
        .collect();
    json!({
        "settings": st.pxe.settings(),
        "running": running,
        "service": service,
        "ipxe_files": files,
        "ipxe_dir": st.cfg.pxe_ipxe_dir,
    })
}

/// GET /pxe
pub async fn get(State(st): State<AppState>, _u: AuthUser) -> Json<Value> {
    Json(view(&st).await)
}

/// PUT /pxe/settings (admin)
pub async fn put_settings(
    State(st): State<AppState>,
    u: AuthUser,
    Json(s): Json<Settings>,
) -> ApiResult<Json<Value>> {
    if !["ignore", "menu"].contains(&s.unknown_clients.as_str()) {
        return Err(ApiError::bad_request(
            "unknown_clients debe ser ignore o menu",
        ));
    }
    if !["ipxe.efi", "snponly.efi"].contains(&s.efi_binary.as_str()) {
        return Err(ApiError::bad_request(
            "efi_binary debe ser ipxe.efi o snponly.efi",
        ));
    }
    if s.menu_timeout_seconds > 600 {
        return Err(ApiError::bad_request("menu_timeout_seconds: máximo 600"));
    }
    sqlx::query("INSERT INTO app_settings (key, value) VALUES (?, ?) ON CONFLICT(key) DO UPDATE SET value = excluded.value")
        .bind(KEY)
        .bind(serde_json::to_string(&s).map_err(ApiError::internal)?)
        .execute(&st.db)
        .await?;
    *st.pxe.settings.write().unwrap() = s.clone();
    crate::audit::record(
        &st.db,
        Some(&u.username),
        None,
        "pxe.settings.update",
        "success",
        None,
        &uuid::Uuid::new_v4().to_string(),
        Some(json!(s)),
    )
    .await;
    Ok(Json(view(&st).await))
}

/// Saved per-image override, if any: (mode, kernel, initrds, cmdline).
async fn override_of(
    st: &AppState,
    image_id: &str,
) -> ApiResult<Option<(String, String, String, String)>> {
    Ok(
        sqlx::query_as(
            "SELECT mode, kernel, initrds, cmdline FROM pxe_profiles WHERE image_id = ?",
        )
        .bind(image_id)
        .fetch_optional(&st.db)
        .await?,
    )
}

/// What will boot for an image: (detected, effective).
pub async fn boot_for(
    st: &AppState,
    image_id: &str,
    stored: &str,
) -> ApiResult<(profiles::Boot, profiles::Boot)> {
    let path = st.cfg.media_path.join(stored);
    let detected =
        tokio::task::spawn_blocking(move || iso::Iso::open(&path).map(|i| profiles::detect(&i)))
            .await
            .map_err(ApiError::internal)?
            .unwrap_or_else(|_| profiles::Boot {
                kind: "sanboot".into(),
                ..Default::default()
            });
    let effective = match override_of(st, image_id).await? {
        Some((m, _, _, _)) if m == "sanboot" => profiles::Boot {
            kind: "sanboot".into(),
            ..Default::default()
        },
        Some((m, kernel, initrds, cmdline)) if m == "custom" => profiles::Boot {
            kind: "custom".into(),
            kernel,
            initrds: initrds.split_whitespace().map(String::from).collect(),
            cmdline,
        },
        _ => detected.clone(),
    };
    Ok((detected, effective))
}

/// GET /pxe/images — every uploaded image with what PXE would do with it.
pub async fn images(State(st): State<AppState>, _u: AuthUser) -> ApiResult<Json<Value>> {
    let rows: Vec<(String, String, String, i64)> = sqlx::query_as(
        "SELECT id, filename, stored_name, size FROM media_images ORDER BY created_at DESC",
    )
    .fetch_all(&st.db)
    .await?;
    let mut out = vec![];
    for (id, filename, stored, size) in rows {
        let (detected, effective) = boot_for(&st, &id, &stored).await?;
        let mode = override_of(&st, &id)
            .await?
            .map(|o| o.0)
            .unwrap_or_else(|| "auto".into());
        out.push(json!({ "id": id, "filename": filename, "size": size, "mode": mode, "detected": detected, "effective": effective }));
    }
    Ok(Json(json!(out)))
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ProfileInput {
    mode: String,
    #[serde(default)]
    kernel: String,
    #[serde(default)]
    initrds: String,
    #[serde(default)]
    cmdline: String,
}

/// PUT /pxe/images/{id} (admin) — mode auto | sanboot | custom (kernel/initrds/cmdline).
pub async fn put_image(
    State(st): State<AppState>,
    u: AuthUser,
    Path(id): Path<String>,
    Json(p): Json<ProfileInput>,
) -> ApiResult<StatusCode> {
    let exists: Option<String> = sqlx::query_scalar("SELECT id FROM media_images WHERE id = ?")
        .bind(&id)
        .fetch_optional(&st.db)
        .await?;
    exists.ok_or_else(|| ApiError::not_found("imagen no encontrada"))?;
    match p.mode.as_str() {
        "auto" => {
            sqlx::query("DELETE FROM pxe_profiles WHERE image_id = ?")
                .bind(&id)
                .execute(&st.db)
                .await?;
        }
        "sanboot" | "custom" => {
            if p.mode == "custom" && p.kernel.trim().is_empty() {
                return Err(ApiError::bad_request(
                    "indica la ruta del kernel dentro del ISO",
                ));
            }
            // These end up in an iPXE script line: no line breaks.
            if [&p.kernel, &p.initrds, &p.cmdline]
                .iter()
                .any(|f| f.contains(['\r', '\n']) || f.len() > 2000)
            {
                return Err(ApiError::bad_request("valores inválidos"));
            }
            sqlx::query("INSERT INTO pxe_profiles (image_id, mode, kernel, initrds, cmdline, updated_at) VALUES (?, ?, ?, ?, ?, ?)
                         ON CONFLICT(image_id) DO UPDATE SET mode = excluded.mode, kernel = excluded.kernel, initrds = excluded.initrds, cmdline = excluded.cmdline, updated_at = excluded.updated_at")
                .bind(&id)
                .bind(&p.mode)
                .bind(p.kernel.trim().trim_start_matches('/'))
                .bind(p.initrds.trim())
                .bind(p.cmdline.trim())
                .bind(now())
                .execute(&st.db)
                .await?;
        }
        _ => {
            return Err(ApiError::bad_request(
                "mode debe ser auto, sanboot o custom",
            ));
        }
    }
    crate::audit::record(
        &st.db,
        Some(&u.username),
        None,
        "pxe.image.update",
        "success",
        None,
        &uuid::Uuid::new_v4().to_string(),
        Some(json!({ "image_id": id, "mode": p.mode })),
    )
    .await;
    Ok(StatusCode::NO_CONTENT)
}

/// GET /pxe/assignments
pub async fn assignments(State(st): State<AppState>, _u: AuthUser) -> ApiResult<Json<Value>> {
    let rows: Vec<(String, String, Option<String>, Option<String>, String, Option<String>, bool, Option<String>, String, String)> =
        sqlx::query_as(
            "SELECT a.id, a.mac, a.device_id, d.name, a.image_id, i.filename, a.once, a.consumed_at, a.created_by, a.created_at
             FROM pxe_assignments a LEFT JOIN devices d ON d.id = a.device_id LEFT JOIN media_images i ON i.id = a.image_id
             ORDER BY a.created_at DESC",
        )
        .fetch_all(&st.db)
        .await?;
    Ok(Json(json!(rows.into_iter().map(|r| json!({
        "id": r.0, "mac": r.1, "device_id": r.2, "device_name": r.3, "image_id": r.4, "image_name": r.5,
        "once": r.6, "consumed_at": r.7, "created_by": r.8, "created_at": r.9,
    })).collect::<Vec<_>>())))
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub struct AssignInput {
    image_id: String,
    #[serde(default)]
    device_ids: Vec<String>,
    #[serde(default)]
    macs: Vec<String>,
    #[serde(default = "yes")]
    once: bool,
    /// For AMT devices: set the one-time PXE boot override and power on / reset now.
    #[serde(default)]
    boot_now: bool,
}

fn yes() -> bool {
    true
}

/// POST /pxe/assignments — assign an image to AMT devices and/or bare MACs.
pub async fn assign(
    State(st): State<AppState>,
    u: AuthUser,
    Json(a): Json<AssignInput>,
) -> ApiResult<Json<Value>> {
    let image: Option<String> =
        sqlx::query_scalar("SELECT filename FROM media_images WHERE id = ?")
            .bind(&a.image_id)
            .fetch_optional(&st.db)
            .await?;
    let image = image.ok_or_else(|| ApiError::not_found("imagen no encontrada"))?;
    if a.device_ids.is_empty() && a.macs.is_empty() {
        return Err(ApiError::bad_request("elige al menos un equipo o una MAC"));
    }
    let mut targets: Vec<(Option<String>, Result<String, String>)> = vec![];
    for id in &a.device_ids {
        let mac = match st.devices.row(id).await {
            Ok(row) => crate::devices::wol::device_mac(&st, id, &row.settings)
                .await
                .map(format_mac)
                .map_err(|e| e.message),
            Err(e) => Err(e.message),
        };
        targets.push((Some(id.clone()), mac));
    }
    for m in &a.macs {
        targets.push((
            None,
            parse_mac(m)
                .map(format_mac)
                .ok_or(format!("MAC inválida: {m}")),
        ));
    }
    let mut results = vec![];
    for (device_id, mac) in targets {
        let mac = match mac {
            Ok(m) => m,
            Err(e) => {
                results.push(json!({ "device_id": device_id, "ok": false, "error": e }));
                continue;
            }
        };
        sqlx::query("INSERT INTO pxe_assignments (id, mac, device_id, image_id, once, created_by, created_at) VALUES (?, ?, ?, ?, ?, ?, ?)
                     ON CONFLICT(mac) DO UPDATE SET device_id = excluded.device_id, image_id = excluded.image_id, once = excluded.once,
                       consumed_at = NULL, created_by = excluded.created_by, created_at = excluded.created_at")
            .bind(uuid::Uuid::new_v4().to_string())
            .bind(&mac)
            .bind(&device_id)
            .bind(&a.image_id)
            .bind(a.once)
            .bind(&u.username)
            .bind(now())
            .execute(&st.db)
            .await?;
        let mut r = json!({ "device_id": device_id, "mac": mac, "ok": true });
        if a.boot_now
            && let Some(id) = &device_id
        {
            let corr = uuid::Uuid::new_v4().to_string();
            match crate::devices::ops::boot_action(
                &st,
                id,
                BootTarget::Pxe,
                BootOptions::default(),
                true,
                &u.username,
                &corr,
            )
            .await
            {
                Ok(b) => r["boot"] = b,
                Err(e) => {
                    r["ok"] = json!(false);
                    r["error"] =
                        json!(format!("asignado, pero no se pudo arrancar: {}", e.message));
                }
            }
        }
        results.push(r);
    }
    crate::audit::record(
        &st.db,
        Some(&u.username),
        None,
        "pxe.assign",
        "success",
        None,
        &uuid::Uuid::new_v4().to_string(),
        Some(json!({ "image": image, "once": a.once, "boot_now": a.boot_now, "results": results })),
    )
    .await;
    Ok(Json(json!({ "results": results })))
}

/// DELETE /pxe/assignments/{id}
pub async fn unassign(
    State(st): State<AppState>,
    u: AuthUser,
    Path(id): Path<String>,
) -> ApiResult<StatusCode> {
    let r = sqlx::query("DELETE FROM pxe_assignments WHERE id = ?")
        .bind(&id)
        .execute(&st.db)
        .await?;
    if r.rows_affected() == 0 {
        return Err(ApiError::not_found("asignación no encontrada"));
    }
    crate::audit::record(
        &st.db,
        Some(&u.username),
        None,
        "pxe.unassign",
        "success",
        None,
        &uuid::Uuid::new_v4().to_string(),
        Some(json!({ "assignment_id": id })),
    )
    .await;
    Ok(StatusCode::NO_CONTENT)
}

/// GET /pxe/log — last 200 PXE events.
pub async fn get_log(State(st): State<AppState>, _u: AuthUser) -> ApiResult<Json<Value>> {
    let rows: Vec<(i64, String, Option<String>, Option<String>, String, String)> = sqlx::query_as(
        "SELECT id, ts, mac, ip, kind, detail FROM pxe_events ORDER BY id DESC LIMIT 200",
    )
    .fetch_all(&st.db)
    .await?;
    Ok(Json(json!(
        rows.into_iter()
            .map(|r| json!({
                "id": r.0, "ts": r.1, "mac": r.2, "ip": r.3, "kind": r.4, "detail": r.5,
            }))
            .collect::<Vec<_>>()
    )))
}
