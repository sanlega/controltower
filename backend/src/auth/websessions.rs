//! The signed-in user's own browser sessions: list and sign out.

use axum::Json;
use axum::extract::{Path, State};
use axum::http::StatusCode;
use serde_json::{Value, json};

use super::AuthUser;
use crate::app::AppState;
use crate::audit;
use crate::db::now;
use crate::error::{ApiError, ApiResult};

/// GET /auth/sessions
pub async fn list(State(st): State<AppState>, u: AuthUser) -> ApiResult<Json<Value>> {
    let rows: Vec<(
        String,
        String,
        String,
        Option<String>,
        Option<String>,
        Option<String>,
    )> = sqlx::query_as(
        "SELECT id, created_at, last_seen_at, ip, user_agent, method FROM sessions
             WHERE user_id = ? AND revoked = 0 AND expires_at > ? ORDER BY last_seen_at DESC",
    )
    .bind(&u.id)
    .bind(now())
    .fetch_all(&st.db)
    .await?;
    Ok(Json(json!(
        rows.into_iter()
            .map(|(id, created, seen, ip, ua, method)| json!({
                "id": id, "created_at": created, "last_seen_at": seen, "ip": ip,
                "user_agent": ua, "method": method, "current": id == u.session_id,
            }))
            .collect::<Vec<_>>()
    )))
}

async fn log(st: &AppState, u: &AuthUser, action: &str, n: u64) {
    audit::record(
        &st.db,
        Some(&u.username),
        None,
        action,
        "success",
        None,
        &uuid::Uuid::new_v4().to_string(),
        Some(json!({ "sessions": n })),
    )
    .await;
}

/// DELETE /auth/sessions/{id} — only the caller's own sessions.
pub async fn revoke(
    State(st): State<AppState>,
    u: AuthUser,
    Path(id): Path<String>,
) -> ApiResult<StatusCode> {
    let r =
        sqlx::query("UPDATE sessions SET revoked = 1 WHERE id = ? AND user_id = ? AND revoked = 0")
            .bind(&id)
            .bind(&u.id)
            .execute(&st.db)
            .await?;
    if r.rows_affected() == 0 {
        return Err(ApiError::not_found("sesión no encontrada"));
    }
    log(&st, &u, "auth.session_revoke", 1).await;
    Ok(StatusCode::NO_CONTENT)
}

/// POST /auth/sessions/revoke-others — sign out everywhere except this browser.
pub async fn revoke_others(State(st): State<AppState>, u: AuthUser) -> ApiResult<Json<Value>> {
    let r = sqlx::query(
        "UPDATE sessions SET revoked = 1 WHERE user_id = ? AND id != ? AND revoked = 0",
    )
    .bind(&u.id)
    .bind(&u.session_id)
    .execute(&st.db)
    .await?;
    log(&st, &u, "auth.session_revoke_others", r.rows_affected()).await;
    Ok(Json(json!({ "revoked": r.rows_affected() })))
}
