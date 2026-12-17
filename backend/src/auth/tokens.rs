//! API tokens: `Authorization: Bearer amtc_…` for scripts and Home Assistant.
//! A token acts as its owner with a role capped at the owner's, and cannot manage the account.

use axum::Json;
use axum::extract::{Path, State};
use axum::http::{Method, StatusCode};
use serde::Deserialize;
use serde_json::{Value, json};

use super::{AuthUser, Role, allowed};
use crate::app::AppState;
use crate::audit;
use crate::db::now;
use crate::error::{ApiError, ApiResult};
use crate::security::{random_token, sha256_hex};

const PREFIX: &str = "amtc_";

/// Bearer authentication, called from the AuthUser extractor.
pub async fn authenticate(
    st: &AppState,
    token: &str,
    method: &Method,
    path: &str,
) -> ApiResult<AuthUser> {
    if !token.starts_with(PREFIX) {
        return Err(ApiError::unauthorized());
    }
    let hash = sha256_hex(token);
    let row: Option<(String, String, String, String, String)> = sqlx::query_as(
        "SELECT t.id, t.role, u.id, u.username, u.role FROM api_tokens t JOIN users u ON u.id = t.user_id
         WHERE t.token_hash = ?",
    )
    .bind(&hash)
    .fetch_optional(&st.db)
    .await?;
    let (tid, trole, uid, username, urole) = row.ok_or_else(ApiError::unauthorized)?;
    // The owner may have been demoted since the token was made: re-cap on every call.
    let role = Role::parse(&trole)
        .unwrap_or(Role::Viewer)
        .min(Role::parse(&urole).unwrap_or(Role::Viewer));
    let path = path.strip_prefix("/api/v1").unwrap_or(path);
    // Tokens run operations; they cannot touch the account, sessions or other tokens.
    if path.starts_with("/auth/") || path.starts_with("/tokens") || path.starts_with("/users") {
        return Err(ApiError::forbidden(
            "un token de API no puede gestionar la cuenta",
        ));
    }
    if !allowed(role, method, path) {
        return Err(ApiError::forbidden(format!(
            "el rol del token ({}) no permite esta acción",
            role.as_str()
        )));
    }
    sqlx::query("UPDATE api_tokens SET last_used_at = ? WHERE id = ?")
        .bind(now())
        .bind(&tid)
        .execute(&st.db)
        .await?;
    Ok(AuthUser {
        id: uid,
        username,
        session_id: format!("token:{tid}"),
        csrf: String::new(),
        role,
    })
}

pub async fn list(State(st): State<AppState>, u: AuthUser) -> ApiResult<Json<Value>> {
    let rows: Vec<(String, String, String, String, Option<String>)> = sqlx::query_as(
        "SELECT id, name, role, created_at, last_used_at FROM api_tokens WHERE user_id = ? ORDER BY created_at",
    )
    .bind(&u.id)
    .fetch_all(&st.db)
    .await?;
    Ok(Json(json!(
        rows.into_iter()
            .map(|(id, name, role, created_at, last_used_at)| json!({
                "id": id, "name": name, "role": role, "created_at": created_at, "last_used_at": last_used_at,
            }))
            .collect::<Vec<_>>()
    )))
}

#[derive(Deserialize)]
pub struct NewToken {
    name: String,
    role: Role,
}

/// POST /tokens — the token is returned once; only its hash is kept.
pub async fn create(
    State(st): State<AppState>,
    u: AuthUser,
    Json(req): Json<NewToken>,
) -> ApiResult<(StatusCode, Json<Value>)> {
    let name = req.name.trim().to_string();
    if name.is_empty() || name.len() > 80 {
        return Err(ApiError::bad_request(
            "ponle un nombre (máx. 80 caracteres)",
        ));
    }
    if req.role.min(u.role) != req.role {
        return Err(ApiError::forbidden(
            "un token no puede tener más permisos que tu usuario",
        ));
    }
    let token = format!("{PREFIX}{}", random_token());
    let id = uuid::Uuid::new_v4().to_string();
    sqlx::query("INSERT INTO api_tokens (id, user_id, name, token_hash, role, created_at) VALUES (?, ?, ?, ?, ?, ?)")
        .bind(&id)
        .bind(&u.id)
        .bind(&name)
        .bind(sha256_hex(&token))
        .bind(req.role.as_str())
        .bind(now())
        .execute(&st.db)
        .await?;
    audit::record(
        &st.db,
        Some(&u.username),
        None,
        "token.create",
        "success",
        None,
        &uuid::Uuid::new_v4().to_string(),
        Some(json!({ "name": name, "role": req.role })),
    )
    .await;
    Ok((
        StatusCode::CREATED,
        Json(json!({ "id": id, "name": name, "role": req.role, "token": token })),
    ))
}

pub async fn delete(
    State(st): State<AppState>,
    u: AuthUser,
    Path(id): Path<String>,
) -> ApiResult<StatusCode> {
    let name: Option<String> =
        sqlx::query_scalar("DELETE FROM api_tokens WHERE id = ? AND user_id = ? RETURNING name")
            .bind(&id)
            .bind(&u.id)
            .fetch_optional(&st.db)
            .await?;
    let name = name.ok_or_else(|| ApiError::not_found("token no encontrado"))?;
    audit::record(
        &st.db,
        Some(&u.username),
        None,
        "token.delete",
        "success",
        None,
        &uuid::Uuid::new_v4().to_string(),
        Some(json!({ "name": name })),
    )
    .await;
    Ok(StatusCode::NO_CONTENT)
}
