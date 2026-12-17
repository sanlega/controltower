//! Shared application state and router assembly.

use std::sync::Arc;

use axum::Router;
use serde::Serialize;
use sqlx::SqlitePool;
use tokio::sync::broadcast;

use crate::config::Config;
use crate::devices::DeviceManager;
use crate::security::Crypto;
use crate::sessions::SessionRegistry;

/// Live events pushed to browsers over /api/v1/ws/events.
#[derive(Debug, Clone, Serialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum Event {
    DeviceStatus {
        device_id: String,
        status: serde_json::Value,
    },
    DevicesChanged,
    PowerTransition {
        device_id: String,
        action: String,
        state: String,
        confirmed: bool,
    },
    Bulk {
        operation_id: String,
        device_id: Option<String>,
        status: String,
    },
    RemoteSession {
        device_id: String,
        session_id: String,
        kind: String,
        status: String,
    },
    Media {
        device_id: String,
        status: String,
    },
}

#[derive(Clone)]
pub struct AppState {
    pub cfg: Arc<Config>,
    pub db: SqlitePool,
    pub crypto: Crypto,
    pub devices: Arc<DeviceManager>,
    pub sessions: Arc<SessionRegistry>,
    pub media: Arc<crate::media::MediaManager>,
    pub events: broadcast::Sender<Event>,
    pub login_limiter: Arc<crate::auth::RateLimiter>,
    pub live: Arc<crate::settings::LiveSettings>,
    pub pxe: Arc<crate::pxe::Pxe>,
}

impl AppState {
    pub fn emit(&self, e: Event) {
        let _ = self.events.send(e);
    }
}

pub fn router(state: AppState) -> Router {
    use tower_http::services::{ServeDir, ServeFile};

    let index = state.cfg.static_dir.join("index.html");
    let spa = ServeDir::new(&state.cfg.static_dir).fallback(ServeFile::new(index));
    Router::new()
        .nest("/api/v1", crate::api::routes())
        .route("/healthz", axum::routing::get(|| async { "ok" }))
        .route("/mcp", axum::routing::post(crate::mcp::handle))
        .fallback_service(spa)
        .layer(
            tower_http::set_header::SetResponseHeaderLayer::if_not_present(
                axum::http::header::X_CONTENT_TYPE_OPTIONS,
                axum::http::HeaderValue::from_static("nosniff"),
            ),
        )
        .layer(
            tower_http::set_header::SetResponseHeaderLayer::if_not_present(
                axum::http::header::X_FRAME_OPTIONS,
                axum::http::HeaderValue::from_static("DENY"),
            ),
        )
        .layer(
            tower_http::set_header::SetResponseHeaderLayer::if_not_present(
                axum::http::header::REFERRER_POLICY,
                axum::http::HeaderValue::from_static("no-referrer"),
            ),
        )
        .with_state(state)
}
