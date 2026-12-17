//! Bulk operations: run per device independently and record every result.

use std::sync::Arc;

use axum::Json;
use axum::extract::{Path, State};
use serde::Deserialize;
use serde_json::{Value, json};
use tokio::sync::Semaphore;

use crate::amt::boot::BootTarget;
use crate::amt::power::PowerAction;
use crate::app::{AppState, Event};
use crate::audit;
use crate::auth::AuthUser;
use crate::db::now;
use crate::devices::ops;
use crate::error::{ApiError, ApiResult};

#[derive(Debug, Clone, Default, Deserialize)]
pub struct Target {
    #[serde(default)]
    pub device_ids: Vec<String>,
    pub group_id: Option<String>,
    #[serde(default)]
    pub confirm: bool,
}

#[derive(Debug, Clone)]
pub enum Op {
    Power(PowerAction),
    Boot(BootTarget),
    Status,
    Inventory,
    Wol,
}

impl Op {
    /// Inverse of `name()`: "power.on", "boot.pxe", "status", "inventory", "wol".
    pub fn parse(s: &str) -> Option<Op> {
        let q = |x: &str| Value::String(x.to_string());
        match s.split_once('.') {
            Some(("power", a)) => serde_json::from_value(q(a)).ok().map(Op::Power),
            Some(("boot", t)) => serde_json::from_value(q(t)).ok().map(Op::Boot),
            None if s == "status" => Some(Op::Status),
            None if s == "inventory" => Some(Op::Inventory),
            None if s == "wol" => Some(Op::Wol),
            _ => None,
        }
    }
    pub fn name(&self) -> String {
        let v = |x: Value| x.as_str().unwrap_or("?").to_string();
        match self {
            Op::Power(a) => format!("power.{}", v(serde_json::to_value(a).unwrap())),
            Op::Boot(t) => format!("boot.{}", v(serde_json::to_value(t).unwrap())),
            Op::Status => "status".into(),
            Op::Inventory => "inventory".into(),
            Op::Wol => "wol".into(),
        }
    }
    pub fn destructive(&self) -> bool {
        match self {
            Op::Power(a) => a.is_destructive(),
            Op::Boot(t) => *t != BootTarget::Normal,
            _ => false,
        }
    }
}

async fn resolve(st: &AppState, t: &Target) -> ApiResult<Vec<(String, String)>> {
    let mut ids = t.device_ids.clone();
    if let Some(g) = &t.group_id {
        let m: Vec<String> =
            sqlx::query_scalar("SELECT device_id FROM device_group_members WHERE group_id = ?")
                .bind(g)
                .fetch_all(&st.db)
                .await?;
        ids.extend(m);
    }
    ids.sort();
    ids.dedup();
    let mut out = Vec::new();
    for id in ids {
        let name: Option<String> = sqlx::query_scalar("SELECT name FROM devices WHERE id = ?")
            .bind(&id)
            .fetch_optional(&st.db)
            .await?;
        out.push((
            id.clone(),
            name.ok_or_else(|| ApiError::bad_request(format!("dispositivo {id} no existe")))?,
        ));
    }
    if out.is_empty() {
        return Err(ApiError::bad_request("no hay dispositivos seleccionados"));
    }
    Ok(out)
}

async fn start(st: AppState, u: AuthUser, t: Target, op: Op) -> ApiResult<Json<Value>> {
    if op.destructive() && !t.confirm {
        return Err(ApiError::bad_request(
            "operación destructiva: envía confirm=true",
        ));
    }
    let id = run(st, u.username, t, op, None).await?;
    Ok(Json(json!({ "operation_id": id })))
}

/// Starts a bulk operation in the background and returns its id. `task` names the
/// scheduled task that launched it (failures then notify `task_failed`).
pub async fn run(
    st: AppState,
    username: String,
    t: Target,
    op: Op,
    task: Option<String>,
) -> ApiResult<String> {
    let devices = resolve(&st, &t).await?;
    let id = uuid::Uuid::new_v4().to_string();
    let name = op.name();
    let mut tx = st.db.begin().await?;
    sqlx::query("INSERT INTO bulk_operations (id, username, operation, params, status, total, created_at) VALUES (?, ?, ?, ?, 'running', ?, ?)")
        .bind(&id)
        .bind(&username)
        .bind(&name)
        .bind(json!({ "group_id": t.group_id }).to_string())
        .bind(devices.len() as i64)
        .bind(now())
        .execute(&mut *tx)
        .await?;
    for (did, dname) in &devices {
        sqlx::query("INSERT INTO bulk_operation_results (operation_id, device_id, device_name, status) VALUES (?, ?, ?, 'pending')")
            .bind(&id)
            .bind(did)
            .bind(dname)
            .execute(&mut *tx)
            .await?;
    }
    tx.commit().await?;
    audit::record(
        &st.db,
        Some(&username),
        None,
        &format!("bulk.{name}"),
        "accepted",
        None,
        &id,
        Some(json!({ "devices": devices.len(), "task": task })),
    )
    .await;

    let sem = Arc::new(Semaphore::new(st.live.get().max_concurrent_polls));
    let (st2, op_id, op_name) = (st.clone(), id.clone(), name.clone());
    tokio::spawn(async move {
        let mut set = tokio::task::JoinSet::new();
        for (did, _) in devices {
            let (st, sem, op, op_id, user) = (
                st2.clone(),
                sem.clone(),
                op.clone(),
                op_id.clone(),
                username.clone(),
            );
            set.spawn(async move {
                let _p = sem.acquire_owned().await;
                sqlx::query("UPDATE bulk_operation_results SET status = 'running' WHERE operation_id = ? AND device_id = ?").bind(&op_id).bind(&did).execute(&st.db).await.ok();
                // Correlation id = bulk operation id, so audit links global and per-device results.
                let r = match op {
                    Op::Power(a) => ops::power_action(&st, &did, a, &user, &op_id).await.map(|_| "orden aceptada".to_string()),
                    Op::Boot(t) => ops::boot_action(&st, &did, t, Default::default(), true, &user, &op_id).await.map(|_| "arranque configurado".to_string()),
                    Op::Status => ops::refresh_status(&st, &did).await.map(|v| format!("AMT {}", v["amt_state"].as_str().unwrap_or("?"))),
                    Op::Inventory => ops::refresh_inventory(&st, &did).await.map(|_| "inventario actualizado".to_string()),
                    Op::Wol => crate::devices::wol::wake(&st, &did, &user).await.map(|v| format!("Wake-on-LAN enviado a {}", v["mac"].as_str().unwrap_or("?"))),
                };
                let (status, code, msg) = match &r {
                    Ok(m) => ("success", None, m.clone()),
                    Err(e) => ("failure", Some(e.code.clone()), e.message.clone()),
                };
                sqlx::query("UPDATE bulk_operation_results SET status = ?, error_code = ?, message = ?, finished_at = ? WHERE operation_id = ? AND device_id = ?")
                    .bind(status)
                    .bind(&code)
                    .bind(&msg)
                    .bind(now())
                    .bind(&op_id)
                    .bind(&did)
                    .execute(&st.db)
                    .await
                    .ok();
                sqlx::query("UPDATE bulk_operations SET succeeded = succeeded + ?1, failed = failed + (1 - ?1) WHERE id = ?2")
                    .bind(r.is_ok() as i64)
                    .bind(&op_id)
                    .execute(&st.db)
                    .await
                    .ok();
                st.emit(Event::Bulk { operation_id: op_id.clone(), device_id: Some(did), status: status.into() });
            });
        }
        while set.join_next().await.is_some() {}
        sqlx::query(
            "UPDATE bulk_operations SET status = 'completed', finished_at = ? WHERE id = ?",
        )
        .bind(now())
        .bind(&op_id)
        .execute(&st2.db)
        .await
        .ok();
        let failed: Vec<String> = sqlx::query_scalar(
            "SELECT device_name FROM bulk_operation_results
             WHERE operation_id = ? AND status = 'failure' ORDER BY device_name",
        )
        .bind(&op_id)
        .fetch_all(&st2.db)
        .await
        .unwrap_or_default();
        if !failed.is_empty() {
            let (event, title) = match &task {
                Some(t) => (
                    "task_failed",
                    format!("Tarea «{t}» ({op_name}): {} fallo(s)", failed.len()),
                ),
                None => (
                    "bulk_failed",
                    format!("Operación masiva «{op_name}»: {} fallo(s)", failed.len()),
                ),
            };
            crate::notify::notify(
                &st2,
                event,
                title,
                format!("Fallaron: {}", failed.join(", ")),
            );
        }
        st2.emit(Event::Bulk {
            operation_id: op_id,
            device_id: None,
            status: "completed".into(),
        });
    });
    Ok(id)
}

#[derive(Deserialize)]
pub struct PowerBulk {
    #[serde(flatten)]
    t: Target,
    action: PowerAction,
}
#[derive(Deserialize)]
pub struct BootBulk {
    #[serde(flatten)]
    t: Target,
    target: BootTarget,
}

pub async fn power(
    State(st): State<AppState>,
    u: AuthUser,
    Json(r): Json<PowerBulk>,
) -> ApiResult<Json<Value>> {
    start(st, u, r.t, Op::Power(r.action)).await
}
pub async fn boot(
    State(st): State<AppState>,
    u: AuthUser,
    Json(r): Json<BootBulk>,
) -> ApiResult<Json<Value>> {
    if matches!(
        r.target,
        BootTarget::VirtualMedia | BootTarget::VirtualFloppy
    ) {
        return Err(ApiError::bad_request(
            "el arranque desde medio virtual se hace por equipo, al montar la imagen",
        ));
    }
    start(st, u, r.t, Op::Boot(r.target)).await
}
pub async fn status(
    State(st): State<AppState>,
    u: AuthUser,
    Json(t): Json<Target>,
) -> ApiResult<Json<Value>> {
    start(st, u, t, Op::Status).await
}
pub async fn inventory(
    State(st): State<AppState>,
    u: AuthUser,
    Json(t): Json<Target>,
) -> ApiResult<Json<Value>> {
    start(st, u, t, Op::Inventory).await
}

pub async fn get(
    State(st): State<AppState>,
    _u: AuthUser,
    Path(id): Path<String>,
) -> ApiResult<Json<Value>> {
    let op: (String, Option<String>, String, String, i64, i64, i64, String, Option<String>) = sqlx::query_as(
        "SELECT id, username, operation, status, total, succeeded, failed, created_at, finished_at FROM bulk_operations WHERE id = ?",
    )
    .bind(&id)
    .fetch_one(&st.db)
    .await?;
    let results: Vec<(String, Option<String>, String, Option<String>, Option<String>, Option<String>)> = sqlx::query_as(
        "SELECT device_id, device_name, status, error_code, message, finished_at FROM bulk_operation_results WHERE operation_id = ? ORDER BY device_name",
    )
    .bind(&id)
    .fetch_all(&st.db)
    .await?;
    Ok(Json(json!({
        "id": op.0, "username": op.1, "operation": op.2, "status": op.3, "total": op.4, "succeeded": op.5, "failed": op.6,
        "created_at": op.7, "finished_at": op.8,
        "results": results.into_iter().map(|r| json!({"device_id": r.0, "device_name": r.1, "status": r.2, "error_code": r.3, "message": r.4, "finished_at": r.5})).collect::<Vec<_>>(),
    })))
}

pub async fn recent(State(st): State<AppState>, _u: AuthUser) -> ApiResult<Json<Value>> {
    let ops: Vec<(String, Option<String>, String, String, i64, i64, i64, String)> = sqlx::query_as(
        "SELECT id, username, operation, status, total, succeeded, failed, created_at FROM bulk_operations ORDER BY created_at DESC LIMIT 20",
    )
    .fetch_all(&st.db)
    .await?;
    Ok(Json(json!(ops
        .into_iter()
        .map(|o| json!({"id": o.0, "username": o.1, "operation": o.2, "status": o.3, "total": o.4, "succeeded": o.5, "failed": o.6, "created_at": o.7}))
        .collect::<Vec<_>>())))
}
pub async fn wol(
    State(st): State<AppState>,
    u: AuthUser,
    Json(t): Json<Target>,
) -> ApiResult<Json<Value>> {
    start(st, u, t, Op::Wol).await
}
