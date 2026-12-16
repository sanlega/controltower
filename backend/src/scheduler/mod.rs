//! Scheduled tasks: weekly bulk operations at a local time (DST-aware via jiff's bundled tzdb).

use std::time::Duration;

use axum::Json;
use axum::extract::{Path, State};
use axum::http::StatusCode;
use jiff::Timestamp;
use jiff::civil::Time;
use jiff::tz::TimeZone;
use serde::Deserialize;
use serde_json::{Value, json};

use crate::app::AppState;
use crate::audit;
use crate::auth::AuthUser;
use crate::bulk::{self, Op, Target};
use crate::db::now;
use crate::error::{ApiError, ApiResult};

/// A run this late (server was down) is skipped instead of firing at a surprising time.
const MAX_LATE_SECS: i64 = 600;

/// Next occurrence strictly after `after`, or None if the schedule is invalid.
pub fn next_run(time: &str, days: &[i8], tz: &str, after: Timestamp) -> Option<Timestamp> {
    let tz = TimeZone::get(tz).ok()?;
    let t: Time = time.parse().ok()?;
    let today = after.to_zoned_datetime(tz.clone()).date();
    (0..8).find_map(|d| {
        let date = today.checked_add(jiff::Span::new().days(d)).ok()?;
        if !days.contains(&date.weekday().to_monday_one_offset()) {
            return None;
        }
        // DST gap: "compatible" disambiguation shifts forward, so the run still happens.
        let ts = date
            .to_datetime(t)
            .to_zoned_datetime(tz.clone())
            .ok()?
            .timestamp();
        (ts > after).then_some(ts)
    })
}

#[derive(Deserialize)]
pub struct TaskInput {
    name: String,
    action: String,
    #[serde(default)]
    device_ids: Vec<String>,
    group_id: Option<String>,
    time: String,
    days: Vec<i8>,
    tz: String,
    #[serde(default = "yes")]
    enabled: bool,
    #[serde(default)]
    confirm: bool,
}
fn yes() -> bool {
    true
}

impl TaskInput {
    fn validate(&self) -> ApiResult<i64> {
        if self.name.trim().is_empty() {
            return Err(ApiError::bad_request("el nombre es obligatorio"));
        }
        let op =
            Op::parse(&self.action).ok_or_else(|| ApiError::bad_request("acción no válida"))?;
        if matches!(op, Op::Boot(_)) {
            return Err(ApiError::bad_request("acción no válida"));
        }
        if op.destructive() && !self.confirm {
            return Err(ApiError::bad_request(
                "operación destructiva: envía confirm=true",
            ));
        }
        if self.device_ids.is_empty() && self.group_id.is_none() {
            return Err(ApiError::bad_request("elige equipos o un grupo"));
        }
        if self.days.is_empty() || self.days.iter().any(|d| !(1..=7).contains(d)) {
            return Err(ApiError::bad_request("elige al menos un día"));
        }
        if TimeZone::get(&self.tz).is_err() {
            return Err(ApiError::bad_request("zona horaria no válida"));
        }
        next_run(&self.time, &self.days, &self.tz, Timestamp::now())
            .map(|t| t.as_second())
            .ok_or_else(|| ApiError::bad_request("hora no válida (HH:MM)"))
    }
}

async fn audit_task(st: &AppState, user: &str, action: &str, details: Value) {
    let corr = uuid::Uuid::new_v4().to_string();
    audit::record(
        &st.db,
        Some(user),
        None,
        action,
        "success",
        None,
        &corr,
        Some(details),
    )
    .await;
}

async fn get_task(st: &AppState, id: &str) -> ApiResult<Value> {
    let r: Option<(String, String, String, String, Option<String>, Option<String>, String, String, String, bool, Option<i64>, Option<String>, Option<String>, Option<String>)> = sqlx::query_as(
        "SELECT t.id, t.name, t.action, t.device_ids, t.group_id, g.name, t.time, t.days, t.tz, t.enabled, t.next_run, t.last_run, t.last_operation_id, t.last_error
         FROM scheduled_tasks t LEFT JOIN device_groups g ON g.id = t.group_id WHERE t.id = ?",
    )
    .bind(id)
    .fetch_optional(&st.db)
    .await?;
    let r = r.ok_or_else(|| ApiError::not_found("tarea no encontrada"))?;
    let last: Option<(String, i64, i64, i64)> = match &r.12 {
        Some(op) => {
            sqlx::query_as(
                "SELECT status, total, succeeded, failed FROM bulk_operations WHERE id = ?",
            )
            .bind(op)
            .fetch_optional(&st.db)
            .await?
        }
        None => None,
    };
    let next =
        r.10.and_then(|s| Timestamp::from_second(s).ok())
            .map(|t| t.to_string());
    Ok(json!({
        "id": r.0, "name": r.1, "action": r.2,
        "device_ids": serde_json::from_str::<Value>(&r.3).unwrap_or(json!([])),
        "group_id": r.4, "group_name": r.5, "time": r.6,
        "days": serde_json::from_str::<Value>(&r.7).unwrap_or(json!([])),
        "tz": r.8, "enabled": r.9, "next_run": if r.9 { next } else { None },
        "last_run": r.11, "last_operation_id": r.12, "last_error": r.13,
        "last_result": last.map(|l| json!({"status": l.0, "total": l.1, "succeeded": l.2, "failed": l.3})),
    }))
}

pub async fn list(State(st): State<AppState>, _u: AuthUser) -> ApiResult<Json<Value>> {
    let ids: Vec<String> = sqlx::query_scalar("SELECT id FROM scheduled_tasks ORDER BY time, name")
        .fetch_all(&st.db)
        .await?;
    let mut out = Vec::new();
    for id in ids {
        out.push(get_task(&st, &id).await?);
    }
    Ok(Json(json!(out)))
}

async fn check_targets(st: &AppState, i: &TaskInput) -> ApiResult<()> {
    for d in &i.device_ids {
        let n: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM devices WHERE id = ?")
            .bind(d)
            .fetch_one(&st.db)
            .await?;
        if n == 0 {
            return Err(ApiError::bad_request(format!("dispositivo {d} no existe")));
        }
    }
    if let Some(g) = &i.group_id {
        let n: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM device_groups WHERE id = ?")
            .bind(g)
            .fetch_one(&st.db)
            .await?;
        if n == 0 {
            return Err(ApiError::bad_request("el grupo no existe"));
        }
    }
    Ok(())
}

pub async fn create(
    State(st): State<AppState>,
    u: AuthUser,
    Json(i): Json<TaskInput>,
) -> ApiResult<(StatusCode, Json<Value>)> {
    let next = i.validate()?;
    check_targets(&st, &i).await?;
    let id = uuid::Uuid::new_v4().to_string();
    sqlx::query("INSERT INTO scheduled_tasks (id, name, action, device_ids, group_id, time, days, tz, enabled, created_by, next_run, created_at) VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?)")
        .bind(&id)
        .bind(i.name.trim())
        .bind(&i.action)
        .bind(json!(i.device_ids).to_string())
        .bind(&i.group_id)
        .bind(&i.time)
        .bind(json!(i.days).to_string())
        .bind(&i.tz)
        .bind(i.enabled)
        .bind(&u.username)
        .bind(next)
        .bind(now())
        .execute(&st.db)
        .await?;
    audit_task(
        &st,
        &u.username,
        "task.create",
        json!({"name": i.name, "action": i.action}),
    )
    .await;
    Ok((StatusCode::CREATED, Json(get_task(&st, &id).await?)))
}

pub async fn update(
    State(st): State<AppState>,
    u: AuthUser,
    Path(id): Path<String>,
    Json(i): Json<TaskInput>,
) -> ApiResult<Json<Value>> {
    get_task(&st, &id).await?;
    let next = i.validate()?;
    check_targets(&st, &i).await?;
    sqlx::query("UPDATE scheduled_tasks SET name = ?, action = ?, device_ids = ?, group_id = ?, time = ?, days = ?, tz = ?, enabled = ?, next_run = ? WHERE id = ?")
        .bind(i.name.trim())
        .bind(&i.action)
        .bind(json!(i.device_ids).to_string())
        .bind(&i.group_id)
        .bind(&i.time)
        .bind(json!(i.days).to_string())
        .bind(&i.tz)
        .bind(i.enabled)
        .bind(next)
        .bind(&id)
        .execute(&st.db)
        .await?;
    audit_task(
        &st,
        &u.username,
        "task.update",
        json!({"name": i.name, "action": i.action, "enabled": i.enabled}),
    )
    .await;
    Ok(Json(get_task(&st, &id).await?))
}

pub async fn delete(
    State(st): State<AppState>,
    u: AuthUser,
    Path(id): Path<String>,
) -> ApiResult<StatusCode> {
    let t = get_task(&st, &id).await?;
    sqlx::query("DELETE FROM scheduled_tasks WHERE id = ?")
        .bind(&id)
        .execute(&st.db)
        .await?;
    audit_task(&st, &u.username, "task.delete", json!({"name": t["name"]})).await;
    Ok(StatusCode::NO_CONTENT)
}

/// Runs the task now (without moving its next scheduled run).
pub async fn run_now(
    State(st): State<AppState>,
    u: AuthUser,
    Path(id): Path<String>,
) -> ApiResult<Json<Value>> {
    get_task(&st, &id).await?;
    let op_id = execute(&st, &id, Some(&u.username)).await?;
    Ok(Json(json!({ "operation_id": op_id })))
}

/// Starts the task's bulk operation and records the outcome on the task.
async fn execute(st: &AppState, id: &str, by: Option<&str>) -> ApiResult<String> {
    let (name, action, device_ids, group_id): (String, String, String, Option<String>) =
        sqlx::query_as(
            "SELECT name, action, device_ids, group_id FROM scheduled_tasks WHERE id = ?",
        )
        .bind(id)
        .fetch_one(&st.db)
        .await?;
    let op = Op::parse(&action).ok_or_else(|| ApiError::bad_request("acción no válida"))?;
    let target = Target {
        device_ids: serde_json::from_str(&device_ids).unwrap_or_default(),
        group_id,
        confirm: true,
    };
    let user = by.map_or_else(|| format!("tarea:{name}"), str::to_string);
    let r = bulk::run(st.clone(), user, target, op, Some(name.clone())).await;
    let (op_id, err) = match &r {
        Ok(o) => (Some(o.clone()), None),
        Err(e) => (None, Some(e.message.clone())),
    };
    sqlx::query("UPDATE scheduled_tasks SET last_run = ?, last_operation_id = ?, last_error = ? WHERE id = ?")
        .bind(now())
        .bind(&op_id)
        .bind(&err)
        .bind(id)
        .execute(&st.db)
        .await?;
    if let Some(e) = &err {
        crate::notify::notify(
            st,
            "task_failed",
            format!("Tarea «{name}» no se pudo lanzar"),
            e.clone(),
        );
    }
    r
}

/// Fires due tasks every 20 s.
pub fn spawn(st: AppState) {
    tokio::spawn(async move {
        let mut tick = tokio::time::interval(Duration::from_secs(20));
        loop {
            tick.tick().await;
            if let Err(e) = tick_once(&st).await {
                tracing::error!(error = %e.message, "scheduler: fallo al revisar tareas");
            }
        }
    });
}

pub async fn tick_once(st: &AppState) -> ApiResult<()> {
    let now_ts = Timestamp::now();
    let due: Vec<(String, String, String, String, String, i64)> = sqlx::query_as(
        "SELECT id, name, time, days, tz, next_run FROM scheduled_tasks WHERE enabled = 1 AND next_run IS NOT NULL AND next_run <= ?",
    )
    .bind(now_ts.as_second())
    .fetch_all(&st.db)
    .await?;
    for (id, name, time, days, tz, due_at) in due {
        let days: Vec<i8> = serde_json::from_str(&days).unwrap_or_default();
        let next = next_run(&time, &days, &tz, now_ts).map(|t| t.as_second());
        // Move next_run first so a slow or failing run can never fire twice.
        sqlx::query("UPDATE scheduled_tasks SET next_run = ? WHERE id = ?")
            .bind(next)
            .bind(&id)
            .execute(&st.db)
            .await?;
        if now_ts.as_second() - due_at > MAX_LATE_SECS {
            tracing::warn!(task = %name, "scheduler: ejecución omitida, llegó tarde (servidor parado)");
            sqlx::query("UPDATE scheduled_tasks SET last_error = ? WHERE id = ?")
                .bind("omitida: el servidor no estaba en marcha a la hora programada")
                .bind(&id)
                .execute(&st.db)
                .await?;
            continue;
        }
        tracing::info!(task = %name, "scheduler: lanzando tarea");
        let _ = execute(st, &id, None).await;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn ts(s: &str) -> Timestamp {
        s.parse().unwrap()
    }

    #[test]
    fn next_run_weekly_and_dst() {
        // Wed 2026-12-16 10:00 Madrid (09:00Z): weekday 08:00 -> Thu 08:00 Madrid = 07:00Z.
        let wd = [1, 2, 3, 4, 5];
        assert_eq!(
            next_run("08:00", &wd, "Europe/Madrid", ts("2026-12-16T09:00:00Z")),
            Some(ts("2026-12-17T07:00:00Z"))
        );
        // Fri after 08:00 -> next Monday.
        assert_eq!(
            next_run("08:00", &wd, "Europe/Madrid", ts("2026-12-18T09:00:00Z")),
            Some(ts("2026-12-21T07:00:00Z"))
        );
        // Same day, still ahead.
        assert_eq!(
            next_run("22:30", &[3], "Europe/Madrid", ts("2026-12-16T09:00:00Z")),
            Some(ts("2026-12-16T21:30:00Z"))
        );
        // Summer time: 08:00 Madrid = 06:00Z.
        assert_eq!(
            next_run("08:00", &[1], "Europe/Madrid", ts("2026-07-01T00:00:00Z")),
            Some(ts("2026-07-06T06:00:00Z"))
        );
        // DST gap (02:30 does not exist on 2027-03-28 in Madrid) still fires.
        assert!(next_run("02:30", &[7], "Europe/Madrid", ts("2027-03-27T12:00:00Z")).is_some());
        assert_eq!(
            next_run("25:00", &wd, "Europe/Madrid", Timestamp::now()),
            None
        );
        assert_eq!(next_run("08:00", &wd, "Mars/Base", Timestamp::now()), None);
    }
}
