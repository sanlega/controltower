//! User management (admin only; the role check lives in the AuthUser extractor).

use axum::Json;
use axum::extract::{Path, State};
use axum::http::StatusCode;
use serde::Deserialize;
use serde_json::{Value, json};

use super::{AuthUser, Role};
use crate::app::AppState;
use crate::audit;
use crate::db::now;
use crate::error::{ApiError, ApiResult};
use crate::security::hash_password;

const MIN_PW: usize = 10;

async fn hash(pw: &str) -> ApiResult<String> {
    if pw.len() < MIN_PW {
        return Err(ApiError::bad_request(format!(
            "la contraseña debe tener al menos {MIN_PW} caracteres"
        )));
    }
    let pw = pw.to_string();
    tokio::task::spawn_blocking(move || hash_password(&pw))
        .await
        .map_err(ApiError::internal)?
        .map_err(ApiError::internal)
}

fn valid_username(u: &str) -> bool {
    (1..=64).contains(&u.len())
        && u.chars()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, '.' | '_' | '-' | '@'))
}

async fn admins(st: &AppState) -> ApiResult<i64> {
    Ok(
        sqlx::query_scalar("SELECT COUNT(*) FROM users WHERE role = 'admin'")
            .fetch_one(&st.db)
            .await?,
    )
}

async fn revoke_sessions(st: &AppState, id: &str) -> ApiResult<()> {
    sqlx::query("UPDATE sessions SET revoked = 1 WHERE user_id = ?")
        .bind(id)
        .execute(&st.db)
        .await?;
    Ok(())
}

async fn log(st: &AppState, u: &AuthUser, action: &str, details: Value) {
    audit::record(
        &st.db,
        Some(&u.username),
        None,
        action,
        "success",
        None,
        &uuid::Uuid::new_v4().to_string(),
        Some(details),
    )
    .await;
}

pub async fn list(State(st): State<AppState>, _u: AuthUser) -> ApiResult<Json<Value>> {
    let rows: Vec<(String, String, String, String, bool, Option<String>)> =
        sqlx::query_as("SELECT id, username, role, created_at, totp_secret IS NOT NULL, tailscale_login FROM users ORDER BY username")
            .fetch_all(&st.db)
            .await?;
    Ok(Json(json!(
        rows.into_iter()
            .map(|(id, username, role, created_at, totp, tl)| json!({
                "id": id, "username": username, "role": role, "created_at": created_at,
                "totp_enabled": totp, "tailscale_login": tl,
            }))
            .collect::<Vec<_>>()
    )))
}

#[derive(Deserialize)]
pub struct NewUser {
    username: String,
    password: String,
    role: Role,
}

pub async fn create(
    State(st): State<AppState>,
    u: AuthUser,
    Json(req): Json<NewUser>,
) -> ApiResult<(StatusCode, Json<Value>)> {
    let username = req.username.trim().to_string();
    if !valid_username(&username) {
        return Err(ApiError::bad_request(
            "usuario inválido: 1–64 caracteres (letras, números, . _ - @)",
        ));
    }
    let h = hash(&req.password).await?;
    let id = uuid::Uuid::new_v4().to_string();
    let ts = now();
    sqlx::query("INSERT INTO users (id, username, password_hash, role, created_at, updated_at) VALUES (?, ?, ?, ?, ?, ?)")
        .bind(&id)
        .bind(&username)
        .bind(h)
        .bind(req.role.as_str())
        .bind(&ts)
        .bind(&ts)
        .execute(&st.db)
        .await?;
    log(
        &st,
        &u,
        "user.create",
        json!({ "username": username, "role": req.role }),
    )
    .await;
    Ok((
        StatusCode::CREATED,
        Json(json!({ "id": id, "username": username, "role": req.role })),
    ))
}

#[derive(Deserialize)]
pub struct UpdateUser {
    role: Option<Role>,
    password: Option<String>,
    /// Turn off the user's two-factor (lost phone).
    #[serde(default)]
    reset_2fa: bool,
    /// Tailscale login ("alice@github") allowed to sign in as this user; "" removes it.
    tailscale_login: Option<String>,
}

pub async fn update(
    State(st): State<AppState>,
    u: AuthUser,
    Path(id): Path<String>,
    Json(req): Json<UpdateUser>,
) -> ApiResult<Json<Value>> {
    let (username, role): (String, String) =
        sqlx::query_as("SELECT username, role FROM users WHERE id = ?")
            .bind(&id)
            .fetch_one(&st.db)
            .await?;
    if let Some(r) = req.role
        && r != Role::Admin
        && role == "admin"
        && admins(&st).await? <= 1
    {
        return Err(ApiError::conflict(
            "last_admin",
            "no se puede quitar el rol al último administrador",
        ));
    }
    if let Some(pw) = &req.password {
        let h = hash(pw).await?;
        sqlx::query("UPDATE users SET password_hash = ?, updated_at = ? WHERE id = ?")
            .bind(h)
            .bind(now())
            .bind(&id)
            .execute(&st.db)
            .await?;
    }
    if let Some(r) = req.role {
        sqlx::query("UPDATE users SET role = ?, updated_at = ? WHERE id = ?")
            .bind(r.as_str())
            .bind(now())
            .bind(&id)
            .execute(&st.db)
            .await?;
    }
    if let Some(tl) = &req.tailscale_login {
        let tl = tl.trim().to_lowercase();
        if tl.len() > 254 || tl.contains(char::is_whitespace) {
            return Err(ApiError::bad_request("login de Tailscale inválido"));
        }
        sqlx::query("UPDATE users SET tailscale_login = ?, updated_at = ? WHERE id = ?")
            .bind((!tl.is_empty()).then_some(tl))
            .bind(now())
            .bind(&id)
            .execute(&st.db)
            .await?;
    }
    if req.reset_2fa {
        sqlx::query("UPDATE users SET totp_secret = NULL, totp_pending = NULL, totp_last_step = NULL WHERE id = ?")
            .bind(&id)
            .execute(&st.db)
            .await?;
    }
    // New password or role: the user signs in again (not for one's own role-less edit).
    if req.password.is_some() || req.role.is_some_and(|r| r.as_str() != role) {
        revoke_sessions(&st, &id).await?;
    }
    log(
        &st,
        &u,
        "user.update",
        json!({ "username": username, "role": req.role, "password_changed": req.password.is_some(), "reset_2fa": req.reset_2fa, "tailscale_login": req.tailscale_login }),
    )
    .await;
    Ok(Json(json!({ "id": id, "username": username })))
}

pub async fn delete(
    State(st): State<AppState>,
    u: AuthUser,
    Path(id): Path<String>,
) -> ApiResult<StatusCode> {
    if id == u.id {
        return Err(ApiError::conflict(
            "self_delete",
            "no puedes borrar tu propio usuario",
        ));
    }
    let (username, role): (String, String) =
        sqlx::query_as("SELECT username, role FROM users WHERE id = ?")
            .bind(&id)
            .fetch_one(&st.db)
            .await?;
    if role == "admin" && admins(&st).await? <= 1 {
        return Err(ApiError::conflict(
            "last_admin",
            "no se puede borrar el último administrador",
        ));
    }
    sqlx::query("DELETE FROM users WHERE id = ?")
        .bind(&id)
        .execute(&st.db)
        .await?;
    log(&st, &u, "user.delete", json!({ "username": username })).await;
    Ok(StatusCode::NO_CONTENT)
}
