//! Virtual media: ISO/IMG library under MEDIA_STORAGE_PATH and backend-held USB-R mounts
//! (they keep running when the browser closes).

pub mod download;

use std::collections::HashMap;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use axum::Json;
use axum::body::Body;
use axum::extract::{Path, Query, State};
use axum::http::StatusCode;
use futures::StreamExt;
use serde::Deserialize;
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use tokio::io::AsyncWriteExt;
use tokio_util::sync::CancellationToken;

use crate::amt::boot::BootTarget;
use crate::app::{AppState, Event};
use crate::audit;
use crate::auth::AuthUser;
use crate::db::now;
use crate::error::{ApiError, ApiResult};
use crate::redirection::ider::{self, IderStats, MediaSpec, StartMode};

pub struct Mount {
    pub id: String,
    pub image_id: String,
    pub image_name: String,
    pub cdrom: bool,
    pub cancel: CancellationToken,
    pub stats: Arc<IderStats>,
    pub state: Mutex<(String, Option<String>)>,
    pub started_at: String,
}

pub struct MediaManager {
    mounts: Mutex<HashMap<String, Arc<Mount>>>,
    uploads_busy: Arc<Mutex<std::collections::HashSet<String>>>,
    pub downloads: Mutex<HashMap<String, Arc<download::Download>>>,
}

/// Held while a request writes to an upload; released on drop.
pub struct UploadGuard(Arc<Mutex<std::collections::HashSet<String>>>, String);

impl Drop for UploadGuard {
    fn drop(&mut self) {
        self.0.lock().unwrap().remove(&self.1);
    }
}

impl MediaManager {
    pub fn new() -> Self {
        MediaManager {
            mounts: Mutex::new(HashMap::new()),
            uploads_busy: Arc::default(),
            downloads: Mutex::new(HashMap::new()),
        }
    }

    /// One request at a time per upload, so two chunks never interleave.
    pub fn lock_upload(&self, id: &str) -> ApiResult<UploadGuard> {
        if !self.uploads_busy.lock().unwrap().insert(id.to_string()) {
            return Err(ApiError::conflict(
                "upload_busy",
                "ya hay una petición en curso para esta subida",
            ));
        }
        Ok(UploadGuard(self.uploads_busy.clone(), id.to_string()))
    }

    pub fn mount_status(&self, device_id: &str) -> Value {
        match self.mounts.lock().unwrap().get(device_id) {
            None => Value::Null,
            Some(m) => {
                let (state, err) = m.state.lock().unwrap().clone();
                let st = m.stats.status.lock().unwrap().clone();
                json!({
                    "mount_id": m.id, "image_id": m.image_id, "image_name": m.image_name,
                    "device": if m.cdrom { "cdrom" } else { "removable_disk" },
                    "state": state, "error": err, "started_at": m.started_at,
                    "bytes_sent": m.stats.bytes_sent.load(std::sync::atomic::Ordering::Relaxed),
                    "reads": m.stats.reads.load(std::sync::atomic::Ordering::Relaxed),
                    // The four levels the spec distinguishes; "image boots" is only verifiable in the console.
                    "levels": {
                        "redirection_established": st.established,
                        "firmware_device_enabled": st.device_enabled,
                        "host_accessing_device": st.host_accessing,
                    },
                    "firmware": st.firmware, "last_firmware_error": st.last_error,
                })
            }
        }
    }

    pub fn mounted_image_ids(&self) -> HashMap<String, String> {
        self.mounts
            .lock()
            .unwrap()
            .iter()
            .map(|(dev, m)| (m.image_id.clone(), dev.clone()))
            .collect()
    }

    pub async fn unmount(&self, device_id: &str) -> bool {
        let m = self.mounts.lock().unwrap().remove(device_id);
        match m {
            Some(m) => {
                m.cancel.cancel();
                true
            }
            None => false,
        }
    }
}

impl Default for MediaManager {
    fn default() -> Self {
        Self::new()
    }
}

fn valid_filename(name: &str) -> Option<&'static str> {
    if name.is_empty()
        || name.len() > 200
        || name.starts_with('.')
        || !name
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || "._-+ ()".contains(c))
    {
        return None;
    }
    let lower = name.to_ascii_lowercase();
    if lower.ends_with(".iso") {
        Some("iso")
    } else if lower.ends_with(".img") {
        Some("img")
    } else {
        None
    }
}

async fn used_bytes(st: &AppState) -> Result<i64, sqlx::Error> {
    sqlx::query_scalar("SELECT COALESCE(SUM(size), 0) FROM media_images")
        .fetch_one(&st.db)
        .await
}

pub async fn list_images(State(st): State<AppState>, _u: AuthUser) -> ApiResult<Json<Value>> {
    let rows: Vec<(String, String, i64, String, String)> = sqlx::query_as(
        "SELECT id, filename, size, sha256, created_at FROM media_images ORDER BY created_at DESC",
    )
    .fetch_all(&st.db)
    .await?;
    let mounted = st.media.mounted_image_ids();
    let used = used_bytes(&st).await?;
    Ok(Json(json!({
        "images": rows.into_iter().map(|(id, f, size, sha, ts)| json!({
            "id": id, "filename": f, "size": size, "sha256": sha, "created_at": ts,
            "mounted_on": mounted.get(&id),
        })).collect::<Vec<_>>(),
        "used_bytes": used,
        "max_bytes": st.live.get().media_max_bytes,
    })))
}

/// Chunk size the client should use: well under Cloudflare's 100 MB request-body cap.
pub const CHUNK_SIZE: u64 = 50 * 1024 * 1024;
/// Route body limit for one chunk (some slack over CHUNK_SIZE).
pub const CHUNK_BODY_LIMIT: usize = 64 * 1024 * 1024;
/// Unfinished uploads older than this are deleted when a new one starts.
const STALE_UPLOAD: Duration = Duration::from_secs(48 * 3600);

/// Upload session persisted next to its partial file, so uploads resume across restarts.
#[derive(serde::Serialize, Deserialize)]
struct UploadMeta {
    filename: String,
    size: u64,
    sha256: String,
    username: String,
}

fn upload_paths(st: &AppState, id: &str) -> ApiResult<(std::path::PathBuf, std::path::PathBuf)> {
    // The id becomes part of a path: only accept canonical UUIDs.
    let id = uuid::Uuid::parse_str(id)
        .map_err(|_| ApiError::not_found("subida no encontrada"))?
        .to_string();
    Ok((
        st.cfg.media_path.join(format!(".upload-{id}")),
        st.cfg.media_path.join(format!(".upload-{id}.json")),
    ))
}

async fn load_upload(
    st: &AppState,
    id: &str,
    u: &AuthUser,
) -> ApiResult<(UploadMeta, u64, std::path::PathBuf, std::path::PathBuf)> {
    let (data, meta_path) = upload_paths(st, id)?;
    let raw = tokio::fs::read(&meta_path)
        .await
        .map_err(|_| ApiError::not_found("subida no encontrada o caducada"))?;
    let meta: UploadMeta = serde_json::from_slice(&raw).map_err(ApiError::internal)?;
    if meta.username != u.username {
        return Err(ApiError::not_found("subida no encontrada o caducada"));
    }
    let offset = tokio::fs::metadata(&data)
        .await
        .map_err(|_| ApiError::not_found("subida no encontrada o caducada"))?
        .len();
    Ok((meta, offset, data, meta_path))
}

async fn remove_stale_uploads(dir: &std::path::Path) {
    let Ok(mut rd) = tokio::fs::read_dir(dir).await else {
        return;
    };
    while let Ok(Some(e)) = rd.next_entry().await {
        let name = e.file_name().to_string_lossy().to_string();
        let old = e
            .metadata()
            .await
            .ok()
            .and_then(|m| m.modified().ok())
            .and_then(|t| t.elapsed().ok())
            .is_some_and(|age| age > STALE_UPLOAD);
        if name.starts_with(".upload-") && old {
            let _ = tokio::fs::remove_file(e.path()).await;
        }
    }
}

#[derive(Deserialize)]
pub struct StartUpload {
    filename: String,
    size: u64,
    sha256: String,
}

fn check_size(ext: &str, size: u64) -> ApiResult<()> {
    if size == 0 {
        return Err(ApiError::bad_request("archivo vacío"));
    }
    if ext == "iso" && !size.is_multiple_of(2048) {
        return Err(ApiError::bad_request(
            "una ISO debe tener un tamaño múltiplo de 2048 bytes",
        ));
    }
    if ext == "img" && !size.is_multiple_of(512) {
        return Err(ApiError::bad_request(
            "una IMG debe tener un tamaño múltiplo de 512 bytes",
        ));
    }
    Ok(())
}

async fn check_budget(st: &AppState, size: u64) -> ApiResult<()> {
    let used = used_bytes(st).await? as u64;
    if size > st.live.get().media_max_bytes.saturating_sub(used) {
        return Err(ApiError::new(
            StatusCode::PAYLOAD_TOO_LARGE,
            "storage_full",
            "se supera MEDIA_MAX_STORAGE_GB",
        ));
    }
    Ok(())
}

/// Register a finished file (already renamed to `stored`) in the image library.
async fn add_to_library(
    st: &AppState,
    id: &str,
    filename: &str,
    stored: &str,
    size: u64,
    sha: &str,
) -> ApiResult<()> {
    sqlx::query("INSERT INTO media_images (id, filename, stored_name, size, sha256, created_at) VALUES (?, ?, ?, ?, ?, ?)")
        .bind(id)
        .bind(filename)
        .bind(stored)
        .bind(size as i64)
        .bind(sha)
        .bind(now())
        .execute(&st.db)
        .await?;
    Ok(())
}

/// POST /images/uploads — declare a file (name, size, SHA-256) and get an upload id.
pub async fn start_upload(
    State(st): State<AppState>,
    u: AuthUser,
    Json(b): Json<StartUpload>,
) -> ApiResult<(StatusCode, Json<Value>)> {
    let ext = valid_filename(&b.filename).ok_or_else(|| {
        ApiError::bad_request(
            "nombre inválido: solo letras, números, ._-+() y extensión .iso o .img",
        )
    })?;
    let sha = b.sha256.to_ascii_lowercase();
    if sha.len() != 64 || !sha.chars().all(|c| c.is_ascii_hexdigit()) {
        return Err(ApiError::bad_request("sha256 inválido"));
    }
    check_size(ext, b.size)?;
    check_budget(&st, b.size).await?;
    tokio::fs::create_dir_all(&st.cfg.media_path)
        .await
        .map_err(ApiError::internal)?;
    remove_stale_uploads(&st.cfg.media_path).await;
    let id = uuid::Uuid::new_v4().to_string();
    let (data, meta_path) = upload_paths(&st, &id)?;
    tokio::fs::File::create_new(&data)
        .await
        .map_err(ApiError::internal)?;
    let meta = UploadMeta {
        filename: b.filename,
        size: b.size,
        sha256: sha,
        username: u.username.clone(),
    };
    tokio::fs::write(
        &meta_path,
        serde_json::to_vec(&meta).map_err(ApiError::internal)?,
    )
    .await
    .map_err(ApiError::internal)?;
    Ok((
        StatusCode::CREATED,
        Json(json!({ "upload_id": id, "offset": 0, "size": meta.size, "chunk_size": CHUNK_SIZE })),
    ))
}

/// GET /images/uploads/{id} — where to resume.
pub async fn upload_status(
    State(st): State<AppState>,
    u: AuthUser,
    Path(id): Path<String>,
) -> ApiResult<Json<Value>> {
    let (meta, offset, _, _) = load_upload(&st, &id, &u).await?;
    Ok(Json(json!({
        "upload_id": id, "filename": meta.filename, "size": meta.size,
        "offset": offset, "chunk_size": CHUNK_SIZE,
    })))
}

#[derive(Deserialize)]
pub struct ChunkQ {
    offset: u64,
}

/// PUT /images/uploads/{id}?offset=N — append one chunk. The offset must equal the bytes
/// already stored; on mismatch, 409 returns the real offset so the client can resume there.
pub async fn put_chunk(
    State(st): State<AppState>,
    u: AuthUser,
    Path(id): Path<String>,
    Query(q): Query<ChunkQ>,
    body: Body,
) -> ApiResult<Json<Value>> {
    let _busy = st.media.lock_upload(&id)?;
    let (meta, offset, data, _) = load_upload(&st, &id, &u).await?;
    if q.offset != offset {
        return Err(ApiError::new(
            StatusCode::CONFLICT,
            "offset_mismatch",
            format!("el servidor tiene {offset} bytes; reanuda desde ahí"),
        ));
    }
    let mut f = tokio::fs::OpenOptions::new()
        .append(true)
        .open(&data)
        .await
        .map_err(ApiError::internal)?;
    let mut written = offset;
    let mut stream = body.into_data_stream();
    let res: ApiResult<()> = async {
        while let Some(chunk) = stream.next().await {
            let chunk = chunk.map_err(|_| ApiError::bad_request("trozo interrumpido"))?;
            written += chunk.len() as u64;
            if written > meta.size {
                return Err(ApiError::bad_request("el trozo supera el tamaño declarado"));
            }
            f.write_all(&chunk).await.map_err(ApiError::internal)?;
        }
        f.flush().await.map_err(ApiError::internal)
    }
    .await;
    drop(f);
    if let Err(e) = res {
        // Keep the chunk all-or-nothing so the stored offset is always a chunk boundary.
        if let Ok(f) = std::fs::OpenOptions::new().write(true).open(&data) {
            let _ = f.set_len(offset);
        }
        return Err(e);
    }
    Ok(Json(json!({ "offset": written, "size": meta.size })))
}

/// POST /images/uploads/{id}/complete — check size and SHA-256, then add to the library.
pub async fn complete_upload(
    State(st): State<AppState>,
    u: AuthUser,
    Path(id): Path<String>,
) -> ApiResult<(StatusCode, Json<Value>)> {
    let _busy = st.media.lock_upload(&id)?;
    let (meta, offset, data, meta_path) = load_upload(&st, &id, &u).await?;
    if offset != meta.size {
        return Err(ApiError::new(
            StatusCode::CONFLICT,
            "incomplete",
            format!("faltan datos: {offset} de {} bytes", meta.size),
        ));
    }
    let mut f = tokio::fs::File::open(&data)
        .await
        .map_err(ApiError::internal)?;
    let mut hasher = Sha256::new();
    let mut buf = vec![0u8; 1 << 20];
    loop {
        let n = tokio::io::AsyncReadExt::read(&mut f, &mut buf)
            .await
            .map_err(ApiError::internal)?;
        if n == 0 {
            break;
        }
        hasher.update(&buf[..n]);
    }
    drop(f);
    let sha = hex::encode(hasher.finalize());
    if sha != meta.sha256 {
        let _ = tokio::fs::remove_file(&data).await;
        let _ = tokio::fs::remove_file(&meta_path).await;
        return Err(ApiError::new(
            StatusCode::UNPROCESSABLE_ENTITY,
            "hash_mismatch",
            "el SHA-256 no coincide: el archivo llegó dañado; súbelo de nuevo",
        ));
    }
    check_budget(&st, meta.size).await?;
    let ext = valid_filename(&meta.filename).unwrap_or("iso");
    let stored = format!("{id}.{ext}");
    tokio::fs::rename(&data, st.cfg.media_path.join(&stored))
        .await
        .map_err(ApiError::internal)?;
    let _ = tokio::fs::remove_file(&meta_path).await;
    add_to_library(&st, &id, &meta.filename, &stored, meta.size, &sha).await?;
    audit::record(
        &st.db,
        Some(&u.username),
        None,
        "media.upload",
        "success",
        None,
        &uuid::Uuid::new_v4().to_string(),
        Some(json!({"filename": meta.filename, "size": meta.size})),
    )
    .await;
    Ok((
        StatusCode::CREATED,
        Json(json!({ "id": id, "filename": meta.filename, "size": meta.size, "sha256": sha })),
    ))
}

/// DELETE /images/uploads/{id} — abandon an upload.
pub async fn cancel_upload(
    State(st): State<AppState>,
    u: AuthUser,
    Path(id): Path<String>,
) -> ApiResult<StatusCode> {
    let _busy = st.media.lock_upload(&id)?;
    let (_, _, data, meta_path) = load_upload(&st, &id, &u).await?;
    let _ = tokio::fs::remove_file(&data).await;
    let _ = tokio::fs::remove_file(&meta_path).await;
    Ok(StatusCode::NO_CONTENT)
}

pub async fn delete_image(
    State(st): State<AppState>,
    u: AuthUser,
    Path(id): Path<String>,
) -> ApiResult<StatusCode> {
    if st.media.mounted_image_ids().contains_key(&id) {
        return Err(ApiError::conflict(
            "in_use",
            "la imagen está montada; desmóntala primero",
        ));
    }
    let (stored, name): (String, String) =
        sqlx::query_as("SELECT stored_name, filename FROM media_images WHERE id = ?")
            .bind(&id)
            .fetch_one(&st.db)
            .await?;
    // stored_name is generated by us (uuid.ext), never user input: no traversal possible.
    let _ = tokio::fs::remove_file(st.cfg.media_path.join(&stored)).await;
    sqlx::query("DELETE FROM media_mounts WHERE image_id = ?")
        .bind(&id)
        .execute(&st.db)
        .await?;
    sqlx::query("DELETE FROM media_images WHERE id = ?")
        .bind(&id)
        .execute(&st.db)
        .await?;
    audit::record(
        &st.db,
        Some(&u.username),
        None,
        "media.delete",
        "success",
        None,
        &uuid::Uuid::new_v4().to_string(),
        Some(json!({"filename": name})),
    )
    .await;
    Ok(StatusCode::NO_CONTENT)
}

#[derive(Deserialize)]
pub struct MountReq {
    image_id: String,
    #[serde(default = "default_start")]
    start: StartMode,
    /// Also configure the next boot from the virtual device and reset/power on.
    #[serde(default)]
    boot: bool,
    #[serde(default)]
    confirm: bool,
    /// UseSOL / ForcedProgressEvents for the virtual-media boot.
    #[serde(flatten)]
    boot_opts: crate::amt::boot::BootOptions,
}
fn default_start() -> StartMode {
    StartMode::Reboot
}

pub async fn mount(
    State(st): State<AppState>,
    u: AuthUser,
    Path(id): Path<String>,
    Json(r): Json<MountReq>,
) -> ApiResult<Json<Value>> {
    if r.boot && !r.confirm {
        return Err(ApiError::bad_request(
            "arrancar desde el medio reinicia el equipo: envía confirm=true",
        ));
    }
    let c = st.devices.conn(&id).await?;
    let (stored, filename, size): (String, String, i64) =
        sqlx::query_as("SELECT stored_name, filename, size FROM media_images WHERE id = ?")
            .bind(&r.image_id)
            .fetch_one(&st.db)
            .await?;
    let cdrom = stored.ends_with(".iso");
    let redir_addr = st
        .cfg
        .policy
        .resolve(&c.row.host, c.row.redirection_port as u16)
        .await
        .map_err(|e| ApiError::forbidden(format!("destino no permitido: {e}")))?;
    let mount_id = uuid::Uuid::new_v4().to_string();
    let m = Arc::new(Mount {
        id: mount_id.clone(),
        image_id: r.image_id.clone(),
        image_name: filename.clone(),
        cdrom,
        cancel: CancellationToken::new(),
        stats: Arc::new(IderStats::default()),
        state: Mutex::new(("starting".into(), None)),
        started_at: now(),
    });
    {
        let mut g = st.media.mounts.lock().unwrap();
        if g.contains_key(&id) {
            return Err(ApiError::conflict(
                "already_mounted",
                "ya hay un medio montado en este equipo",
            ));
        }
        g.insert(id.clone(), m.clone());
    }
    sqlx::query("INSERT INTO media_mounts (id, device_id, image_id, status, started_at) VALUES (?, ?, ?, 'starting', ?)")
        .bind(&mount_id)
        .bind(&id)
        .bind(&r.image_id)
        .bind(&m.started_at)
        .execute(&st.db)
        .await?;
    let corr = uuid::Uuid::new_v4().to_string();
    audit::record(
        &st.db,
        Some(&u.username),
        Some((&id, &c.row.name)),
        "media.mount",
        "accepted",
        None,
        &corr,
        Some(json!({"image": filename})),
    )
    .await;

    let spec = MediaSpec {
        path: st.cfg.media_path.join(&stored),
        size: size as u64,
        cdrom,
    };
    let tls = c.row.tls;
    let (st2, dev_id, user, pass, start) = (
        st.clone(),
        id.clone(),
        c.row.username.clone(),
        c.password.clone(),
        r.start,
    );
    tokio::spawn(async move {
        let mut attempts = 0;
        let result = loop {
            let r = ider::run(
                redir_addr,
                tls,
                &user,
                &pass,
                MediaSpec {
                    path: spec.path.clone(),
                    size: spec.size,
                    cdrom: spec.cdrom,
                },
                start,
                st2.cfg.kvm_connect_timeout,
                m.stats.clone(),
                m.cancel.clone(),
            );
            *m.state.lock().unwrap() = ("active".into(), None);
            st2.emit(Event::Media {
                device_id: dev_id.clone(),
                status: "active".into(),
            });
            sqlx::query("UPDATE media_mounts SET status = 'active' WHERE id = ?")
                .bind(&m.id)
                .execute(&st2.db)
                .await
                .ok();
            match r.await {
                Ok(reason) => break Ok(reason),
                Err(e) if m.cancel.is_cancelled() => break Ok(e.to_string()),
                Err(e) => {
                    attempts += 1;
                    let established = m.stats.status.lock().unwrap().established;
                    // Retry transient drops of an established session; fail fast on setup errors.
                    if !established || attempts > 3 {
                        break Err(e.to_string());
                    }
                    *m.state.lock().unwrap() = ("reconnecting".into(), Some(e.to_string()));
                    tokio::time::sleep(Duration::from_secs(5)).await;
                }
            }
        };
        let (state, err) = match &result {
            Ok(_) => ("stopped", None),
            Err(e) => ("failed", Some(e.clone())),
        };
        *m.state.lock().unwrap() = (state.into(), err.clone());
        sqlx::query("UPDATE media_mounts SET status = ?, ended_at = ?, error = ? WHERE id = ?")
            .bind(state)
            .bind(now())
            .bind(&err)
            .bind(&m.id)
            .execute(&st2.db)
            .await
            .ok();
        // Keep a failed mount visible until the user dismisses it; drop stopped ones.
        if state == "stopped" {
            let mut g = st2.media.mounts.lock().unwrap();
            if g.get(&dev_id).is_some_and(|x| x.id == m.id) {
                g.remove(&dev_id);
            }
        }
        st2.emit(Event::Media {
            device_id: dev_id,
            status: state.into(),
        });
    });

    let mut boot = Value::Null;
    if r.boot {
        // Give the firmware a moment to register the device before forcing the boot.
        tokio::time::sleep(Duration::from_secs(2)).await;
        let target = if cdrom {
            BootTarget::VirtualMedia
        } else {
            BootTarget::VirtualFloppy
        };
        boot = crate::devices::ops::boot_action(
            &st,
            &id,
            target,
            r.boot_opts,
            true,
            &u.username,
            &corr,
        )
        .await?;
    }
    Ok(Json(
        json!({ "mount_id": mount_id, "status": st.media.mount_status(&id), "boot": boot }),
    ))
}

pub async fn unmount(
    State(st): State<AppState>,
    u: AuthUser,
    Path(id): Path<String>,
) -> ApiResult<StatusCode> {
    let row = st.devices.row(&id).await?;
    if !st.media.unmount(&id).await {
        return Err(ApiError::not_found("no hay ningún medio montado"));
    }
    audit::record(
        &st.db,
        Some(&u.username),
        Some((&id, &row.name)),
        "media.unmount",
        "success",
        None,
        &uuid::Uuid::new_v4().to_string(),
        None,
    )
    .await;
    st.emit(Event::Media {
        device_id: id,
        status: "stopped".into(),
    });
    Ok(StatusCode::NO_CONTENT)
}

pub async fn status(
    State(st): State<AppState>,
    _u: AuthUser,
    Path(id): Path<String>,
) -> ApiResult<Json<Value>> {
    st.devices.row(&id).await?;
    Ok(Json(st.media.mount_status(&id)))
}

#[cfg(test)]
mod tests {
    #[test]
    fn filename_validation() {
        assert_eq!(super::valid_filename("ubuntu-24.04.iso"), Some("iso"));
        assert_eq!(super::valid_filename("disk.IMG"), Some("img"));
        assert_eq!(super::valid_filename("../etc/passwd.iso"), None);
        assert_eq!(super::valid_filename("a/b.iso"), None);
        assert_eq!(super::valid_filename(".hidden.iso"), None);
        assert_eq!(super::valid_filename("x.exe"), None);
    }
}
