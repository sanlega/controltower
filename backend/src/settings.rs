//! Server settings an admin can change at runtime. Environment variables give the defaults;
//! overrides live in `app_settings` (key `tunables`) and apply without a restart.
//! Network policy (allowed CIDRs/ports) is deliberately not here: it stays env-only.

use std::sync::RwLock;
use std::time::Duration;

use axum::Json;
use axum::extract::State;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use crate::app::AppState;
use crate::auth::AuthUser;
use crate::config::Config;
use crate::error::{ApiError, ApiResult};

const KEY: &str = "tunables";

#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct Tunables {
    pub poll_interval_seconds: u64,
    pub max_concurrent_polls: usize,
    pub kvm_max_sessions: usize,
    pub kvm_idle_timeout_seconds: u64,
    pub session_ttl_hours: u64,
    pub media_max_bytes: u64,
    pub history_retention_days: u64,
}

/// One optional value per field: `null` (or absent) means "use the environment default".
#[derive(Debug, Default, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Overrides {
    pub poll_interval_seconds: Option<u64>,
    pub max_concurrent_polls: Option<usize>,
    pub kvm_max_sessions: Option<usize>,
    pub kvm_idle_timeout_seconds: Option<u64>,
    pub session_ttl_hours: Option<u64>,
    pub media_max_bytes: Option<u64>,
    pub history_retention_days: Option<u64>,
}

impl Tunables {
    pub fn from_config(c: &Config) -> Self {
        Tunables {
            poll_interval_seconds: c.poll_interval.as_secs(),
            max_concurrent_polls: c.max_concurrent_polls,
            kvm_max_sessions: c.kvm_max_sessions,
            kvm_idle_timeout_seconds: c.kvm_idle_timeout.as_secs(),
            session_ttl_hours: c.session_ttl.as_secs() / 3600,
            media_max_bytes: c.media_max_bytes,
            history_retention_days: 30,
        }
    }
    pub fn poll_interval(&self) -> Duration {
        Duration::from_secs(self.poll_interval_seconds)
    }
    pub fn kvm_idle_timeout(&self) -> Duration {
        Duration::from_secs(self.kvm_idle_timeout_seconds)
    }
    pub fn session_ttl(&self) -> Duration {
        Duration::from_secs(self.session_ttl_hours * 3600)
    }

    fn apply(mut self, o: &Overrides) -> Self {
        macro_rules! set {
            ($($f:ident),*) => { $( if let Some(v) = o.$f { self.$f = v; } )* };
        }
        set!(
            poll_interval_seconds,
            max_concurrent_polls,
            kvm_max_sessions,
            kvm_idle_timeout_seconds,
            session_ttl_hours,
            media_max_bytes,
            history_retention_days
        );
        self
    }
}

impl Overrides {
    fn validate(&self) -> Result<(), String> {
        fn check<T: PartialOrd + Copy + std::fmt::Display>(
            name: &str,
            v: Option<T>,
            lo: T,
            hi: T,
        ) -> Result<(), String> {
            match v {
                Some(x) if x < lo || x > hi => Err(format!("{name} debe estar entre {lo} y {hi}")),
                _ => Ok(()),
            }
        }
        check("poll_interval_seconds", self.poll_interval_seconds, 5, 3600)?;
        check("max_concurrent_polls", self.max_concurrent_polls, 1, 256)?;
        check("kvm_max_sessions", self.kvm_max_sessions, 1, 64)?;
        check(
            "kvm_idle_timeout_seconds",
            self.kvm_idle_timeout_seconds,
            60,
            86_400,
        )?;
        check("session_ttl_hours", self.session_ttl_hours, 1, 720)?;
        check("media_max_bytes", self.media_max_bytes, 1 << 30, 1 << 44)?;
        check(
            "history_retention_days",
            self.history_retention_days,
            1,
            365,
        )
    }
}

pub struct LiveSettings {
    defaults: Tunables,
    state: RwLock<(Overrides, Tunables)>,
}

impl LiveSettings {
    pub fn new(cfg: &Config) -> Self {
        let d = Tunables::from_config(cfg);
        LiveSettings {
            defaults: d,
            state: RwLock::new((Overrides::default(), d)),
        }
    }

    /// Current effective values.
    pub fn get(&self) -> Tunables {
        self.state.read().unwrap().1
    }

    fn set(&self, o: Overrides) {
        let t = self.defaults.apply(&o);
        *self.state.write().unwrap() = (o, t);
    }

    /// Load stored overrides at startup; a broken row is ignored (env defaults win).
    pub async fn load(&self, db: &sqlx::SqlitePool) {
        let row: Option<String> =
            sqlx::query_scalar("SELECT value FROM app_settings WHERE key = ?")
                .bind(KEY)
                .fetch_optional(db)
                .await
                .ok()
                .flatten();
        if let Some(o) = row.and_then(|s| serde_json::from_str::<Overrides>(&s).ok())
            && o.validate().is_ok()
        {
            self.set(o);
        }
    }
}

fn view(st: &AppState) -> Value {
    let c = &st.cfg;
    let (o, t) = st.live.state.read().unwrap().clone();
    json!({
        "values": t,
        "defaults": st.live.defaults,
        "overrides": o,
        "allowed_cidrs": c.policy.cidrs.iter().map(|n| n.to_string()).collect::<Vec<_>>(),
        "allowed_ports": c.policy.ports,
        "secure_cookies": c.secure_cookies,
        "tailscale_login": c.tailscale_socket.is_some(),
        "version": env!("CARGO_PKG_VERSION"),
    })
}

/// GET /settings
pub async fn get(State(st): State<AppState>, _u: AuthUser) -> Json<Value> {
    Json(view(&st))
}

/// PUT /settings (admin) — replaces all overrides; send `null` to go back to the env default.
pub async fn put(
    State(st): State<AppState>,
    u: AuthUser,
    Json(o): Json<Overrides>,
) -> ApiResult<Json<Value>> {
    o.validate().map_err(ApiError::bad_request)?;
    sqlx::query("INSERT INTO app_settings (key, value) VALUES (?, ?) ON CONFLICT(key) DO UPDATE SET value = excluded.value")
        .bind(KEY)
        .bind(serde_json::to_string(&o).map_err(ApiError::internal)?)
        .execute(&st.db)
        .await?;
    st.sessions
        .set_kvm_max(st.live.defaults.apply(&o).kvm_max_sessions);
    st.live.set(o.clone());
    crate::audit::record(
        &st.db,
        Some(&u.username),
        None,
        "settings.update",
        "success",
        None,
        &uuid::Uuid::new_v4().to_string(),
        Some(json!(o)),
    )
    .await;
    Ok(Json(view(&st)))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn overrides_apply_and_validate() {
        let d = Tunables {
            poll_interval_seconds: 30,
            max_concurrent_polls: 8,
            kvm_max_sessions: 12,
            kvm_idle_timeout_seconds: 1800,
            session_ttl_hours: 12,
            media_max_bytes: 50 << 30,
            history_retention_days: 30,
        };
        let o = Overrides {
            poll_interval_seconds: Some(10),
            ..Default::default()
        };
        assert!(o.validate().is_ok());
        let t = d.apply(&o);
        assert_eq!(t.poll_interval_seconds, 10);
        assert_eq!(t.kvm_max_sessions, 12);
        let bad = Overrides {
            poll_interval_seconds: Some(1),
            ..Default::default()
        };
        assert!(bad.validate().is_err());
        assert!(serde_json::from_str::<Overrides>(r#"{"allowed_cidrs":["0.0.0.0/0"]}"#).is_err());
    }
}
