//! Self-service two-factor setup: /auth/2fa/{setup,enable,disable}.

use axum::Json;
use axum::extract::State;
use axum::http::StatusCode;
use serde::Deserialize;
use serde_json::{Value, json};

use super::{AuthUser, totp};
use crate::app::AppState;
use crate::audit;
use crate::error::{ApiError, ApiResult};
use crate::security::{fill_random, verify_password};

pub fn aad(user_id: &str) -> String {
    format!("totp:{user_id}")
}

/// The decrypted secret of an enabled 2FA user, with the last used step.
pub async fn secret_of(st: &AppState, user_id: &str) -> ApiResult<Option<(Vec<u8>, Option<u64>)>> {
    let row: Option<(Option<Vec<u8>>, Option<i64>)> =
        sqlx::query_as("SELECT totp_secret, totp_last_step FROM users WHERE id = ?")
            .bind(user_id)
            .fetch_optional(&st.db)
            .await?;
    let Some((Some(enc), last)) = row else {
        return Ok(None);
    };
    let b32 = st
        .crypto
        .decrypt(&enc, &aad(user_id))
        .map_err(ApiError::internal)?;
    let key = totp::base32_decode(&b32).ok_or_else(|| ApiError::internal("secreto TOTP dañado"))?;
    Ok(Some((key, last.map(|l| l as u64))))
}

/// Verify a code for a user and burn its time step.
pub async fn check_code(
    st: &AppState,
    user_id: &str,
    key: &[u8],
    last: Option<u64>,
    code: &str,
) -> ApiResult<bool> {
    let Some(step) = totp::verify(key, code, totp::now_step(), last) else {
        return Ok(false);
    };
    sqlx::query("UPDATE users SET totp_last_step = ? WHERE id = ?")
        .bind(step as i64)
        .bind(user_id)
        .execute(&st.db)
        .await?;
    Ok(true)
}

async fn log(st: &AppState, u: &AuthUser, action: &str, result: &str) {
    audit::record(
        &st.db,
        Some(&u.username),
        None,
        action,
        result,
        None,
        &uuid::Uuid::new_v4().to_string(),
        None,
    )
    .await;
}

/// POST /auth/2fa/setup — new pending secret; 2FA is not active until /enable confirms a code.
pub async fn setup(State(st): State<AppState>, u: AuthUser) -> ApiResult<Json<Value>> {
    let mut key = [0u8; 20];
    fill_random(&mut key);
    let b32 = totp::base32(&key);
    sqlx::query("UPDATE users SET totp_pending = ? WHERE id = ?")
        .bind(st.crypto.encrypt(&b32, &aad(&u.id)))
        .bind(&u.id)
        .execute(&st.db)
        .await?;
    Ok(Json(json!({
        "secret": b32,
        "otpauth_uri": totp::otpauth_uri("AMT Control", &u.username, &b32),
    })))
}

#[derive(Deserialize)]
pub struct CodeReq {
    code: String,
}

/// POST /auth/2fa/enable — confirm the pending secret with a current code.
pub async fn enable(
    State(st): State<AppState>,
    u: AuthUser,
    Json(req): Json<CodeReq>,
) -> ApiResult<StatusCode> {
    let pending: Option<Vec<u8>> =
        sqlx::query_scalar("SELECT totp_pending FROM users WHERE id = ?")
            .bind(&u.id)
            .fetch_one(&st.db)
            .await?;
    let enc = pending.ok_or_else(|| ApiError::bad_request("primero genera el código QR"))?;
    let b32 = st
        .crypto
        .decrypt(&enc, &aad(&u.id))
        .map_err(ApiError::internal)?;
    let key = totp::base32_decode(&b32).ok_or_else(|| ApiError::internal("secreto TOTP dañado"))?;
    let Some(step) = totp::verify(&key, &req.code, totp::now_step(), None) else {
        log(&st, &u, "auth.2fa.enable", "failure").await;
        return Err(ApiError::bad_request(
            "código incorrecto: revisa la hora del móvil y prueba con el siguiente",
        ));
    };
    sqlx::query("UPDATE users SET totp_secret = totp_pending, totp_pending = NULL, totp_last_step = ? WHERE id = ?")
        .bind(step as i64)
        .bind(&u.id)
        .execute(&st.db)
        .await?;
    // Other sessions were opened with a password only: close them.
    sqlx::query("UPDATE sessions SET revoked = 1 WHERE user_id = ? AND id != ?")
        .bind(&u.id)
        .bind(&u.session_id)
        .execute(&st.db)
        .await?;
    log(&st, &u, "auth.2fa.enable", "success").await;
    Ok(StatusCode::NO_CONTENT)
}

#[derive(Deserialize)]
pub struct DisableReq {
    password: String,
    code: String,
}

/// POST /auth/2fa/disable — needs the password and a current code.
pub async fn disable(
    State(st): State<AppState>,
    u: AuthUser,
    Json(req): Json<DisableReq>,
) -> ApiResult<StatusCode> {
    let hash: String = sqlx::query_scalar("SELECT password_hash FROM users WHERE id = ?")
        .bind(&u.id)
        .fetch_one(&st.db)
        .await?;
    let pw = req.password.clone();
    let pw_ok = tokio::task::spawn_blocking(move || verify_password(&pw, &hash))
        .await
        .unwrap_or(false);
    let code_ok = match secret_of(&st, &u.id).await? {
        Some((key, last)) => pw_ok && check_code(&st, &u.id, &key, last, &req.code).await?,
        None => {
            return Err(ApiError::bad_request(
                "la verificación en dos pasos no está activada",
            ));
        }
    };
    if !code_ok {
        log(&st, &u, "auth.2fa.disable", "failure").await;
        return Err(ApiError::forbidden("contraseña o código incorrectos"));
    }
    sqlx::query("UPDATE users SET totp_secret = NULL, totp_pending = NULL, totp_last_step = NULL WHERE id = ?")
        .bind(&u.id)
        .execute(&st.db)
        .await?;
    log(&st, &u, "auth.2fa.disable", "success").await;
    Ok(StatusCode::NO_CONTENT)
}
