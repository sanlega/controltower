//! PXE HTTP listener (own port, LAN only). PXE clients cannot sign in, so this is a deliberate
//! unauthenticated exception: GET only, source IP must be in AMT_ALLOWED_CIDRS, PXE enabled,
//! and image URLs carry an unguessable per-image key. Nothing here can change state except
//! consuming a one-time assignment.

use std::net::SocketAddr;

use axum::Router;
use axum::body::Body;
use axum::extract::{ConnectInfo, Path, Query, Request, State};
use axum::http::{HeaderMap, StatusCode, header};
use axum::response::{IntoResponse, Response};
use axum::routing::get;
use serde::Deserialize;
use tokio::io::{AsyncReadExt, AsyncSeekExt};
use tower::ServiceExt;

use super::{assignment_for, http_url, in_allowed, log, profiles};
use crate::app::AppState;
use crate::db::now;
use crate::devices::wol::{format_mac, parse_mac};

pub fn router(st: AppState) -> Router {
    Router::new()
        .route("/pxe/boot.ipxe", get(boot_script))
        .route("/pxe/wimboot", get(wimboot))
        .route("/pxe/i/{img}/{key}/boot.ipxe", get(image_script))
        .route("/pxe/i/{img}/{key}/image.iso", get(whole_iso))
        .route("/pxe/i/{img}/{key}/iso/{*path}", get(iso_file))
        .with_state(st)
}

fn ipxe(body: String) -> Response {
    ([(header::CONTENT_TYPE, "text/plain; charset=utf-8")], body).into_response()
}

fn gate(st: &AppState, from: SocketAddr) -> Result<(), Response> {
    if st.pxe.settings().enabled && in_allowed(st, from.ip()) {
        Ok(())
    } else {
        Err(StatusCode::NOT_FOUND.into_response())
    }
}

/// Image row behind a keyed URL: (filename, stored_name).
async fn image(st: &AppState, img: &str, key: &str) -> Result<(String, String), Response> {
    let nf = || StatusCode::NOT_FOUND.into_response();
    if key != st.pxe.key(img) {
        return Err(nf());
    }
    sqlx::query_as("SELECT filename, stored_name FROM media_images WHERE id = ?")
        .bind(img)
        .fetch_optional(&st.db)
        .await
        .ok()
        .flatten()
        .ok_or_else(nf)
}

fn image_base(st: &AppState, img: &str) -> String {
    format!(
        "{}/pxe/i/{img}/{}",
        http_url(st).unwrap_or_default(),
        st.pxe.key(img)
    )
}

#[derive(Deserialize)]
struct MacQ {
    mac: Option<String>,
}

/// GET /pxe/boot.ipxe?mac= — first script iPXE loads: the assigned image, a menu, or exit.
async fn boot_script(
    State(st): State<AppState>,
    ConnectInfo(from): ConnectInfo<SocketAddr>,
    Query(q): Query<MacQ>,
) -> Response {
    if let Err(r) = gate(&st, from) {
        return r;
    }
    let mac = q.mac.as_deref().and_then(parse_mac).map(format_mac);
    if let Some(mac) = &mac
        && let Some((id, image_id, once)) = assignment_for(&st, mac).await
    {
        if once {
            let _ = sqlx::query("UPDATE pxe_assignments SET consumed_at = ? WHERE id = ?")
                .bind(now())
                .bind(&id)
                .execute(&st.db)
                .await;
        }
        log(
            &st,
            Some(mac),
            Some(from.ip()),
            "http",
            "script de arranque asignado",
        )
        .await;
        return ipxe(format!(
            "#!ipxe\nchain {}/boot.ipxe || exit 1\n",
            image_base(&st, &image_id)
        ));
    }
    let s = st.pxe.settings();
    if s.unknown_clients != "menu" {
        log(
            &st,
            mac.as_deref(),
            Some(from.ip()),
            "http",
            "sin asignación: arranca desde disco",
        )
        .await;
        return ipxe("#!ipxe\necho AMT Control: sin imagen asignada\nexit 1\n".into());
    }
    let rows: Vec<(String, String)> =
        sqlx::query_as("SELECT id, filename FROM media_images ORDER BY filename COLLATE NOCASE")
            .fetch_all(&st.db)
            .await
            .unwrap_or_default();
    log(
        &st,
        mac.as_deref(),
        Some(from.ip()),
        "http",
        "menú de imágenes",
    )
    .await;
    let mut m = String::from("#!ipxe\nmenu AMT Control: elige una imagen\n");
    for (i, (_, name)) in rows.iter().enumerate() {
        m += &format!("item img{i} {}\n", name.replace(['\r', '\n'], " "));
    }
    m += &format!(
        "item --gap\nitem disk Arrancar desde el disco\nchoose --timeout {} --default disk sel || goto disk\ngoto ${{sel}}\n",
        s.menu_timeout_seconds * 1000
    );
    for (i, (id, _)) in rows.iter().enumerate() {
        m += &format!(
            ":img{i}\nchain {}/boot.ipxe || goto disk\n",
            image_base(&st, id)
        );
    }
    m += ":disk\nexit 1\n";
    ipxe(m)
}

/// GET /pxe/i/{img}/{key}/boot.ipxe — how to boot this image (detected profile or override).
async fn image_script(
    State(st): State<AppState>,
    ConnectInfo(from): ConnectInfo<SocketAddr>,
    Path((img, key)): Path<(String, String)>,
) -> Response {
    if let Err(r) = gate(&st, from) {
        return r;
    }
    let (name, stored) = match image(&st, &img, &key).await {
        Ok(v) => v,
        Err(r) => return r,
    };
    let boot = match super::boot_for(&st, &img, &stored).await {
        Ok((_, b)) => b,
        Err(_) => return StatusCode::INTERNAL_SERVER_ERROR.into_response(),
    };
    let base = image_base(&st, &img);
    log(
        &st,
        None,
        Some(from.ip()),
        "http",
        &format!("{name}: perfil {}", boot.kind),
    )
    .await;
    ipxe(profiles::script(
        &boot,
        &name,
        &format!("{base}/iso"),
        &format!("{base}/image.iso"),
        &format!("{}/pxe/wimboot", http_url(&st).unwrap_or_default()),
        (
            &super::server_ip(&st)
                .map(|i| i.to_string())
                .unwrap_or_default(),
            &format!("{img}/{}", st.pxe.key(&img)),
        ),
    ))
}

async fn wimboot(
    State(st): State<AppState>,
    ConnectInfo(from): ConnectInfo<SocketAddr>,
    req: Request,
) -> Response {
    if let Err(r) = gate(&st, from) {
        return r;
    }
    let f = tower_http::services::ServeFile::new(st.cfg.pxe_ipxe_dir.join("wimboot"));
    f.oneshot(req).await.into_response()
}

/// GET …/image.iso — the whole ISO (Range-capable, for sanboot and casper `url=`).
async fn whole_iso(
    State(st): State<AppState>,
    ConnectInfo(from): ConnectInfo<SocketAddr>,
    Path((img, key)): Path<(String, String)>,
    req: Request,
) -> Response {
    if let Err(r) = gate(&st, from) {
        return r;
    }
    let (name, stored) = match image(&st, &img, &key).await {
        Ok(v) => v,
        Err(r) => return r,
    };
    if !req.headers().contains_key(header::RANGE) {
        log(
            &st,
            None,
            Some(from.ip()),
            "http",
            &format!("{name}: descarga del ISO completo"),
        )
        .await;
    }
    let f = tower_http::services::ServeFile::new(st.cfg.media_path.join(stored));
    f.oneshot(req).await.into_response()
}

/// Parse a single `bytes=a-b` range against `len`; None = serve the whole file.
fn range(h: &HeaderMap, len: u64) -> Option<Result<(u64, u64), ()>> {
    let v = h
        .get(header::RANGE)?
        .to_str()
        .ok()?
        .strip_prefix("bytes=")?;
    if v.contains(',') {
        return None;
    }
    let (a, b) = v.split_once('-')?;
    let r = match (a.trim(), b.trim()) {
        ("", n) => n
            .parse::<u64>()
            .ok()
            .map(|n| (len.saturating_sub(n), len.saturating_sub(1))),
        (a, "") => a.parse().ok().map(|a| (a, len.saturating_sub(1))),
        (a, b) => a
            .parse()
            .ok()
            .zip(b.parse::<u64>().ok())
            .map(|(a, b)| (a, b.min(len.saturating_sub(1)))),
    }?;
    Some(if r.0 <= r.1 && r.0 < len {
        Ok(r)
    } else {
        Err(())
    })
}

/// GET …/iso/{path} — one file inside the ISO, case-insensitive, Range-capable.
async fn iso_file(
    State(st): State<AppState>,
    ConnectInfo(from): ConnectInfo<SocketAddr>,
    Path((img, key, path)): Path<(String, String, String)>,
    headers: HeaderMap,
) -> Response {
    if let Err(r) = gate(&st, from) {
        return r;
    }
    let (name, stored) = match image(&st, &img, &key).await {
        Ok(v) => v,
        Err(r) => return r,
    };
    let iso_path = st.cfg.media_path.join(stored);
    let p2 = path.clone();
    let entry = tokio::task::spawn_blocking(move || {
        super::iso::Iso::open(&iso_path)
            .and_then(|i| i.find(&p2).map(|e| (i.path().to_path_buf(), e)))
    })
    .await;
    let (file, e) = match entry {
        Ok(Ok((f, Some(e)))) if !e.dir => (f, e),
        _ => {
            log(
                &st,
                None,
                Some(from.ip()),
                "http",
                &format!("{name}: no existe /{path}"),
            )
            .await;
            return StatusCode::NOT_FOUND.into_response();
        }
    };
    // shortcut: files over 4 GiB (several extents) are not served; none of the netboot files are.
    if e.extents.len() != 1 {
        return StatusCode::NOT_IMPLEMENTED.into_response();
    }
    let (off, len) = e.extents[0];
    let (start, end, status) = match range(&headers, len) {
        None => {
            log(
                &st,
                None,
                Some(from.ip()),
                "http",
                &format!("{name}: /{path}"),
            )
            .await;
            (0, len.saturating_sub(1), StatusCode::OK)
        }
        Some(Ok((a, b))) => (a, b, StatusCode::PARTIAL_CONTENT),
        Some(Err(())) => {
            return (
                StatusCode::RANGE_NOT_SATISFIABLE,
                [(header::CONTENT_RANGE, format!("bytes */{len}"))],
            )
                .into_response();
        }
    };
    let mut f = match tokio::fs::File::open(&file).await {
        Ok(f) => f,
        Err(_) => return StatusCode::NOT_FOUND.into_response(),
    };
    if f.seek(std::io::SeekFrom::Start(off + start)).await.is_err() {
        return StatusCode::INTERNAL_SERVER_ERROR.into_response();
    }
    let count = if len == 0 { 0 } else { end - start + 1 };
    let body = Body::from_stream(tokio_util::io::ReaderStream::with_capacity(
        f.take(count),
        256 * 1024,
    ));
    let mut r = Response::builder()
        .status(status)
        .header(header::CONTENT_TYPE, "application/octet-stream")
        .header(header::CONTENT_LENGTH, count)
        .header(header::ACCEPT_RANGES, "bytes");
    if status == StatusCode::PARTIAL_CONTENT {
        r = r.header(header::CONTENT_RANGE, format!("bytes {start}-{end}/{len}"));
    }
    r.body(body)
        .unwrap_or_else(|_| StatusCode::INTERNAL_SERVER_ERROR.into_response())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn h(v: &str) -> HeaderMap {
        let mut m = HeaderMap::new();
        m.insert(header::RANGE, v.parse().unwrap());
        m
    }

    #[test]
    fn parses_ranges() {
        assert_eq!(range(&HeaderMap::new(), 100), None);
        assert_eq!(range(&h("bytes=0-9"), 100), Some(Ok((0, 9))));
        assert_eq!(range(&h("bytes=90-"), 100), Some(Ok((90, 99))));
        assert_eq!(range(&h("bytes=-10"), 100), Some(Ok((90, 99))));
        assert_eq!(range(&h("bytes=50-500"), 100), Some(Ok((50, 99))));
        assert_eq!(range(&h("bytes=100-"), 100), Some(Err(())));
        assert_eq!(range(&h("bytes=0-1,5-6"), 100), None);
    }
}
