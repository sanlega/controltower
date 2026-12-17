use std::net::SocketAddr;
use std::sync::Arc;

use amt_control::app::{AppState, router};
use amt_control::config::Config;
use amt_control::{auth, db, devices, media, monitoring, security, sessions};

#[tokio::main]
async fn main() {
    tracing_subscriber::fmt()
        .with_env_filter(
            tracing_subscriber::EnvFilter::try_from_default_env().unwrap_or_else(|_| "info".into()),
        )
        .init();

    if std::env::args().nth(1).as_deref() == Some("healthcheck") {
        // Used by the Docker HEALTHCHECK (no curl in the image).
        let bind = std::env::var("APP_BIND").unwrap_or_else(|_| "0.0.0.0:8080".into());
        let port = bind.rsplit(':').next().unwrap_or("8080");
        let ok = tokio::net::TcpStream::connect(format!("127.0.0.1:{port}"))
            .await
            .is_ok();
        std::process::exit(if ok { 0 } else { 1 });
    }

    let cfg = match Config::from_env() {
        Ok(c) => c,
        Err(errors) => {
            eprintln!("Configuración inválida:");
            for e in errors {
                eprintln!("  - {e}");
            }
            std::process::exit(2);
        }
    };
    if let Err(e) = run(cfg).await {
        eprintln!("Error fatal: {e}");
        std::process::exit(1);
    }
}

async fn run(cfg: Config) -> Result<(), String> {
    let cfg = Arc::new(cfg);
    tracing::info!(config = ?cfg, "arrancando AMT Control");
    let pool = db::connect(&cfg.database_url).await?;
    let crypto = security::Crypto::new(&cfg.encryption_key);
    let (events, _) = tokio::sync::broadcast::channel(512);
    let st = AppState {
        devices: Arc::new(devices::DeviceManager::new(
            pool.clone(),
            crypto.clone(),
            cfg.clone(),
        )),
        sessions: Arc::new(sessions::SessionRegistry::new(
            pool.clone(),
            cfg.kvm_max_sessions,
        )),
        media: Arc::new(media::MediaManager::new()),
        login_limiter: Arc::new(auth::RateLimiter::new(
            5,
            std::time::Duration::from_secs(15 * 60),
        )),
        live: Arc::new(amt_control::settings::LiveSettings::new(&cfg)),
        pxe: Arc::new(amt_control::pxe::Pxe::default()),
        cfg: cfg.clone(),
        db: pool.clone(),
        crypto,
        events,
    };

    st.live.load(&pool).await;
    st.pxe.load(&pool).await;
    st.sessions.set_kvm_max(st.live.get().kvm_max_sessions);
    // APP_MODE=pxe: a second process on the host network that only runs the PXE listeners
    // (sharing the database); the web process keeps its own network and does everything else.
    if !cfg.pxe_only {
        auth::bootstrap_admin(&st).await?;
        // Sessions and mounts never survive a restart: mark leftovers as closed.
        sqlx::query("UPDATE remote_sessions SET status = 'closed', ended_at = ?, end_reason = 'reinicio del servidor' WHERE ended_at IS NULL")
            .bind(db::now())
            .execute(&pool)
            .await
            .map_err(|e| e.to_string())?;
        sqlx::query("UPDATE media_mounts SET status = 'stopped', ended_at = ?, error = 'reinicio del servidor' WHERE ended_at IS NULL")
            .bind(db::now())
            .execute(&pool)
            .await
            .map_err(|e| e.to_string())?;
        sqlx::query("DELETE FROM sessions WHERE expires_at < ? OR revoked = 1")
            .bind(db::now())
            .execute(&pool)
            .await
            .map_err(|e| e.to_string())?;
        if let Err(e) = devices::import_env_device(&st).await {
            tracing::warn!(error = %e, "no se pudo importar el dispositivo inicial");
        }
        monitoring::spawn(st.clone());
        amt_control::scheduler::spawn(st.clone());
    }
    amt_control::pxe::spawn(st.clone());

    let app = router(st).into_make_service_with_connect_info::<SocketAddr>();
    let listener = tokio::net::TcpListener::bind(cfg.bind)
        .await
        .map_err(|e| format!("no se pudo escuchar en {}: {e}", cfg.bind))?;
    tracing::info!(bind = %cfg.bind, "escuchando");
    axum::serve(listener, app)
        .with_graceful_shutdown(shutdown_signal())
        .await
        .map_err(|e| e.to_string())
}

/// Ctrl+C, or SIGTERM from `docker stop` / Dokploy.
async fn shutdown_signal() {
    #[cfg(unix)]
    {
        let mut term = tokio::signal::unix::signal(tokio::signal::unix::SignalKind::terminate())
            .expect("no se pudo instalar el manejador de SIGTERM");
        tokio::select! {
            _ = tokio::signal::ctrl_c() => {}
            _ = term.recv() => {}
        }
    }
    #[cfg(not(unix))]
    let _ = tokio::signal::ctrl_c().await;
    tracing::info!("apagando");
}
