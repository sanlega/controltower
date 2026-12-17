//! Remote (KVM/SOL) session registry: one session per device and kind, ephemeral single-use
//! tokens for the WebSocket, global limits and cancellation.

use std::collections::HashMap;
use std::sync::atomic::{AtomicBool, AtomicU32, AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use serde::Serialize;
use serde_json::json;
use sqlx::SqlitePool;
use tokio_util::sync::CancellationToken;

use crate::db::now;
use crate::error::ApiError;
use crate::security::{ct_eq, random_token, sha256_hex};

const TOKEN_TTL: Duration = Duration::from_secs(30);

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Kind {
    Kvm,
    Sol,
}

#[derive(Debug, Default, Serialize)]
pub struct Stats {
    pub latency_ms: AtomicU64,
    pub bytes_down: AtomicU64,
    pub bytes_up: AtomicU64,
    pub width: AtomicU32,
    pub height: AtomicU32,
}

#[derive(Debug)]
pub struct RemoteSession {
    pub id: String,
    pub device_id: String,
    pub kind: Kind,
    pub user_id: String,
    pub username: String,
    pub transport: String,
    token_hash: String,
    token_expires: Instant,
    claimed: AtomicBool,
    pub cancel: CancellationToken,
    pub status: Mutex<String>,
    pub stats: Stats,
    pub created_at: String,
}

impl RemoteSession {
    pub fn set_status(&self, s: &str) {
        *self.status.lock().unwrap() = s.to_string();
    }

    pub fn summary(&self) -> serde_json::Value {
        json!({
            "id": self.id,
            "device_id": self.device_id,
            "kind": self.kind,
            "transport": self.transport,
            "status": *self.status.lock().unwrap(),
            "username": self.username,
            "created_at": self.created_at,
            "latency_ms": self.stats.latency_ms.load(Ordering::Relaxed),
            "bytes_down": self.stats.bytes_down.load(Ordering::Relaxed),
            "bytes_up": self.stats.bytes_up.load(Ordering::Relaxed),
            "width": self.stats.width.load(Ordering::Relaxed),
            "height": self.stats.height.load(Ordering::Relaxed),
        })
    }

    fn expired_unclaimed(&self) -> bool {
        !self.claimed.load(Ordering::Relaxed) && Instant::now() > self.token_expires
    }
}

pub struct SessionRegistry {
    db: SqlitePool,
    map: Mutex<HashMap<String, Arc<RemoteSession>>>,
    kvm_max: std::sync::atomic::AtomicUsize,
}

impl SessionRegistry {
    pub fn new(db: SqlitePool, kvm_max: usize) -> Self {
        SessionRegistry {
            db,
            map: Mutex::new(HashMap::new()),
            kvm_max: kvm_max.into(),
        }
    }

    pub fn kvm_max(&self) -> usize {
        self.kvm_max.load(std::sync::atomic::Ordering::Relaxed)
    }

    pub fn set_kvm_max(&self, n: usize) {
        self.kvm_max.store(n, std::sync::atomic::Ordering::Relaxed)
    }

    fn sweep(&self) {
        let mut m = self.map.lock().unwrap();
        let stale: Vec<String> = m
            .values()
            .filter(|s| s.expired_unclaimed())
            .map(|s| s.id.clone())
            .collect();
        for id in stale {
            if let Some(s) = m.remove(&id) {
                s.cancel.cancel();
                let db = self.db.clone();
                tokio::spawn(
                    async move { mark_ended(&db, &id, "closed", "token no utilizado").await },
                );
            }
        }
    }

    /// Create a pending session and its one-time token. `takeover` closes an existing session of the same kind.
    #[allow(clippy::too_many_arguments)]
    pub async fn create(
        &self,
        device_id: &str,
        kind: Kind,
        user_id: &str,
        username: &str,
        transport: &str,
        takeover: bool,
    ) -> Result<(Arc<RemoteSession>, String), ApiError> {
        self.sweep();
        let token = random_token();
        let s = {
            let mut m = self.map.lock().unwrap();
            if let Some(existing) = m
                .values()
                .find(|s| s.device_id == device_id && s.kind == kind)
                .cloned()
            {
                if !takeover {
                    return Err(ApiError::conflict(
                        "session_exists",
                        "ya hay una sesión abierta para este equipo (AMT solo admite una); ciérrala o usa takeover",
                    ));
                }
                existing.cancel.cancel();
                m.remove(&existing.id);
            }
            if kind == Kind::Kvm
                && m.values().filter(|s| s.kind == Kind::Kvm).count() >= self.kvm_max()
            {
                return Err(ApiError::conflict(
                    "session_limit",
                    format!("límite de sesiones KVM alcanzado ({})", self.kvm_max()),
                ));
            }
            let s = Arc::new(RemoteSession {
                id: uuid::Uuid::new_v4().to_string(),
                device_id: device_id.into(),
                kind,
                user_id: user_id.into(),
                username: username.into(),
                transport: transport.into(),
                token_hash: sha256_hex(&token),
                token_expires: Instant::now() + TOKEN_TTL,
                claimed: AtomicBool::new(false),
                cancel: CancellationToken::new(),
                status: Mutex::new("pending".into()),
                stats: Stats::default(),
                created_at: now(),
            });
            m.insert(s.id.clone(), s.clone());
            s
        };
        sqlx::query("INSERT INTO remote_sessions (id, device_id, user_id, kind, status, transport, started_at) VALUES (?, ?, ?, ?, 'pending', ?, ?)")
            .bind(&s.id)
            .bind(device_id)
            .bind(user_id)
            .bind(match kind {
                Kind::Kvm => "kvm",
                Kind::Sol => "sol",
            })
            .bind(transport)
            .bind(&s.created_at)
            .execute(&self.db)
            .await?;
        Ok((s, token))
    }

    /// Validate and consume the one-time token (bound to the session and its user).
    pub fn claim(
        &self,
        id: &str,
        token: &str,
        user_id: &str,
        kind: Kind,
    ) -> Result<Arc<RemoteSession>, ApiError> {
        let s = self
            .map
            .lock()
            .unwrap()
            .get(id)
            .cloned()
            .ok_or_else(|| ApiError::not_found("sesión no encontrada o caducada"))?;
        if s.kind != kind
            || s.user_id != user_id
            || !ct_eq(&sha256_hex(token), &s.token_hash)
            || Instant::now() > s.token_expires
        {
            return Err(ApiError::forbidden("token de sesión inválido o caducado"));
        }
        if s.claimed.swap(true, Ordering::SeqCst) {
            return Err(ApiError::forbidden("token de sesión ya utilizado"));
        }
        Ok(s)
    }

    pub fn get(&self, id: &str) -> Option<Arc<RemoteSession>> {
        self.map.lock().unwrap().get(id).cloned()
    }

    pub fn for_device(&self, device_id: &str) -> Vec<serde_json::Value> {
        self.map
            .lock()
            .unwrap()
            .values()
            .filter(|s| s.device_id == device_id)
            .map(|s| s.summary())
            .collect()
    }

    pub fn all(&self) -> Vec<serde_json::Value> {
        self.map
            .lock()
            .unwrap()
            .values()
            .map(|s| s.summary())
            .collect()
    }

    pub fn count(&self, kind: Kind) -> usize {
        self.map
            .lock()
            .unwrap()
            .values()
            .filter(|s| s.kind == kind && s.claimed.load(Ordering::Relaxed))
            .count()
    }

    pub fn close(&self, id: &str) -> bool {
        match self.map.lock().unwrap().remove(id) {
            Some(s) => {
                s.cancel.cancel();
                let db = self.db.clone();
                let id = id.to_string();
                tokio::spawn(async move {
                    mark_ended(&db, &id, "closed", "cerrada por el usuario").await
                });
                true
            }
            None => false,
        }
    }

    pub fn close_device(&self, device_id: &str, reason: &str) {
        let ids: Vec<String> = self
            .map
            .lock()
            .unwrap()
            .values()
            .filter(|s| s.device_id == device_id)
            .map(|s| s.id.clone())
            .collect();
        for id in ids {
            if let Some(s) = self.map.lock().unwrap().remove(&id) {
                s.cancel.cancel();
                let db = self.db.clone();
                let reason = reason.to_string();
                tokio::spawn(async move { mark_ended(&db, &id, "closed", &reason).await });
            }
        }
    }

    /// Called by the bridge when it ends.
    pub async fn finish(&self, id: &str, status: &str, reason: &str) {
        self.map.lock().unwrap().remove(id);
        mark_ended(&self.db, id, status, reason).await;
    }

    pub async fn mark_active(&self, id: &str) {
        sqlx::query("UPDATE remote_sessions SET status = 'active' WHERE id = ?")
            .bind(id)
            .execute(&self.db)
            .await
            .ok();
    }
}

async fn mark_ended(db: &SqlitePool, id: &str, status: &str, reason: &str) {
    sqlx::query("UPDATE remote_sessions SET status = ?, ended_at = ?, end_reason = ? WHERE id = ? AND ended_at IS NULL")
        .bind(status)
        .bind(now())
        .bind(reason)
        .bind(id)
        .execute(db)
        .await
        .ok();
}
