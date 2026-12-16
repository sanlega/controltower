//! Application audit log. Never stores passwords, tokens, auth headers, KVM content or keystrokes.

use axum::Json;
use axum::extract::{Query, State};
use serde::{Deserialize, Serialize};
use sqlx::SqlitePool;

use crate::app::AppState;
use crate::auth::AuthUser;
use crate::db::now;
use crate::error::ApiResult;

#[allow(clippy::too_many_arguments)]
pub async fn record(
    db: &SqlitePool,
    username: Option<&str>,
    device: Option<(&str, &str)>,
    action: &str,
    result: &str,
    error_code: Option<&str>,
    correlation_id: &str,
    details: Option<serde_json::Value>,
) {
    let r = sqlx::query(
        "INSERT INTO audit_events (ts, username, device_id, device_name, action, result, error_code, correlation_id, details)
         VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?)",
    )
    .bind(now())
    .bind(username)
    .bind(device.map(|d| d.0))
    .bind(device.map(|d| d.1))
    .bind(action)
    .bind(result)
    .bind(error_code)
    .bind(correlation_id)
    .bind(details.map(|d| d.to_string()))
    .execute(db)
    .await;
    if let Err(e) = r {
        tracing::error!(error = %e, action, "no se pudo escribir la auditoría");
    }
}

#[derive(Debug, Serialize, sqlx::FromRow)]
pub struct AuditEvent {
    pub id: i64,
    pub ts: String,
    pub username: Option<String>,
    pub device_id: Option<String>,
    pub device_name: Option<String>,
    pub action: String,
    pub result: String,
    pub error_code: Option<String>,
    pub correlation_id: String,
    pub details: Option<String>,
}

#[derive(Deserialize)]
pub struct AuditQuery {
    q: Option<String>,
    device_id: Option<String>,
    result: Option<String>,
    before: Option<i64>,
    limit: Option<i64>,
}

pub async fn list(
    State(st): State<AppState>,
    _u: AuthUser,
    Query(q): Query<AuditQuery>,
) -> ApiResult<Json<Vec<AuditEvent>>> {
    let like = q.q.map(|s| format!("%{}%", s.replace('%', "")));
    let rows = sqlx::query_as::<_, AuditEvent>(
        "SELECT * FROM audit_events
         WHERE (?1 IS NULL OR action LIKE ?1 OR device_name LIKE ?1 OR username LIKE ?1 OR error_code LIKE ?1 OR correlation_id LIKE ?1)
           AND (?2 IS NULL OR device_id = ?2)
           AND (?3 IS NULL OR result = ?3)
           AND (?4 IS NULL OR id < ?4)
         ORDER BY id DESC LIMIT ?5",
    )
    .bind(like)
    .bind(q.device_id)
    .bind(q.result)
    .bind(q.before)
    .bind(q.limit.unwrap_or(200).clamp(1, 1000))
    .fetch_all(&st.db)
    .await?;
    Ok(Json(rows))
}
