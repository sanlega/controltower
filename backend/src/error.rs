//! API error type: stable machine code + human message, JSON encoded.

use axum::Json;
use axum::http::StatusCode;
use axum::response::{IntoResponse, Response};

use crate::amt::AmtError;
use crate::redirection::protocol::RedirError;

#[derive(Debug)]
pub struct ApiError {
    pub status: StatusCode,
    pub code: String,
    pub message: String,
}

pub type ApiResult<T> = Result<T, ApiError>;

impl ApiError {
    pub fn new(status: StatusCode, code: &str, message: impl Into<String>) -> Self {
        ApiError {
            status,
            code: code.into(),
            message: message.into(),
        }
    }
    pub fn bad_request(m: impl Into<String>) -> Self {
        Self::new(StatusCode::BAD_REQUEST, "bad_request", m)
    }
    pub fn not_found(m: impl Into<String>) -> Self {
        Self::new(StatusCode::NOT_FOUND, "not_found", m)
    }
    pub fn unauthorized() -> Self {
        Self::new(
            StatusCode::UNAUTHORIZED,
            "unauthorized",
            "sesión no válida o caducada",
        )
    }
    pub fn forbidden(m: impl Into<String>) -> Self {
        Self::new(StatusCode::FORBIDDEN, "forbidden", m)
    }
    pub fn conflict(code: &str, m: impl Into<String>) -> Self {
        Self::new(StatusCode::CONFLICT, code, m)
    }
    pub fn internal(m: impl std::fmt::Display) -> Self {
        tracing::error!(error = %m, "error interno");
        Self::new(
            StatusCode::INTERNAL_SERVER_ERROR,
            "internal",
            "error interno del servidor",
        )
    }
}

impl IntoResponse for ApiError {
    fn into_response(self) -> Response {
        (
            self.status,
            Json(serde_json::json!({ "error": { "code": self.code, "message": self.message } })),
        )
            .into_response()
    }
}

impl From<sqlx::Error> for ApiError {
    fn from(e: sqlx::Error) -> Self {
        match e {
            sqlx::Error::RowNotFound => ApiError::not_found("no encontrado"),
            sqlx::Error::Database(d) if d.is_unique_violation() => {
                ApiError::conflict("duplicate", "ya existe un elemento con ese nombre")
            }
            e => ApiError::internal(e),
        }
    }
}

impl From<AmtError> for ApiError {
    fn from(e: AmtError) -> Self {
        let status = match &e {
            AmtError::Unsupported(_) => StatusCode::UNPROCESSABLE_ENTITY,
            AmtError::Policy(_) => StatusCode::FORBIDDEN,
            AmtError::Timeout => StatusCode::GATEWAY_TIMEOUT,
            _ => StatusCode::BAD_GATEWAY,
        };
        ApiError::new(status, e.code(), e.to_string())
    }
}

impl From<RedirError> for ApiError {
    fn from(e: RedirError) -> Self {
        ApiError::new(StatusCode::BAD_GATEWAY, e.code(), e.to_string())
    }
}
