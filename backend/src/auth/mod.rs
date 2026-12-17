//! Local authentication: Argon2id passwords, cookie sessions, CSRF, roles, login rate limiting.

use std::collections::HashMap;
use std::net::SocketAddr;
use std::sync::Mutex;
use std::time::{Duration, Instant};

use axum::extract::{ConnectInfo, FromRequestParts, State};
use axum::http::request::Parts;
use axum::http::{HeaderMap, Method, StatusCode};
use axum::routing::{get, post};
use axum::{Json, Router};
use axum_extra::extract::cookie::{Cookie, CookieJar, SameSite};
use serde::Deserialize;
use serde_json::json;

use crate::app::AppState;
use crate::audit;
use crate::db::{now, ts_in};
use crate::error::{ApiError, ApiResult};
use crate::security::{ct_eq, hash_password, random_token, sha256_hex, verify_password};

pub const COOKIE: &str = "amt_session";
const CSRF_HEADER: &str = "x-csrf-token";

#[derive(Debug, Clone)]
pub struct AuthUser {
    pub id: String,
    pub username: String,
    pub session_id: String,
    pub csrf: String,
    pub role: Role,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Role {
    Admin,
    Operator,
    Viewer,
}

impl Role {
    fn rank(self) -> u8 {
        match self {
            Role::Viewer => 0,
            Role::Operator => 1,
            Role::Admin => 2,
        }
    }
    /// The lesser of two roles (a token never exceeds its owner).
    pub fn min(self, other: Role) -> Role {
        if self.rank() <= other.rank() {
            self
        } else {
            other
        }
    }
    pub fn parse(s: &str) -> Option<Role> {
        match s {
            "admin" => Some(Role::Admin),
            "operator" => Some(Role::Operator),
            "viewer" => Some(Role::Viewer),
            _ => None,
        }
    }
    pub fn as_str(self) -> &'static str {
        match self {
            Role::Admin => "admin",
            Role::Operator => "operator",
            Role::Viewer => "viewer",
        }
    }
}

/// Changes reserved to admins: users, notification channels, audit, adding/removing/editing
/// devices and groups, AMT configuration and network scans.
fn admin_only(method: &Method, path: &str) -> bool {
    let safe = matches!(*method, Method::GET | Method::HEAD | Method::OPTIONS);
    let seg: Vec<&str> = path.trim_matches('/').split('/').collect();
    match seg.as_slice() {
        ["users", ..] | ["notifications", ..] | ["audit", ..] | ["discovery", ..] => true,
        ["groups", ..] | ["settings"] | ["pxe", "settings"] | ["pxe", "images", _] => !safe,
        ["devices"] => !safe,
        ["devices", _] => !safe,
        ["devices", _, "amt-config"] | ["devices", _, "kvm", "enable"] => true,
        _ => false,
    }
}

/// Role check for one API call (`path` relative to /api/v1).
pub fn allowed(role: Role, method: &Method, path: &str) -> bool {
    let safe = matches!(*method, Method::GET | Method::HEAD | Method::OPTIONS);
    match role {
        Role::Admin => true,
        Role::Operator => !admin_only(method, path),
        // Viewers read; the only writes they may do concern their own session.
        Role::Viewer => {
            (safe && !admin_only(method, path))
                || path.starts_with("/auth/")
                || path.starts_with("/tokens")
        }
    }
}

/// Validates the session cookie; for state-changing methods also the CSRF header.
impl FromRequestParts<AppState> for AuthUser {
    type Rejection = ApiError;

    async fn from_request_parts(parts: &mut Parts, st: &AppState) -> Result<Self, Self::Rejection> {
        // Nested routers strip their prefix from `parts.uri`; role rules need the full path.
        let full_path = parts
            .extensions
            .get::<axum::extract::OriginalUri>()
            .map(|u| u.path().to_string())
            .unwrap_or_else(|| parts.uri.path().to_string());
        if let Some(bearer) = parts
            .headers
            .get(axum::http::header::AUTHORIZATION)
            .and_then(|v| v.to_str().ok())
            .and_then(|v| v.strip_prefix("Bearer "))
        {
            return tokens::authenticate(st, bearer.trim(), &parts.method, &full_path).await;
        }
        let jar = CookieJar::from_headers(&parts.headers);
        let token = jar
            .get(COOKIE)
            .map(|c| c.value().to_string())
            .ok_or_else(ApiError::unauthorized)?;
        let sid = sha256_hex(&token);
        let row: Option<(String, String, String, String)> = sqlx::query_as(
            "SELECT u.id, u.username, s.csrf_token, u.role FROM sessions s JOIN users u ON u.id = s.user_id
             WHERE s.id = ? AND s.revoked = 0 AND s.expires_at > ?",
        )
        .bind(&sid)
        .bind(now())
        .fetch_optional(&st.db)
        .await?;
        let (id, username, csrf, role) = row.ok_or_else(ApiError::unauthorized)?;
        let role = Role::parse(&role).unwrap_or(Role::Viewer);

        let safe = matches!(parts.method, Method::GET | Method::HEAD | Method::OPTIONS);
        if !safe {
            let sent = parts
                .headers
                .get(CSRF_HEADER)
                .and_then(|v| v.to_str().ok())
                .unwrap_or("");
            if !ct_eq(sent, &csrf) {
                return Err(ApiError::forbidden("token CSRF inválido"));
            }
        }
        // WebSocket upgrades are GETs: require same-origin to block cross-site WebSocket hijacking.
        if parts.headers.contains_key(axum::http::header::UPGRADE) && !same_origin(parts) {
            return Err(ApiError::forbidden("origen no permitido"));
        }
        let path = full_path.strip_prefix("/api/v1").unwrap_or(&full_path);
        if !allowed(role, &parts.method, path) {
            return Err(ApiError::forbidden(format!(
                "tu rol ({}) no permite esta acción",
                role.as_str()
            )));
        }
        sqlx::query("UPDATE sessions SET last_seen_at = ? WHERE id = ?")
            .bind(now())
            .bind(&sid)
            .execute(&st.db)
            .await?;
        Ok(AuthUser {
            id,
            username,
            session_id: sid,
            csrf,
            role,
        })
    }
}

fn same_origin(parts: &Parts) -> bool {
    let origin = parts
        .headers
        .get(axum::http::header::ORIGIN)
        .and_then(|v| v.to_str().ok());
    let host = parts
        .headers
        .get(axum::http::header::HOST)
        .and_then(|v| v.to_str().ok());
    match (origin, host) {
        (Some(o), Some(h)) => o.split("://").nth(1) == Some(h),
        // Non-browser clients send no Origin; the cookie + ephemeral token still apply.
        (None, _) => true,
        _ => false,
    }
}

/// Fixed-window limiter for failed logins, keyed by IP and by username.
pub struct RateLimiter {
    map: Mutex<HashMap<String, (u32, Instant)>>,
    max: u32,
    window: Duration,
}

impl RateLimiter {
    pub fn new(max: u32, window: Duration) -> Self {
        RateLimiter {
            map: Mutex::new(HashMap::new()),
            max,
            window,
        }
    }
    pub fn blocked(&self, key: &str) -> bool {
        let m = self.map.lock().unwrap();
        m.get(key)
            .is_some_and(|(n, t)| *n >= self.max && t.elapsed() < self.window)
    }
    pub fn fail(&self, key: &str) {
        let mut m = self.map.lock().unwrap();
        let e = m.entry(key.to_string()).or_insert((0, Instant::now()));
        if e.1.elapsed() >= self.window {
            *e = (0, Instant::now());
        }
        e.0 += 1;
        if m.len() > 10_000 {
            let w = self.window;
            m.retain(|_, (_, t)| t.elapsed() < w);
        }
    }
    pub fn reset(&self, key: &str) {
        self.map.lock().unwrap().remove(key);
    }
}

/// Create the admin from ADMIN_USERNAME/ADMIN_PASSWORD on first run only (idempotent).
pub async fn bootstrap_admin(st: &AppState) -> Result<(), String> {
    let count: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM users")
        .fetch_one(&st.db)
        .await
        .map_err(|e| e.to_string())?;
    if count > 0 {
        return Ok(());
    }
    let pw = st
        .cfg
        .admin_password
        .as_deref()
        .ok_or("no hay usuarios: define ADMIN_PASSWORD (mín. 10 caracteres) para crear el administrador inicial")?;
    let hash = hash_password(pw)?;
    let ts = now();
    sqlx::query("INSERT INTO users (id, username, password_hash, created_at, updated_at) VALUES (?, ?, ?, ?, ?)")
        .bind(uuid::Uuid::new_v4().to_string())
        .bind(&st.cfg.admin_username)
        .bind(hash)
        .bind(&ts)
        .bind(&ts)
        .execute(&st.db)
        .await
        .map_err(|e| e.to_string())?;
    tracing::info!(username = %st.cfg.admin_username, "administrador inicial creado");
    Ok(())
}

pub fn routes() -> Router<AppState> {
    Router::new()
        .route("/login", post(login))
        .route("/logout", post(logout))
        .route("/me", get(me))
        .route("/change-password", post(change_password))
        .route("/methods", get(methods))
        .route("/tailscale", post(tailscale_login))
        .route("/2fa/setup", post(twofa::setup))
        .route("/2fa/enable", post(twofa::enable))
        .route("/2fa/disable", post(twofa::disable))
        .route("/sessions", get(websessions::list))
        .route("/sessions/revoke-others", post(websessions::revoke_others))
        .route("/sessions/{id}", axum::routing::delete(websessions::revoke))
}

pub mod tailscale;
pub mod tokens;
pub mod totp;
pub mod twofa;
pub mod users;
pub mod websessions;

#[derive(Deserialize)]
struct LoginReq {
    username: String,
    password: String,
    /// TOTP code, required when the user has two-factor enabled.
    #[serde(default)]
    code: Option<String>,
}

async fn login(
    State(st): State<AppState>,
    ConnectInfo(peer): ConnectInfo<SocketAddr>,
    headers: HeaderMap,
    jar: CookieJar,
    Json(req): Json<LoginReq>,
) -> ApiResult<(CookieJar, Json<serde_json::Value>)> {
    let ip = peer.ip().to_string();
    let ukey = format!("u:{}", req.username.to_lowercase());
    if st.login_limiter.blocked(&ip) || st.login_limiter.blocked(&ukey) {
        return Err(ApiError::new(
            StatusCode::TOO_MANY_REQUESTS,
            "rate_limited",
            "demasiados intentos; espera 15 minutos",
        ));
    }
    let row: Option<(String, String, String, String)> =
        sqlx::query_as("SELECT id, username, password_hash, role FROM users WHERE username = ?")
            .bind(&req.username)
            .fetch_optional(&st.db)
            .await?;
    // Verify even for unknown users to keep timing similar.
    let (ok, user) = match row {
        Some((id, username, hash, role)) => {
            let pw = req.password.clone();
            let ok = tokio::task::spawn_blocking(move || verify_password(&pw, &hash))
                .await
                .unwrap_or(false);
            (ok, Some((id, username, role)))
        }
        None => {
            let pw = req.password.clone();
            let _ = tokio::task::spawn_blocking(move || {
                verify_password(
                    &pw,
                    "$argon2id$v=19$m=19456,t=2,p=1$c2FsdHNhbHQ$aGFzaGhhc2hoYXNoaGFzaA",
                )
            })
            .await;
            (false, None)
        }
    };
    let corr = uuid::Uuid::new_v4().to_string();
    let Some((uid, username, role)) = user.filter(|_| ok) else {
        st.login_limiter.fail(&ip);
        st.login_limiter.fail(&ukey);
        audit::record(
            &st.db,
            Some(&req.username),
            None,
            "auth.login",
            "failure",
            Some("invalid_credentials"),
            &corr,
            None,
        )
        .await;
        return Err(ApiError::new(
            StatusCode::UNAUTHORIZED,
            "invalid_credentials",
            "usuario o contraseña incorrectos",
        ));
    };
    if let Some((key, last)) = twofa::secret_of(&st, &uid).await? {
        let Some(code) = req.code.as_deref().filter(|c| !c.trim().is_empty()) else {
            return Err(ApiError::new(
                StatusCode::UNAUTHORIZED,
                "totp_required",
                "introduce el código de tu app de autenticación",
            ));
        };
        if !twofa::check_code(&st, &uid, &key, last, code).await? {
            st.login_limiter.fail(&ip);
            st.login_limiter.fail(&ukey);
            audit::record(
                &st.db,
                Some(&username),
                None,
                "auth.login",
                "failure",
                Some("invalid_totp"),
                &corr,
                None,
            )
            .await;
            return Err(ApiError::new(
                StatusCode::UNAUTHORIZED,
                "invalid_totp",
                "código de verificación incorrecto",
            ));
        }
    }
    st.login_limiter.reset(&ip);
    st.login_limiter.reset(&ukey);
    start_session(
        &st, jar, &uid, &username, &role, &ip, &headers, "password", &corr,
    )
    .await
}

/// Create a session for a verified user: cookie + CSRF token, audited as auth.login.
async fn start_session(
    st: &AppState,
    jar: CookieJar,
    uid: &str,
    username: &str,
    role: &str,
    ip: &str,
    headers: &HeaderMap,
    method: &str,
    corr: &str,
) -> ApiResult<(CookieJar, Json<serde_json::Value>)> {
    let ua: Option<String> = headers
        .get(axum::http::header::USER_AGENT)
        .and_then(|v| v.to_str().ok())
        .map(|s| s.chars().take(200).collect());
    let token = random_token();
    let csrf = random_token();
    let ts = now();
    sqlx::query("INSERT INTO sessions (id, user_id, csrf_token, created_at, expires_at, last_seen_at, ip, user_agent, method) VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?)")
        .bind(sha256_hex(&token))
        .bind(uid)
        .bind(&csrf)
        .bind(&ts)
        .bind(ts_in(st.live.get().session_ttl()))
        .bind(&ts)
        .bind(ip)
        .bind(ua)
        .bind(method)
        .execute(&st.db)
        .await?;
    audit::record(
        &st.db,
        Some(username),
        None,
        "auth.login",
        "success",
        None,
        corr,
        Some(json!({ "method": method })),
    )
    .await;

    let cookie = Cookie::build((COOKIE, token))
        .http_only(true)
        .secure(st.cfg.secure_cookies)
        .same_site(SameSite::Strict)
        .path("/")
        .max_age(time::Duration::seconds(
            st.live.get().session_ttl().as_secs() as i64,
        ))
        .build();
    Ok((
        jar.add(cookie),
        Json(json!({ "username": username, "csrf_token": csrf, "role": role })),
    ))
}

/// GET /auth/methods (public) — which sign-in methods the login page should offer.
async fn methods(State(st): State<AppState>) -> Json<serde_json::Value> {
    Json(json!({ "password": true, "tailscale": st.cfg.tailscale_socket.is_some() }))
}

/// POST /auth/tailscale (JSON body, so a cross-site form cannot trigger it) — sign in as the
/// app user mapped to the caller's Tailscale identity. Tailscale already authenticated the
/// person and device, so no TOTP is asked here.
async fn tailscale_login(
    State(st): State<AppState>,
    ConnectInfo(peer): ConnectInfo<SocketAddr>,
    headers: HeaderMap,
    jar: CookieJar,
    Json(_): Json<serde_json::Value>,
) -> ApiResult<(CookieJar, Json<serde_json::Value>)> {
    let socket =
        st.cfg.tailscale_socket.clone().ok_or_else(|| {
            ApiError::not_found("el inicio de sesión con Tailscale no está activado")
        })?;
    let ip = peer.ip().to_string();
    if st.login_limiter.blocked(&ip) {
        return Err(ApiError::new(
            StatusCode::TOO_MANY_REQUESTS,
            "rate_limited",
            "demasiados intentos; espera 15 minutos",
        ));
    }
    let corr = uuid::Uuid::new_v4().to_string();
    let login = tailscale::whois(&socket, peer)
        .await
        .map_err(|e| ApiError::new(StatusCode::UNAUTHORIZED, "tailscale_unavailable", e))?;
    let row: Option<(String, String, String)> =
        sqlx::query_as("SELECT id, username, role FROM users WHERE tailscale_login = ?")
            .bind(&login)
            .fetch_optional(&st.db)
            .await?;
    let Some((uid, username, role)) = row else {
        st.login_limiter.fail(&ip);
        audit::record(
            &st.db,
            None,
            None,
            "auth.login",
            "failure",
            Some("tailscale_unmapped"),
            &corr,
            Some(json!({ "method": "tailscale", "tailscale_login": login })),
        )
        .await;
        return Err(ApiError::new(
            StatusCode::UNAUTHORIZED,
            "tailscale_unmapped",
            format!("{login} no está asociado a ningún usuario; pídeselo a un administrador"),
        ));
    };
    start_session(
        &st,
        jar,
        &uid,
        &username,
        &role,
        &ip,
        &headers,
        "tailscale",
        &corr,
    )
    .await
}

async fn logout(
    State(st): State<AppState>,
    user: AuthUser,
    jar: CookieJar,
) -> ApiResult<(CookieJar, StatusCode)> {
    sqlx::query("UPDATE sessions SET revoked = 1 WHERE id = ?")
        .bind(&user.session_id)
        .execute(&st.db)
        .await?;
    audit::record(
        &st.db,
        Some(&user.username),
        None,
        "auth.logout",
        "success",
        None,
        &uuid::Uuid::new_v4().to_string(),
        None,
    )
    .await;
    Ok((
        jar.remove(Cookie::build(COOKIE).path("/")),
        StatusCode::NO_CONTENT,
    ))
}

async fn me(State(st): State<AppState>, user: AuthUser) -> ApiResult<Json<serde_json::Value>> {
    let totp: bool = sqlx::query_scalar("SELECT totp_secret IS NOT NULL FROM users WHERE id = ?")
        .bind(&user.id)
        .fetch_one(&st.db)
        .await?;
    Ok(Json(json!({
        "username": user.username, "csrf_token": user.csrf, "role": user.role, "totp_enabled": totp,
    })))
}

#[derive(Deserialize)]
struct ChangePw {
    current_password: String,
    new_password: String,
}

async fn change_password(
    State(st): State<AppState>,
    user: AuthUser,
    Json(req): Json<ChangePw>,
) -> ApiResult<StatusCode> {
    if req.new_password.len() < 10 {
        return Err(ApiError::bad_request(
            "la nueva contraseña debe tener al menos 10 caracteres",
        ));
    }
    let hash: String = sqlx::query_scalar("SELECT password_hash FROM users WHERE id = ?")
        .bind(&user.id)
        .fetch_one(&st.db)
        .await?;
    let cur = req.current_password.clone();
    if !tokio::task::spawn_blocking(move || verify_password(&cur, &hash))
        .await
        .unwrap_or(false)
    {
        return Err(ApiError::forbidden("la contraseña actual no es correcta"));
    }
    let np = req.new_password.clone();
    let new_hash = tokio::task::spawn_blocking(move || hash_password(&np))
        .await
        .map_err(ApiError::internal)?
        .map_err(ApiError::internal)?;
    sqlx::query("UPDATE users SET password_hash = ?, updated_at = ? WHERE id = ?")
        .bind(new_hash)
        .bind(now())
        .bind(&user.id)
        .execute(&st.db)
        .await?;
    // Revoke every other session of this user.
    sqlx::query("UPDATE sessions SET revoked = 1 WHERE user_id = ? AND id != ?")
        .bind(&user.id)
        .bind(&user.session_id)
        .execute(&st.db)
        .await?;
    audit::record(
        &st.db,
        Some(&user.username),
        None,
        "auth.change_password",
        "success",
        None,
        &uuid::Uuid::new_v4().to_string(),
        None,
    )
    .await;
    Ok(StatusCode::NO_CONTENT)
}

#[cfg(test)]
mod role_tests {
    use super::*;

    #[test]
    fn role_matrix() {
        let (g, p, d, pa) = (Method::GET, Method::POST, Method::DELETE, Method::PATCH);
        // Viewer: reads only, never admin pages.
        assert!(allowed(Role::Viewer, &g, "/devices"));
        assert!(allowed(Role::Viewer, &g, "/devices/x/status"));
        assert!(!allowed(Role::Viewer, &p, "/devices/x/power"));
        assert!(!allowed(Role::Viewer, &p, "/devices/x/kvm/sessions"));
        assert!(!allowed(Role::Viewer, &g, "/audit"));
        assert!(!allowed(Role::Viewer, &g, "/users"));
        assert!(allowed(Role::Viewer, &p, "/auth/logout"));
        assert!(allowed(Role::Viewer, &p, "/auth/change-password"));
        // Operator: operates devices, no admin changes.
        assert!(allowed(Role::Operator, &p, "/devices/x/power"));
        assert!(allowed(Role::Operator, &p, "/devices/x/media/mount"));
        assert!(allowed(Role::Operator, &p, "/bulk/power"));
        assert!(allowed(Role::Operator, &p, "/tasks"));
        assert!(!allowed(Role::Operator, &p, "/devices"));
        assert!(!allowed(Role::Operator, &pa, "/devices/x"));
        assert!(!allowed(Role::Operator, &d, "/devices/x"));
        assert!(!allowed(Role::Operator, &pa, "/devices/x/amt-config"));
        assert!(!allowed(Role::Operator, &p, "/devices/x/kvm/enable"));
        assert!(!allowed(Role::Operator, &p, "/discovery/scan"));
        assert!(!allowed(Role::Operator, &p, "/groups"));
        assert!(allowed(Role::Operator, &g, "/groups"));
        assert!(!allowed(Role::Operator, &g, "/notifications/channels"));
        assert!(allowed(Role::Admin, &d, "/users/x"));
    }
}
