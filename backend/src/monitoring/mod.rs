//! Periodic status polling with a global concurrency limit and per-device backoff.

pub mod history;

use std::collections::HashMap;
use std::sync::Arc;
use std::time::{Duration, Instant};

use tokio::sync::Semaphore;

use crate::app::AppState;

pub fn spawn(st: AppState) {
    tokio::spawn(async move {
        // device id -> (consecutive failures, next poll time)
        let mut backoff: HashMap<String, (u32, Instant)> = HashMap::new();
        let mut last_prune: Option<Instant> = None;
        let mut first = true;
        loop {
            // Settings can change at runtime: read them every round.
            let tun = st.live.get();
            if !first {
                tokio::time::sleep(tun.poll_interval()).await;
            }
            first = false;
            let sem = Arc::new(Semaphore::new(tun.max_concurrent_polls));
            if last_prune.is_none_or(|t| t.elapsed() >= Duration::from_secs(3600)) {
                history::prune(&st).await;
                last_prune = Some(Instant::now());
            }
            let ids: Vec<String> = match sqlx::query_scalar("SELECT id FROM devices")
                .fetch_all(&st.db)
                .await
            {
                Ok(v) => v,
                Err(e) => {
                    tracing::error!(error = %e, "poller: no se pudo leer la lista de dispositivos");
                    continue;
                }
            };
            backoff.retain(|k, _| ids.contains(k));
            let mut set = tokio::task::JoinSet::new();
            for id in ids {
                if backoff
                    .get(&id)
                    .is_some_and(|(_, next)| Instant::now() < *next)
                {
                    continue;
                }
                let (st, sem) = (st.clone(), sem.clone());
                set.spawn(async move {
                    let _p = sem.acquire_owned().await;
                    let ok = crate::devices::ops::refresh_status(&st, &id).await.is_ok();
                    (id, ok)
                });
            }
            while let Some(r) = set.join_next().await {
                let Ok((id, ok)) = r else { continue };
                if ok {
                    backoff.remove(&id);
                } else {
                    let e = backoff.entry(id).or_insert((0, Instant::now()));
                    e.0 += 1;
                    let delay = (tun.poll_interval() * 2u32.saturating_pow(e.0.min(4)))
                        .min(Duration::from_secs(300));
                    e.1 = Instant::now() + delay;
                }
            }
        }
    });
}
