//! REST + WebSocket API under /api/v1. Every route except /auth/login requires a session.

use std::sync::Arc;

use axum::extract::ws::{Message, WebSocketUpgrade};
use axum::extract::{DefaultBodyLimit, Path, Query, State};
use axum::http::StatusCode;
use axum::response::Response;
use axum::routing::{delete, get, patch, post};
use axum::{Json, Router};
use serde::Deserialize;
use serde_json::{Value, json};

use crate::app::{AppState, Event};
use crate::audit;
use crate::auth::{self, AuthUser};
use crate::db::now;
use crate::devices::{self, ops};
use crate::error::{ApiError, ApiResult};
use crate::redirection::keymap::Layout;
use crate::redirection::kvm::{
    self, BridgeOpts, IntelRedirectionKvmTransport, KvmTransport, StandardRfbKvmTransport,
};
use crate::redirection::sol;
use crate::sessions::{Kind, RemoteSession};
use crate::{bulk, media};

pub fn routes() -> Router<AppState> {
    Router::new()
        .nest("/auth", auth::routes())
        .route("/overview", get(overview))
        .route("/devices", get(devices::list).post(devices::create))
        .route(
            "/devices/{id}",
            get(devices::get_one)
                .patch(devices::update)
                .delete(devices::delete),
        )
        .route("/devices/{id}/test", post(ops::test))
        .route("/devices/{id}/status", get(ops::status))
        .route("/devices/{id}/capabilities", get(ops::get_capabilities))
        .route("/devices/{id}/inventory", get(ops::get_inventory))
        .route("/devices/{id}/events", get(ops::get_events))
        .route(
            "/devices/{id}/history",
            get(crate::monitoring::history::get_history),
        )
        .route("/devices/{id}/power", post(ops::post_power))
        .route("/devices/{id}/boot", post(ops::post_boot))
        .route("/devices/{id}/wol", post(devices::wol::post_wol))
        .route("/devices/{id}/kvm/enable", post(ops::kvm_enable))
        .route("/devices/{id}/amt-config", patch(ops::amt_config))
        .route(
            "/devices/{id}/kvm/sessions",
            get(list_sessions).post(create_kvm_session),
        )
        .route("/devices/{id}/kvm/sessions/{sid}", delete(delete_session))
        .route("/devices/{id}/sol/sessions", post(create_sol_session))
        .route("/devices/{id}/sol/sessions/{sid}", delete(delete_session))
        .route("/devices/{id}/media/mount", post(media::mount))
        .route("/devices/{id}/media/unmount", post(media::unmount))
        .route("/devices/{id}/media/status", get(media::status))
        .route("/discovery/scan", post(crate::discovery::scan))
        .route("/inventory", get(ops::all_inventory))
        .route("/sessions", get(all_sessions))
        .route("/groups", get(list_groups).post(create_group))
        .route("/groups/{id}", patch(update_group).delete(delete_group))
        .route("/bulk/power", post(bulk::power))
        .route("/bulk/status", post(bulk::status))
        .route("/bulk/inventory", post(bulk::inventory))
        .route("/bulk/boot", post(bulk::boot))
        .route("/bulk/wol", post(bulk::wol))
        .route("/bulk/operations", get(bulk::recent))
        .route("/bulk/operations/{id}", get(bulk::get))
        .route("/images", get(media::list_images))
        .route("/images/uploads", post(media::start_upload))
        .route(
            "/images/downloads",
            get(media::download::list_downloads).post(media::download::start_download),
        )
        .route(
            "/images/downloads/{id}",
            delete(media::download::cancel_download),
        )
        .route(
            "/images/uploads/{id}",
            get(media::upload_status)
                .put(media::put_chunk)
                .delete(media::cancel_upload)
                .layer(DefaultBodyLimit::max(media::CHUNK_BODY_LIMIT)),
        )
        .route(
            "/images/uploads/{id}/complete",
            post(media::complete_upload),
        )
        .route("/images/{id}", delete(media::delete_image))
        .route("/audit", get(audit::list))
        .route(
            "/tokens",
            get(auth::tokens::list).post(auth::tokens::create),
        )
        .route("/tokens/{id}", delete(auth::tokens::delete))
        .route("/users", get(auth::users::list).post(auth::users::create))
        .route(
            "/users/{id}",
            patch(auth::users::update).delete(auth::users::delete),
        )
        .route(
            "/notifications/channels",
            get(crate::notify::list).post(crate::notify::create),
        )
        .route(
            "/notifications/channels/{id}",
            patch(crate::notify::update).delete(crate::notify::delete),
        )
        .route(
            "/notifications/channels/{id}/test",
            post(crate::notify::test),
        )
        .route(
            "/tasks",
            get(crate::scheduler::list).post(crate::scheduler::create),
        )
        .route(
            "/tasks/{id}",
            patch(crate::scheduler::update).delete(crate::scheduler::delete),
        )
        .route("/tasks/{id}/run", post(crate::scheduler::run_now))
        .route("/settings", get(settings))
        .route("/ws/kvm/{sid}", get(ws_kvm))
        .route("/ws/sol/{sid}", get(ws_sol))
        .route("/ws/events", get(ws_events))
        .layer(DefaultBodyLimit::max(256 * 1024))
}

async fn overview(State(st): State<AppState>, _u: AuthUser) -> ApiResult<Json<Value>> {
    let rows: Vec<(String, String)> =
        sqlx::query_as("SELECT amt_state, power_state FROM device_status")
            .fetch_all(&st.db)
            .await?;
    let total: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM devices")
        .fetch_one(&st.db)
        .await?;
    let last: Option<String> = sqlx::query_scalar("SELECT MAX(last_poll_at) FROM device_status")
        .fetch_one(&st.db)
        .await?;
    let c = |f: &dyn Fn(&(String, String)) -> bool| rows.iter().filter(|r| f(r)).count();
    Ok(Json(json!({
        "total": total,
        "powered_on": c(&|r| r.0 == "online" && r.1 == "on"),
        "powered_off": c(&|r| r.0 == "online" && r.1 == "off"),
        "sleeping": c(&|r| r.0 == "online" && (r.1 == "sleep" || r.1 == "hibernate")),
        "amt_unreachable": c(&|r| r.0 == "offline" || r.0 == "timeout"),
        "auth_errors": c(&|r| r.0 == "auth_failed"),
        "other_errors": c(&|r| r.0 == "protocol_error" || r.0 == "incompatible"),
        "kvm_sessions": st.sessions.count(Kind::Kvm),
        "kvm_max_sessions": st.sessions.kvm_max,
        "last_update": last,
    })))
}

async fn settings(State(st): State<AppState>, _u: AuthUser) -> Json<Value> {
    let c = &st.cfg;
    Json(json!({
        "poll_interval_seconds": c.poll_interval.as_secs(),
        "max_concurrent_polls": c.max_concurrent_polls,
        "allowed_cidrs": c.policy.cidrs.iter().map(|n| n.to_string()).collect::<Vec<_>>(),
        "allowed_ports": c.policy.ports,
        "kvm_max_sessions": c.kvm_max_sessions,
        "kvm_idle_timeout_seconds": c.kvm_idle_timeout.as_secs(),
        "media_max_bytes": c.media_max_bytes,
        "session_ttl_hours": c.session_ttl.as_secs() / 3600,
        "secure_cookies": c.secure_cookies,
        "version": env!("CARGO_PKG_VERSION"),
    }))
}

// ---------- Groups ----------

#[derive(Deserialize)]
struct GroupInput {
    name: Option<String>,
    description: Option<String>,
    color: Option<String>,
}

async fn list_groups(State(st): State<AppState>, _u: AuthUser) -> ApiResult<Json<Value>> {
    let rows: Vec<(String, String, String, String, i64)> = sqlx::query_as(
        "SELECT g.id, g.name, g.description, g.color, (SELECT COUNT(*) FROM device_group_members m WHERE m.group_id = g.id)
         FROM device_groups g ORDER BY g.name COLLATE NOCASE",
    )
    .fetch_all(&st.db)
    .await?;
    let mut out = Vec::new();
    for (id, name, description, color, count) in rows {
        let ids: Vec<String> =
            sqlx::query_scalar("SELECT device_id FROM device_group_members WHERE group_id = ?")
                .bind(&id)
                .fetch_all(&st.db)
                .await?;
        out.push(json!({ "id": id, "name": name, "description": description, "color": color, "device_count": count, "device_ids": ids }));
    }
    Ok(Json(json!(out)))
}

fn valid_color(c: &str) -> bool {
    c.len() == 7 && c.starts_with('#') && c[1..].chars().all(|x| x.is_ascii_hexdigit())
}

async fn create_group(
    State(st): State<AppState>,
    u: AuthUser,
    Json(g): Json<GroupInput>,
) -> ApiResult<(StatusCode, Json<Value>)> {
    let name = g
        .name
        .as_deref()
        .map(str::trim)
        .filter(|n| !n.is_empty() && n.len() <= 60)
        .ok_or_else(|| ApiError::bad_request("nombre de grupo inválido"))?;
    let color = g.color.unwrap_or_else(|| "#22d3ee".into());
    if !valid_color(&color) {
        return Err(ApiError::bad_request("color debe ser #rrggbb"));
    }
    let id = uuid::Uuid::new_v4().to_string();
    sqlx::query("INSERT INTO device_groups (id, name, description, color, created_at) VALUES (?, ?, ?, ?, ?)")
        .bind(&id)
        .bind(name)
        .bind(g.description.unwrap_or_default())
        .bind(&color)
        .bind(now())
        .execute(&st.db)
        .await?;
    audit::record(
        &st.db,
        Some(&u.username),
        None,
        "group.create",
        "success",
        None,
        &uuid::Uuid::new_v4().to_string(),
        Some(json!({"name": name})),
    )
    .await;
    st.emit(Event::DevicesChanged);
    Ok((StatusCode::CREATED, Json(json!({ "id": id }))))
}

async fn update_group(
    State(st): State<AppState>,
    u: AuthUser,
    Path(id): Path<String>,
    Json(g): Json<GroupInput>,
) -> ApiResult<StatusCode> {
    if g.color.as_deref().is_some_and(|c| !valid_color(c)) {
        return Err(ApiError::bad_request("color debe ser #rrggbb"));
    }
    if g.name
        .as_deref()
        .is_some_and(|n| n.trim().is_empty() || n.len() > 60)
    {
        return Err(ApiError::bad_request("nombre de grupo inválido"));
    }
    let r = sqlx::query("UPDATE device_groups SET name = COALESCE(?, name), description = COALESCE(?, description), color = COALESCE(?, color) WHERE id = ?")
        .bind(g.name.as_deref().map(str::trim))
        .bind(g.description)
        .bind(g.color)
        .bind(&id)
        .execute(&st.db)
        .await?;
    if r.rows_affected() == 0 {
        return Err(ApiError::not_found("grupo no encontrado"));
    }
    audit::record(
        &st.db,
        Some(&u.username),
        None,
        "group.update",
        "success",
        None,
        &uuid::Uuid::new_v4().to_string(),
        Some(json!({"group_id": id})),
    )
    .await;
    st.emit(Event::DevicesChanged);
    Ok(StatusCode::NO_CONTENT)
}

async fn delete_group(
    State(st): State<AppState>,
    u: AuthUser,
    Path(id): Path<String>,
) -> ApiResult<StatusCode> {
    let r = sqlx::query("DELETE FROM device_groups WHERE id = ?")
        .bind(&id)
        .execute(&st.db)
        .await?;
    if r.rows_affected() == 0 {
        return Err(ApiError::not_found("grupo no encontrado"));
    }
    audit::record(
        &st.db,
        Some(&u.username),
        None,
        "group.delete",
        "success",
        None,
        &uuid::Uuid::new_v4().to_string(),
        Some(json!({"group_id": id})),
    )
    .await;
    st.emit(Event::DevicesChanged);
    Ok(StatusCode::NO_CONTENT)
}

// ---------- Remote sessions ----------

#[derive(Deserialize, Default)]
struct SessionReq {
    #[serde(default)]
    takeover: bool,
    transport: Option<String>,
    keyboard_layout: Option<String>,
}

async fn create_kvm_session(
    State(st): State<AppState>,
    u: AuthUser,
    Path(id): Path<String>,
    body: Option<Json<SessionReq>>,
) -> ApiResult<Json<Value>> {
    let r = body.map(|b| b.0).unwrap_or_default();
    let row = st.devices.row(&id).await?;
    let transport = r.transport.unwrap_or(row.kvm_transport.clone());
    if transport != "intel" && transport != "rfb" {
        return Err(ApiError::bad_request("transport debe ser intel o rfb"));
    }
    if let Some(l) = &r.keyboard_layout
        && !["physical", "us", "es"].contains(&l.as_str())
    {
        return Err(ApiError::bad_request("keyboard_layout inválido"));
    }
    // Store the layout choice in the transport tag so the WS handler can use it.
    let tag = format!(
        "{transport}:{}",
        r.keyboard_layout.unwrap_or(row.keyboard_layout.clone())
    );
    let (s, token) = st
        .sessions
        .create(&id, Kind::Kvm, &u.id, &u.username, &tag, r.takeover)
        .await?;
    audit::record(
        &st.db,
        Some(&u.username),
        Some((&id, &row.name)),
        "kvm.session.create",
        "success",
        None,
        &s.id,
        Some(json!({"transport": transport})),
    )
    .await;
    st.emit(Event::RemoteSession {
        device_id: id.clone(),
        session_id: s.id.clone(),
        kind: "kvm".into(),
        status: "pending".into(),
    });
    Ok(Json(
        json!({ "session_id": s.id, "token": token, "ws_path": format!("/api/v1/ws/kvm/{}", s.id), "expires_in_seconds": 30 }),
    ))
}

async fn create_sol_session(
    State(st): State<AppState>,
    u: AuthUser,
    Path(id): Path<String>,
    body: Option<Json<SessionReq>>,
) -> ApiResult<Json<Value>> {
    let r = body.map(|b| b.0).unwrap_or_default();
    let row = st.devices.row(&id).await?;
    let (s, token) = st
        .sessions
        .create(&id, Kind::Sol, &u.id, &u.username, "intel", r.takeover)
        .await?;
    audit::record(
        &st.db,
        Some(&u.username),
        Some((&id, &row.name)),
        "sol.session.create",
        "success",
        None,
        &s.id,
        None,
    )
    .await;
    Ok(Json(
        json!({ "session_id": s.id, "token": token, "ws_path": format!("/api/v1/ws/sol/{}", s.id), "expires_in_seconds": 30 }),
    ))
}

async fn list_sessions(
    State(st): State<AppState>,
    _u: AuthUser,
    Path(id): Path<String>,
) -> Json<Value> {
    Json(json!(st.sessions.for_device(&id)))
}

async fn all_sessions(State(st): State<AppState>, _u: AuthUser) -> Json<Value> {
    Json(json!(st.sessions.all()))
}

async fn delete_session(
    State(st): State<AppState>,
    u: AuthUser,
    Path((id, sid)): Path<(String, String)>,
) -> ApiResult<StatusCode> {
    match st.sessions.get(&sid) {
        Some(s) if s.device_id == id => {
            st.sessions.close(&sid);
            audit::record(
                &st.db,
                Some(&u.username),
                None,
                "remote.session.close",
                "success",
                None,
                &sid,
                None,
            )
            .await;
            Ok(StatusCode::NO_CONTENT)
        }
        _ => Err(ApiError::not_found("sesión no encontrada")),
    }
}

#[derive(Deserialize)]
struct TokenQ {
    token: String,
}

async fn ws_kvm(
    State(st): State<AppState>,
    u: AuthUser,
    Path(sid): Path<String>,
    Query(q): Query<TokenQ>,
    ws: WebSocketUpgrade,
) -> ApiResult<Response> {
    let s = st.sessions.claim(&sid, &q.token, &u.id, Kind::Kvm)?;
    Ok(ws
        .max_message_size(1 << 20)
        .on_upgrade(move |mut socket| async move {
            let r: Result<String, String> = async {
                let c = st.devices.conn(&s.device_id).await.map_err(|e| e.message)?;
                let (transport_name, layout) = s
                    .transport
                    .split_once(':')
                    .unwrap_or((&s.transport, "physical"));
                let t: Box<dyn KvmTransport> = if transport_name == "rfb" {
                    Box::new(StandardRfbKvmTransport {
                        addr: c.redir_addr,
                        password: c.rfb_password.clone(),
                        timeout: st.cfg.kvm_connect_timeout,
                    })
                } else {
                    Box::new(IntelRedirectionKvmTransport {
                        addr: c.redir_addr,
                        tls: c.row.tls,
                        user: c.row.username.clone(),
                        pass: c.password.clone(),
                        timeout: st.cfg.kvm_connect_timeout,
                    })
                };
                s.set_status("connecting");
                let up = match t.connect().await {
                    Ok(up) => up,
                    Err(e) => {
                        let r = Err(e.to_string());
                        kvm::close_with_reason(&mut socket, &r).await;
                        return r;
                    }
                };
                st.sessions.mark_active(&s.id).await;
                emit_session(&st, &s, "active");
                kvm::run_bridge(
                    socket,
                    up,
                    BridgeOpts {
                        name: c.row.name.clone(),
                        layout: Layout::parse(layout),
                        idle_timeout: st.cfg.kvm_idle_timeout,
                    },
                    s.clone(),
                )
                .await
            }
            .await;
            end_session(&st, &s, r).await;
        }))
}

async fn ws_sol(
    State(st): State<AppState>,
    u: AuthUser,
    Path(sid): Path<String>,
    Query(q): Query<TokenQ>,
    ws: WebSocketUpgrade,
) -> ApiResult<Response> {
    let s = st.sessions.claim(&sid, &q.token, &u.id, Kind::Sol)?;
    Ok(ws.on_upgrade(move |mut socket| async move {
        let r: Result<String, String> = async {
            let c = st.devices.conn(&s.device_id).await.map_err(|e| e.message)?;
            s.set_status("connecting");
            let conn = match sol::open(
                c.redir_addr,
                c.row.tls,
                &c.row.username,
                &c.password,
                st.cfg.kvm_connect_timeout,
            )
            .await
            {
                Ok(c) => c,
                Err(e) => {
                    let _ = socket
                        .send(Message::Text(
                            format!("\r\n[AMT Control] No se pudo abrir SOL: {e}\r\n").into(),
                        ))
                        .await;
                    return Err(e.to_string());
                }
            };
            st.sessions.mark_active(&s.id).await;
            emit_session(&st, &s, "active");
            sol::run_bridge(socket, conn, s.clone(), st.cfg.kvm_idle_timeout).await
        }
        .await;
        end_session(&st, &s, r).await;
    }))
}

fn emit_session(st: &AppState, s: &RemoteSession, status: &str) {
    let kind = match s.kind {
        Kind::Kvm => "kvm",
        Kind::Sol => "sol",
    };
    st.emit(Event::RemoteSession {
        device_id: s.device_id.clone(),
        session_id: s.id.clone(),
        kind: kind.into(),
        status: status.into(),
    });
}

async fn end_session(st: &AppState, s: &Arc<RemoteSession>, r: Result<String, String>) {
    let (status, reason) = match &r {
        Ok(reason) => ("closed", reason.clone()),
        Err(e) => ("failed", e.clone()),
    };
    tracing::info!(session = %s.id, device = %s.device_id, status, reason = %reason, "sesión remota finalizada");
    st.sessions.finish(&s.id, status, &reason).await;
    let kind = if s.kind == Kind::Kvm { "kvm" } else { "sol" };
    audit::record(
        &st.db,
        Some(&s.username),
        Some((&s.device_id, "")),
        &format!("{kind}.session.end"),
        if r.is_ok() { "success" } else { "failure" },
        r.as_ref().err().map(|_| "session_error"),
        &s.id,
        Some(json!({"reason": reason})),
    )
    .await;
    emit_session(st, s, &format!("{status}: {reason}"));
}

async fn ws_events(State(st): State<AppState>, _u: AuthUser, ws: WebSocketUpgrade) -> Response {
    ws.on_upgrade(move |mut socket| async move {
        let mut rx = st.events.subscribe();
        loop {
            tokio::select! {
                ev = rx.recv() => match ev {
                    Ok(e) => {
                        let txt = serde_json::to_string(&e).unwrap_or_default();
                        if socket.send(Message::Text(txt.into())).await.is_err() { break; }
                    }
                    Err(tokio::sync::broadcast::error::RecvError::Lagged(_)) => {
                        // Tell the client to refetch everything.
                        if socket.send(Message::Text(json!({"type": "resync"}).to_string().into())).await.is_err() { break; }
                    }
                    Err(_) => break,
                },
                m = socket.recv() => match m {
                    Some(Ok(Message::Close(_))) | None | Some(Err(_)) => break,
                    _ => {}
                },
            }
        }
    })
}
