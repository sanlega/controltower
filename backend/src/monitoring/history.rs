//! Status history: per-poll samples aggregated into chart buckets, uptime and state changes.

use axum::Json;
use axum::extract::{Path, Query, State};
use serde::Deserialize;
use serde_json::{Value, json};

use crate::app::AppState;
use crate::auth::AuthUser;
use crate::error::{ApiError, ApiResult};

/// Samples older than this are deleted.
pub const RETENTION_SECS: i64 = 30 * 24 * 3600;
const MAX_BUCKETS: i64 = 120;

#[derive(Deserialize)]
pub struct HistoryQ {
    hours: Option<i64>,
}

pub async fn prune(st: &AppState) {
    let cutoff = time::OffsetDateTime::now_utc().unix_timestamp() - RETENTION_SECS;
    if let Err(e) = sqlx::query("DELETE FROM device_status_history WHERE at < ?")
        .bind(cutoff)
        .execute(&st.db)
        .await
    {
        tracing::warn!(error = %e, "no se pudo podar el historial");
    }
}

/// GET /devices/{id}/history?hours=24 — bucketed uptime/latency plus recent state changes.
pub async fn get_history(
    State(st): State<AppState>,
    _u: AuthUser,
    Path(id): Path<String>,
    Query(q): Query<HistoryQ>,
) -> ApiResult<Json<Value>> {
    st.devices.row(&id).await?;
    let hours = q.hours.unwrap_or(24);
    if !(1..=720).contains(&hours) {
        return Err(ApiError::bad_request("hours debe estar entre 1 y 720"));
    }
    let now = time::OffsetDateTime::now_utc().unix_timestamp();
    let from = now - hours * 3600;
    let bucket = (hours * 3600 / MAX_BUCKETS).max(60);
    let rows: Vec<(i64, i64, i64, i64, Option<f64>)> = sqlx::query_as(
        "SELECT (at / ?1) * ?1 AS t, COUNT(*), SUM(amt_state = 'online'), SUM(power_state = 'on'), AVG(latency_ms)
         FROM device_status_history WHERE device_id = ?2 AND at >= ?3 GROUP BY t ORDER BY t",
    )
    .bind(bucket)
    .bind(&id)
    .bind(from)
    .fetch_all(&st.db)
    .await?;
    let (n, amt_ok, on): (i64, i64, i64) = rows
        .iter()
        .fold((0, 0, 0), |a, r| (a.0 + r.1, a.1 + r.2, a.2 + r.3));
    let lat: Option<f64> = sqlx::query_scalar(
        "SELECT AVG(latency_ms) FROM device_status_history WHERE device_id = ? AND at >= ?",
    )
    .bind(&id)
    .bind(from)
    .fetch_one(&st.db)
    .await?;
    let changes: Vec<(i64, String, String)> = sqlx::query_as(
        "SELECT at, amt_state, power_state FROM (
            SELECT at, amt_state, power_state,
                   LAG(amt_state) OVER w AS pa, LAG(power_state) OVER w AS pp
            FROM device_status_history WHERE device_id = ? AND at >= ? WINDOW w AS (ORDER BY at))
         WHERE pa IS NULL OR pa <> amt_state OR pp <> power_state
         ORDER BY at DESC LIMIT 50",
    )
    .bind(&id)
    .bind(from)
    .fetch_all(&st.db)
    .await?;
    let pct = |x: i64| (n > 0).then(|| (x as f64 * 1000.0 / n as f64).round() / 10.0);
    Ok(Json(json!({
        "from": from, "to": now, "bucket_secs": bucket,
        "summary": {
            "samples": n,
            "amt_online_pct": pct(amt_ok),
            "power_on_pct": pct(on),
            "avg_latency_ms": lat.map(|l| l.round()),
        },
        "buckets": rows.into_iter().map(|(t, n, a, o, l)| json!({
            "t": t, "samples": n,
            "amt_online": a as f64 / n as f64,
            "power_on": o as f64 / n as f64,
            "latency_ms": l.map(|l| l.round()),
        })).collect::<Vec<_>>(),
        "changes": changes.into_iter().map(|(at, a, p)| json!({"at": at, "amt_state": a, "power_state": p})).collect::<Vec<_>>(),
    })))
}
