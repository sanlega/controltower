//! SQLite pool (WAL, foreign keys) and versioned migrations with a pre-migration backup.

use std::str::FromStr;
use std::time::Duration;

use sqlx::SqlitePool;
use sqlx::sqlite::{SqliteConnectOptions, SqliteJournalMode, SqlitePoolOptions, SqliteSynchronous};

pub fn now() -> String {
    time::OffsetDateTime::now_utc()
        .format(&time::format_description::well_known::Rfc3339)
        .expect("RFC3339 format")
}

pub fn ts_in(d: Duration) -> String {
    (time::OffsetDateTime::now_utc() + d)
        .format(&time::format_description::well_known::Rfc3339)
        .expect("RFC3339 format")
}

pub async fn connect(url: &str) -> Result<SqlitePool, String> {
    let opts = SqliteConnectOptions::from_str(url)
        .map_err(|e| format!("DATABASE_URL inválida: {e}"))?
        .create_if_missing(true)
        .journal_mode(SqliteJournalMode::Wal)
        .synchronous(SqliteSynchronous::Normal)
        .foreign_keys(true)
        .busy_timeout(Duration::from_secs(5));
    let path = opts.get_filename().to_path_buf();
    if let Some(dir) = path.parent().filter(|d| !d.as_os_str().is_empty()) {
        std::fs::create_dir_all(dir)
            .map_err(|e| format!("no se pudo crear {}: {e}", dir.display()))?;
    }
    let existed = path.exists();
    let pool = SqlitePoolOptions::new()
        .max_connections(8)
        .connect_with(opts)
        .await
        .map_err(|e| format!("no se pudo abrir la base de datos {}: {e}", path.display()))?;

    let migrator = sqlx::migrate!("./migrations");
    if existed {
        let applied: i64 =
            sqlx::query_scalar("SELECT COUNT(*) FROM _sqlx_migrations WHERE success = 1")
                .fetch_one(&pool)
                .await
                .unwrap_or(0);
        if (applied as usize) < migrator.iter().count() {
            let backup = path.with_extension(format!(
                "db.bak-{}",
                time::OffsetDateTime::now_utc().unix_timestamp()
            ));
            sqlx::query("VACUUM INTO ?")
                .bind(backup.to_string_lossy().to_string())
                .execute(&pool)
                .await
                .map_err(|e| format!("no se pudo crear la copia previa a la migración: {e}"))?;
            tracing::info!(backup = %backup.display(), "copia de seguridad previa a la migración creada");
        }
    }
    migrator
        .run(&pool)
        .await
        .map_err(|e| format!("migración fallida: {e}"))?;
    Ok(pool)
}
