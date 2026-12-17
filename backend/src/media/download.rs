//! Server-side ISO/IMG download from a URL, so big images never pass through the browser or a
//! size-capped tunnel. Runs in the background; progress is polled from the media page.

use std::net::{IpAddr, SocketAddr};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use axum::Json;
use axum::extract::{Path, State};
use axum::http::StatusCode;
use futures::StreamExt;
use serde::Deserialize;
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use tokio::io::AsyncWriteExt;
use tokio_util::sync::CancellationToken;

use super::{add_to_library, check_budget, check_size, valid_filename};
use crate::app::AppState;
use crate::audit;
use crate::auth::AuthUser;
use crate::db::now;
use crate::error::{ApiError, ApiResult};

const MAX_REDIRECTS: usize = 5;

pub struct Download {
    id: String,
    filename: String,
    /// scheme://host/path only: no credentials or query (signed URLs carry tokens).
    source: String,
    username: String,
    started_at: String,
    total: AtomicU64,
    received: AtomicU64,
    /// running | done | error | cancelled, plus an error message.
    state: Mutex<(String, Option<String>)>,
    cancel: CancellationToken,
}

impl Download {
    fn json(&self) -> Value {
        let (state, error) = self.state.lock().unwrap().clone();
        let total = self.total.load(Ordering::Relaxed);
        json!({
            "id": self.id, "filename": self.filename, "source": self.source,
            "started_at": self.started_at, "state": state, "error": error,
            "received": self.received.load(Ordering::Relaxed),
            "total": (total > 0).then_some(total),
        })
    }
    fn set(&self, state: &str, err: Option<String>) {
        *self.state.lock().unwrap() = (state.into(), err);
    }
}

/// Server-side request forgery guard: never fetch from this host itself or link-local
/// (cloud metadata) addresses. LAN addresses stay allowed: ISOs often live on a NAS.
fn ip_allowed(ip: IpAddr) -> bool {
    let ip = match ip {
        IpAddr::V6(v6) => v6
            .to_ipv4_mapped()
            .map(IpAddr::V4)
            .unwrap_or(IpAddr::V6(v6)),
        v4 => v4,
    };
    match ip {
        IpAddr::V4(v4) => {
            !(v4.is_loopback()
                || v4.is_link_local()
                || v4.is_unspecified()
                || v4.is_multicast()
                || v4.is_broadcast())
        }
        IpAddr::V6(v6) => {
            !(v6.is_loopback()
                || v6.is_unspecified()
                || v6.is_multicast()
                || (v6.segments()[0] & 0xffc0) == 0xfe80)
        }
    }
}

fn public_source(u: &reqwest::Url) -> String {
    let port = u.port().map(|p| format!(":{p}")).unwrap_or_default();
    format!(
        "{}://{}{port}{}",
        u.scheme(),
        u.host_str().unwrap_or(""),
        u.path()
    )
}

/// Resolve and vet the host, then connect only to the vetted address (no DNS rebinding).
async fn pinned_get(url: &reqwest::Url) -> ApiResult<reqwest::Response> {
    if !matches!(url.scheme(), "http" | "https") {
        return Err(ApiError::bad_request("solo se admiten URL http o https"));
    }
    let host = url
        .host_str()
        .ok_or_else(|| ApiError::bad_request("URL sin host"))?;
    let port = url.port_or_known_default().unwrap_or(80);
    let addrs: Vec<SocketAddr> = tokio::net::lookup_host((host.trim_matches(['[', ']']), port))
        .await
        .map_err(|_| ApiError::bad_request(format!("no se pudo resolver {host}")))?
        .collect();
    let addr = addrs
        .iter()
        .find(|a| ip_allowed(a.ip()))
        .copied()
        .ok_or_else(|| ApiError::forbidden("destino no permitido (local o link-local)"))?;
    if addrs.iter().any(|a| !ip_allowed(a.ip())) {
        return Err(ApiError::forbidden(
            "destino no permitido (local o link-local)",
        ));
    }
    let client = reqwest::Client::builder()
        .redirect(reqwest::redirect::Policy::none())
        .connect_timeout(Duration::from_secs(15))
        .read_timeout(Duration::from_secs(60))
        .resolve(host, addr)
        .user_agent("amt-control")
        .build()
        .map_err(ApiError::internal)?;
    client.get(url.clone()).send().await.map_err(|e| {
        ApiError::new(
            StatusCode::BAD_GATEWAY,
            "download_failed",
            format!("no se pudo conectar: {}", e.without_url()),
        )
    })
}

/// Follows redirects by hand so every hop goes through the address check.
async fn open(url: reqwest::Url) -> ApiResult<(reqwest::Url, reqwest::Response)> {
    let mut url = url;
    for _ in 0..=MAX_REDIRECTS {
        let r = pinned_get(&url).await?;
        if r.status().is_redirection() {
            let loc = r
                .headers()
                .get(reqwest::header::LOCATION)
                .and_then(|v| v.to_str().ok())
                .ok_or_else(|| {
                    ApiError::new(
                        StatusCode::BAD_GATEWAY,
                        "download_failed",
                        "redirección sin destino",
                    )
                })?;
            url = url.join(loc).map_err(|_| {
                ApiError::new(
                    StatusCode::BAD_GATEWAY,
                    "download_failed",
                    "redirección inválida",
                )
            })?;
            continue;
        }
        if !r.status().is_success() {
            return Err(ApiError::new(
                StatusCode::BAD_GATEWAY,
                "download_failed",
                format!("el servidor respondió {}", r.status()),
            ));
        }
        return Ok((url, r));
    }
    Err(ApiError::new(
        StatusCode::BAD_GATEWAY,
        "download_failed",
        "demasiadas redirecciones",
    ))
}

#[derive(Deserialize)]
pub struct StartDownload {
    url: String,
    filename: Option<String>,
    sha256: Option<String>,
}

/// POST /images/downloads — start fetching an image from a URL on the server.
pub async fn start_download(
    State(st): State<AppState>,
    u: AuthUser,
    Json(b): Json<StartDownload>,
) -> ApiResult<(StatusCode, Json<Value>)> {
    let url =
        reqwest::Url::parse(b.url.trim()).map_err(|_| ApiError::bad_request("URL inválida"))?;
    let filename = b
        .filename
        .filter(|f| !f.trim().is_empty())
        .or_else(|| url.path_segments()?.next_back().map(|s| s.to_string()))
        .unwrap_or_default();
    let ext = valid_filename(&filename).ok_or_else(|| {
        ApiError::bad_request(
            "nombre inválido: indica un nombre con extensión .iso o .img (letras, números, ._-+())",
        )
    })?;
    let expected = match b
        .sha256
        .map(|s| s.trim().to_ascii_lowercase())
        .filter(|s| !s.is_empty())
    {
        Some(s) if s.len() == 64 && s.chars().all(|c| c.is_ascii_hexdigit()) => Some(s),
        Some(_) => return Err(ApiError::bad_request("sha256 inválido")),
        None => None,
    };
    // Connect now so URL/DNS/HTTP errors come back to the user immediately.
    let (final_url, resp) = open(url).await?;
    let total = resp.content_length().unwrap_or(0);
    if total > 0 {
        check_size(ext, total)?;
        check_budget(&st, total).await?;
    }
    let id = uuid::Uuid::new_v4().to_string();
    let dl = Arc::new(Download {
        id: id.clone(),
        filename: filename.clone(),
        source: public_source(&final_url),
        username: u.username.clone(),
        started_at: now(),
        total: AtomicU64::new(total),
        received: AtomicU64::new(0),
        state: Mutex::new(("running".into(), None)),
        cancel: CancellationToken::new(),
    });
    st.media
        .downloads
        .lock()
        .unwrap()
        .insert(id.clone(), dl.clone());
    let st2 = st.clone();
    tokio::spawn(async move {
        let res = tokio::select! {
            r = fetch(&st2, &dl, ext, resp, expected) => r,
            _ = dl.cancel.cancelled() => Err(ApiError::new(StatusCode::OK, "cancelled", "cancelada")),
        };
        let _ =
            tokio::fs::remove_file(st2.cfg.media_path.join(format!(".download-{}", dl.id))).await;
        let outcome = match &res {
            Ok(()) => "success",
            Err(e) if e.code == "cancelled" => "cancelled",
            Err(_) => "failure",
        };
        match res {
            Ok(()) => dl.set("done", None),
            Err(e) if e.code == "cancelled" => dl.set("cancelled", None),
            Err(e) => dl.set("error", Some(e.message)),
        }
        audit::record(
            &st2.db,
            Some(&dl.username),
            None,
            "media.download",
            outcome,
            None,
            &uuid::Uuid::new_v4().to_string(),
            Some(json!({"filename": dl.filename, "source": dl.source, "size": dl.received.load(Ordering::Relaxed)})),
        )
        .await;
    });
    Ok((
        StatusCode::ACCEPTED,
        Json(st.media.downloads.lock().unwrap()[&id].json()),
    ))
}

async fn fetch(
    st: &AppState,
    dl: &Download,
    ext: &str,
    resp: reqwest::Response,
    expected: Option<String>,
) -> ApiResult<()> {
    tokio::fs::create_dir_all(&st.cfg.media_path)
        .await
        .map_err(ApiError::internal)?;
    let tmp = st.cfg.media_path.join(format!(".download-{}", dl.id));
    let mut f = tokio::fs::File::create_new(&tmp)
        .await
        .map_err(ApiError::internal)?;
    let budget = st
        .live
        .get()
        .media_max_bytes
        .saturating_sub(super::used_bytes(st).await? as u64);
    let mut hasher = Sha256::new();
    let mut size = 0u64;
    let mut body = resp.bytes_stream();
    while let Some(chunk) = body.next().await {
        let chunk = chunk.map_err(|e| {
            ApiError::bad_request(format!("descarga interrumpida: {}", e.without_url()))
        })?;
        size += chunk.len() as u64;
        if size > budget {
            return Err(ApiError::bad_request("se supera MEDIA_MAX_STORAGE_GB"));
        }
        hasher.update(&chunk);
        f.write_all(&chunk).await.map_err(ApiError::internal)?;
        dl.received.store(size, Ordering::Relaxed);
    }
    f.flush().await.map_err(ApiError::internal)?;
    drop(f);
    let total = dl.total.load(Ordering::Relaxed);
    if total > 0 && size != total {
        return Err(ApiError::bad_request(format!(
            "descarga incompleta: {size} de {total} bytes"
        )));
    }
    check_size(ext, size)?;
    let sha = hex::encode(hasher.finalize());
    if expected.is_some_and(|e| e != sha) {
        return Err(ApiError::bad_request(
            "el SHA-256 no coincide con el indicado",
        ));
    }
    let stored = format!("{}.{ext}", dl.id);
    tokio::fs::rename(&tmp, st.cfg.media_path.join(&stored))
        .await
        .map_err(ApiError::internal)?;
    add_to_library(st, &dl.id, &dl.filename, &stored, size, &sha).await
}

/// GET /images/downloads — downloads of this process (running and finished).
pub async fn list_downloads(State(st): State<AppState>, _u: AuthUser) -> Json<Value> {
    let mut v: Vec<Value> = st
        .media
        .downloads
        .lock()
        .unwrap()
        .values()
        .map(|d| d.json())
        .collect();
    v.sort_by(|a, b| b["started_at"].as_str().cmp(&a["started_at"].as_str()));
    Json(json!({ "downloads": v }))
}

/// DELETE /images/downloads/{id} — cancel a running download or dismiss a finished one.
pub async fn cancel_download(
    State(st): State<AppState>,
    _u: AuthUser,
    Path(id): Path<String>,
) -> ApiResult<StatusCode> {
    let mut map = st.media.downloads.lock().unwrap();
    let d = map
        .get(&id)
        .ok_or_else(|| ApiError::not_found("descarga no encontrada"))?;
    if d.state.lock().unwrap().0 == "running" {
        d.cancel.cancel();
    } else {
        map.remove(&id);
    }
    Ok(StatusCode::NO_CONTENT)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn blocks_local_and_link_local_targets() {
        for bad in [
            "127.0.0.1",
            "169.254.169.254",
            "0.0.0.0",
            "::1",
            "fe80::1",
            "::ffff:127.0.0.1",
        ] {
            assert!(!ip_allowed(bad.parse().unwrap()), "{bad}");
        }
        for ok in ["192.168.1.10", "10.0.0.5", "151.101.1.1", "fd00::1"] {
            assert!(ip_allowed(ok.parse().unwrap()), "{ok}");
        }
    }

    #[test]
    fn source_hides_credentials_and_query() {
        let u = reqwest::Url::parse("https://user:pw@example.com/a/b.iso?token=x").unwrap();
        assert_eq!(public_source(&u), "https://example.com/a/b.iso");
        let u = reqwest::Url::parse("http://nas:8080/x.iso").unwrap();
        assert_eq!(public_source(&u), "http://nas:8080/x.iso");
    }
}
