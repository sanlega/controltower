//! KVM: transports to the device and the RFB bridge to the browser (noVNC over WebSocket).
//!
//! The bridge terminates RFB on both sides. Towards the device it keeps the native pixel format
//! (AMT: RGB565) with Raw encoding; towards the browser it presents RFB 3.8, security None (the
//! WebSocket is already authenticated), 32bpp, and re-encodes as ZRLE when the client allows it.
//! It also advertises the QEMU extended key event so it receives physical scancodes.

use std::future::Future;
use std::net::SocketAddr;
use std::pin::Pin;
use std::sync::Arc;
use std::sync::atomic::Ordering;
use std::time::{Duration, Instant};

use axum::extract::ws::{CloseFrame, Message, WebSocket};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::TcpStream;
use tokio::time::timeout;

use super::keymap::{KeyState, Layout};
use super::protocol::{self, Conn, RedirError, RedirProtocol};
use super::rfb::{self, Converter, PixelFormat, Zrle};
use crate::sessions::RemoteSession;

type BoxFut<'a, T> = Pin<Box<dyn Future<Output = T> + Send + 'a>>;

/// A transport yields an RFB byte stream from the device.
pub trait KvmTransport: Send + Sync {
    fn name(&self) -> &'static str;
    fn connect(&self) -> BoxFut<'_, Result<Upstream, RedirError>>;
}

pub struct Upstream {
    pub conn: Conn,
    pub intel: bool,
    pub rfb_password: Option<String>,
}

/// Intel AMT Redirection (TCP 16994): KVMR session + Digest auth, then RFB 4.0.
pub struct IntelRedirectionKvmTransport {
    pub addr: SocketAddr,
    pub tls: bool,
    pub user: String,
    pub pass: String,
    pub timeout: Duration,
}

impl KvmTransport for IntelRedirectionKvmTransport {
    fn name(&self) -> &'static str {
        "intel"
    }
    fn connect(&self) -> BoxFut<'_, Result<Upstream, RedirError>> {
        Box::pin(async move {
            let mut conn = protocol::connect(
                self.addr,
                self.tls,
                &self.user,
                &self.pass,
                RedirProtocol::Kvm,
                self.timeout,
            )
            .await?;
            protocol::open_kvm(&mut conn).await?;
            Ok(Upstream {
                conn,
                intel: true,
                rfb_password: None,
            })
        })
    }
}

/// Standard RFB on TCP 5900 (only when the firmware supports and enables it).
pub struct StandardRfbKvmTransport {
    pub addr: SocketAddr,
    pub password: Option<String>,
    pub timeout: Duration,
}

impl KvmTransport for StandardRfbKvmTransport {
    fn name(&self) -> &'static str {
        "rfb"
    }
    fn connect(&self) -> BoxFut<'_, Result<Upstream, RedirError>> {
        Box::pin(async move {
            let stream = timeout(self.timeout, TcpStream::connect(self.addr))
                .await
                .map_err(|_| RedirError::Timeout)?
                .map_err(|_| RedirError::Connect)?;
            stream.set_nodelay(true).ok();
            Ok(Upstream {
                conn: Conn {
                    stream: Box::new(stream),
                    buf: Vec::new(),
                    io_timeout: self.timeout,
                },
                intel: false,
                rfb_password: self.password.clone(),
            })
        })
    }
}

pub struct BridgeOpts {
    pub name: String,
    pub layout: Layout,
    pub idle_timeout: Duration,
}

const ENC_RAW: i32 = 0;
const ENC_ZRLE: i32 = 16;
const ENC_DESKTOP_SIZE: i32 = -223;
const ENC_QEMU_EXT_KEY: i32 = -258;
const MAX_CLIENT_CUT: usize = 1 << 20;

fn be16(b: &[u8]) -> u16 {
    u16::from_be_bytes([b[0], b[1]])
}
fn be32(b: &[u8]) -> u32 {
    u32::from_be_bytes([b[0], b[1], b[2], b[3]])
}

async fn ws_send(ws: &mut WebSocket, data: Vec<u8>, s: &RemoteSession) -> Result<(), String> {
    s.stats
        .bytes_down
        .fetch_add(data.len() as u64, Ordering::Relaxed);
    ws.send(Message::Binary(data.into()))
        .await
        .map_err(|_| "navegador desconectado".to_string())
}

/// Read exactly `n` bytes from the browser (handshake phase).
async fn ws_need(ws: &mut WebSocket, buf: &mut Vec<u8>, n: usize) -> Result<Vec<u8>, String> {
    while buf.len() < n {
        match timeout(Duration::from_secs(15), ws.recv()).await {
            Err(_) => return Err("el navegador no completó el saludo RFB".into()),
            Ok(Some(Ok(Message::Binary(b)))) => buf.extend_from_slice(&b),
            Ok(Some(Ok(Message::Close(_)))) | Ok(None) | Ok(Some(Err(_))) => {
                return Err("navegador desconectado".into());
            }
            Ok(Some(Ok(_))) => {}
        }
    }
    Ok(buf.drain(..n).collect())
}

/// Run a KVM session until either side closes, the session is cancelled or it idles out.
/// Returns the human-readable end reason.
pub async fn run_bridge(
    mut ws: WebSocket,
    up: Upstream,
    opts: BridgeOpts,
    session: Arc<RemoteSession>,
) -> Result<String, String> {
    let Upstream {
        mut conn,
        intel,
        rfb_password,
    } = up;
    let si = rfb::handshake_upstream(&mut conn, rfb_password.as_deref())
        .await
        .map_err(|e| e.to_string())?;
    session
        .stats
        .width
        .store(si.width as u32, Ordering::Relaxed);
    session
        .stats
        .height
        .store(si.height as u32, Ordering::Relaxed);
    // Upstream: keep the native pixel format; ask for Raw + DesktopSize only.
    let mut enc = vec![2u8, 0, 0, 2];
    enc.extend_from_slice(&ENC_RAW.to_be_bytes());
    enc.extend_from_slice(&ENC_DESKTOP_SIZE.to_be_bytes());
    conn.send(&enc).await.map_err(|e| e.to_string())?;

    // Downstream handshake (we are the RFB server for noVNC).
    let mut cbuf = Vec::new();
    ws_send(&mut ws, b"RFB 003.008\n".to_vec(), &session).await?;
    let v = ws_need(&mut ws, &mut cbuf, 12).await?;
    if !v.starts_with(b"RFB 003.") {
        return Err("el cliente no habla RFB 3.x".into());
    }
    ws_send(&mut ws, vec![1, 1], &session).await?; // one security type: None
    let choice = ws_need(&mut ws, &mut cbuf, 1).await?;
    if choice[0] != 1 {
        return Err("el cliente eligió una seguridad no ofrecida".into());
    }
    ws_send(&mut ws, vec![0, 0, 0, 0], &session).await?; // SecurityResult OK
    ws_need(&mut ws, &mut cbuf, 1).await?; // ClientInit (shared flag)
    let mut conv = Converter::new(si.pf, PixelFormat::RGBX32);
    ws_send(
        &mut ws,
        rfb::server_init_msg(si.width, si.height, conv.dst, &opts.name),
        &session,
    )
    .await?;
    session.set_status("active");

    let (mut rd, mut wr) = tokio::io::split(conn.stream);
    let mut ubuf = conn.buf;
    let mut keys = KeyState::new(opts.layout);
    let mut zrle: Option<Zrle> = None;
    let mut client_desktop_size = false;
    let mut qemu_acked = false;
    let mut last_input = Instant::now();
    // AMT stalls (and drops the session ~30 s later) when more than one FramebufferUpdateRequest
    // is outstanding, so keep exactly one in flight and merge the rest.
    let mut in_flight: Option<(Instant, bool)> = None; // (sent at, incremental)
    let mut queued: Option<Vec<u8>> = None;
    let mut tick = tokio::time::interval(Duration::from_secs(3));
    let mut rbuf = vec![0u8; 64 * 1024];
    let (mut fb_w, mut fb_h) = (si.width, si.height);

    macro_rules! up_send {
        ($data:expr) => {{
            let d: &[u8] = $data;
            session
                .stats
                .bytes_up
                .fetch_add(d.len() as u64, Ordering::Relaxed);
            timeout(Duration::from_secs(10), wr.write_all(d))
                .await
                .map_err(|_| "AMT no acepta datos (timeout)".to_string())?
                .map_err(|_| "conexión con AMT cerrada".to_string())?;
        }};
    }

    // Inner block so every early exit still reaches the key release below.
    let result: Result<String, String> = async { loop {
        tokio::select! {
            _ = session.cancel.cancelled() => break Ok("sesión cerrada".into()),
            _ = tick.tick() => {
                if last_input.elapsed() > opts.idle_timeout {
                    break Ok("cerrada por inactividad".into());
                }
                if intel {
                    // HW-KVM keepalive used by MeshCommander: empty KvmDataChannel ClientCutText.
                    let mut ka = vec![6u8, 0, 0, 0];
                    ka.extend_from_slice(&16u32.to_be_bytes());
                    ka.extend_from_slice(b"\0KvmDataChannel\0");
                    up_send!(&ka);
                }
            }
            msg = ws.recv() => {
                let data = match msg {
                    Some(Ok(Message::Binary(b))) => b,
                    Some(Ok(Message::Close(_))) | None => break Ok("navegador desconectado".into()),
                    Some(Err(_)) => break Ok("navegador desconectado".into()),
                    Some(Ok(_)) => continue,
                };
                cbuf.extend_from_slice(&data);
                // Parse complete client messages.
                loop {
                    if cbuf.is_empty() { break; }
                    let need = match cbuf[0] {
                        0 => 20,
                        2 => if cbuf.len() >= 4 { 4 + 4 * be16(&cbuf[2..]) as usize } else { 4 },
                        3 => 10,
                        4 => 8,
                        5 => 6,
                        6 => if cbuf.len() >= 8 { 8 + be32(&cbuf[4..]) as usize } else { 8 },
                        255 => if cbuf.len() >= 2 && cbuf[1] == 0 { 12 } else { break_err("mensaje QEMU no soportado")? },
                        t => return Err(format!("mensaje RFB de cliente desconocido: {t}")),
                    };
                    if cbuf[0] == 6 && need > MAX_CLIENT_CUT + 8 {
                        return Err("portapapeles demasiado grande".into());
                    }
                    if cbuf.len() < need { break; }
                    let m: Vec<u8> = cbuf.drain(..need).collect();
                    match m[0] {
                        0 => {
                            let pf = PixelFormat::parse(&m[4..20]);
                            if !pf.true_color || ![8, 16, 32].contains(&pf.bpp) {
                                break_err("el cliente pidió un formato de píxel no soportado")?;
                            }
                            conv.set_dst(pf);
                        }
                        2 => {
                            let encs: Vec<i32> = m[4..].as_chunks::<4>().0.iter().map(|c| be32(c) as i32).collect();
                            zrle = encs.contains(&ENC_ZRLE).then(Zrle::default);
                            client_desktop_size = encs.contains(&ENC_DESKTOP_SIZE);
                            if keys.layout.uses_scancodes() && encs.contains(&ENC_QEMU_EXT_KEY) && !qemu_acked {
                                // Acknowledge the pseudo-encoding so noVNC switches to scancode key events.
                                qemu_acked = true;
                                let mut fbu = vec![0u8, 0, 0, 1, 0, 0, 0, 0, 0, 0, 0, 0];
                                fbu.extend_from_slice(&ENC_QEMU_EXT_KEY.to_be_bytes());
                                ws_send(&mut ws, fbu, &session).await?;
                            }
                        }
                        3 => {
                            // Clamp to the current framebuffer to protect the firmware.
                            let (x, y) = (be16(&m[2..]).min(fb_w.saturating_sub(1)), be16(&m[4..]).min(fb_h.saturating_sub(1)));
                            let (w, h) = (be16(&m[6..]).min(fb_w - x), be16(&m[8..]).min(fb_h - y));
                            let mut r = vec![3u8, m[1]];
                            for v in [x, y, w.max(1), h.max(1)] { r.extend_from_slice(&v.to_be_bytes()); }
                            if in_flight.is_none() {
                                in_flight = Some((Instant::now(), m[1] != 0));
                                up_send!(&r);
                            } else {
                                queued = Some(merge_request(queued.take(), r, fb_w, fb_h));
                            }
                        }
                        4 => {
                            last_input = Instant::now();
                            if let Some(k) = keys.translate(m[1] != 0, be32(&m[4..]), None) {
                                let mut e = vec![4u8, m[1], 0, 0];
                                e.extend_from_slice(&k.to_be_bytes());
                                up_send!(&e);
                            }
                        }
                        255 => {
                            last_input = Instant::now();
                            let down = be16(&m[2..]) != 0;
                            let scancode = be32(&m[8..]);
                            if let Some(k) = keys.translate(down, be32(&m[4..]), (scancode != 0).then_some(scancode)) {
                                let mut e = vec![4u8, down as u8, 0, 0];
                                e.extend_from_slice(&k.to_be_bytes());
                                up_send!(&e);
                            }
                        }
                        5 => {
                            last_input = Instant::now();
                            let x = be16(&m[2..]).min(fb_w.saturating_sub(1));
                            let y = be16(&m[4..]).min(fb_h.saturating_sub(1));
                            let mut p = vec![5u8, m[1]];
                            p.extend_from_slice(&x.to_be_bytes());
                            p.extend_from_slice(&y.to_be_bytes());
                            up_send!(&p);
                        }
                        _ => {} // ClientCutText: clipboard is not forwarded.
                    }
                }
            }
            r = rd.read(&mut rbuf) => {
                match r {
                    Ok(0) | Err(_) => break Ok("AMT cerró la sesión KVM. ¿Pantalla negra? Conecta un monitor o emulador HDMI/DP al equipo".into()),
                    Ok(n) => ubuf.extend_from_slice(&rbuf[..n]),
                }
                if ubuf.len() > 64 * 1024 * 1024 {
                    break Err("búfer de AMT desbordado".into());
                }
                // Forward complete server messages.
                while let Some((len, kind)) = server_msg_len(&ubuf, conv.src_bpp())? {
                    let m: Vec<u8> = ubuf.drain(..len).collect();
                    match kind {
                        ServerMsg::Update => {
                            // A non-incremental request is answered right away: its round trip is the latency.
                            if let Some((t, false)) = in_flight {
                                session.stats.latency_ms.store(t.elapsed().as_millis() as u64, Ordering::Relaxed);
                            }
                            in_flight = None;
                            let (out, resized) = convert_update(&m, &conv, zrle.as_mut(), client_desktop_size)?;
                            if let Some((w, h)) = resized {
                                fb_w = w;
                                fb_h = h;
                                session.stats.width.store(w as u32, Ordering::Relaxed);
                                session.stats.height.store(h as u32, Ordering::Relaxed);
                            }
                            ws_send(&mut ws, out, &session).await?;
                            if let Some(r) = queued.take() {
                                in_flight = Some((Instant::now(), r[1] != 0));
                                up_send!(&r);
                            }
                        }
                        ServerMsg::Bell => ws_send(&mut ws, vec![2], &session).await?,
                        ServerMsg::Ignore => {}
                    }
                }
            }
        }
    } }.await;

    // Release any key still held so the remote does not see a stuck key.
    for k in keys.release_all() {
        let mut e = vec![4u8, 0, 0, 0];
        e.extend_from_slice(&k.to_be_bytes());
        let _ = timeout(Duration::from_secs(2), wr.write_all(&e)).await;
    }
    finish(&mut ws, result).await
}

/// Merge a pending FramebufferUpdateRequest with a newer one: a non-incremental request wins and
/// two different regions widen to the whole framebuffer.
fn merge_request(old: Option<Vec<u8>>, new: Vec<u8>, fb_w: u16, fb_h: u16) -> Vec<u8> {
    let Some(old) = old else { return new };
    if old[2..] == new[2..] {
        return if old[1] == 0 { old } else { new };
    }
    let mut r = vec![3u8, old[1] & new[1], 0, 0, 0, 0];
    r.extend_from_slice(&fb_w.to_be_bytes());
    r.extend_from_slice(&fb_h.to_be_bytes());
    r
}

fn break_err(m: &str) -> Result<usize, String> {
    Err(m.to_string())
}

async fn finish(ws: &mut WebSocket, r: Result<String, String>) -> Result<String, String> {
    close_with_reason(ws, &r).await;
    r
}

/// Close the browser socket telling it why (code 4000 = error), so the UI can show the reason.
pub async fn close_with_reason(ws: &mut WebSocket, r: &Result<String, String>) {
    let (code, reason) = match r {
        Ok(m) => (1000, m.as_str()),
        Err(e) => (4000, e.as_str()),
    };
    // WebSocket close reasons are limited to 123 bytes.
    let mut end = reason.len().min(120);
    while !reason.is_char_boundary(end) {
        end -= 1;
    }
    let _ = ws
        .send(Message::Close(Some(CloseFrame {
            code,
            reason: reason[..end].to_string().into(),
        })))
        .await;
}

enum ServerMsg {
    Update,
    Bell,
    Ignore,
}

/// Length of the next complete server->client message, or None if more bytes are needed.
fn server_msg_len(b: &[u8], bpp: usize) -> Result<Option<(usize, ServerMsg)>, String> {
    if b.is_empty() {
        return Ok(None);
    }
    match b[0] {
        0 => {
            if b.len() < 4 {
                return Ok(None);
            }
            let n = be16(&b[2..]) as usize;
            let mut p = 4;
            for _ in 0..n {
                if b.len() < p + 12 {
                    return Ok(None);
                }
                let (w, h) = (be16(&b[p + 4..]) as usize, be16(&b[p + 6..]) as usize);
                let enc = be32(&b[p + 8..]) as i32;
                p += 12;
                match enc {
                    ENC_RAW => p += w * h * bpp,
                    ENC_DESKTOP_SIZE => {}
                    e => return Err(format!("AMT envió una codificación no solicitada: {e}")),
                }
            }
            Ok((b.len() >= p).then_some((p, ServerMsg::Update)))
        }
        1 => {
            if b.len() < 6 {
                return Ok(None);
            }
            let p = 6 + 6 * be16(&b[4..]) as usize;
            Ok((b.len() >= p).then_some((p, ServerMsg::Ignore)))
        }
        2 => Ok(Some((1, ServerMsg::Bell))),
        3 => {
            if b.len() < 8 {
                return Ok(None);
            }
            let p = 8 + be32(&b[4..]) as usize;
            Ok((b.len() >= p).then_some((p, ServerMsg::Ignore)))
        }
        t => Err(format!("mensaje RFB de servidor desconocido: {t}")),
    }
}

/// Convert one upstream FramebufferUpdate into the client's format/encoding.
fn convert_update(
    m: &[u8],
    conv: &Converter,
    mut zrle: Option<&mut Zrle>,
    desktop_size: bool,
) -> Result<(Vec<u8>, Option<(u16, u16)>), String> {
    let n = be16(&m[2..]) as usize;
    let bpp = conv.src_bpp();
    let mut out = Vec::with_capacity(m.len() * 2);
    out.extend_from_slice(&[0, 0, 0, 0]);
    let mut count = 0u16;
    let mut resized = None;
    let mut p = 4;
    for _ in 0..n {
        let hdr = &m[p..p + 12];
        let (w, h) = (be16(&hdr[4..]) as usize, be16(&hdr[6..]) as usize);
        let enc = be32(&hdr[8..]) as i32;
        p += 12;
        match enc {
            ENC_DESKTOP_SIZE => {
                resized = Some((w as u16, h as u16));
                if desktop_size {
                    out.extend_from_slice(hdr);
                    count += 1;
                }
            }
            _ => {
                let px = &m[p..p + w * h * bpp];
                p += w * h * bpp;
                if w == 0 || h == 0 {
                    continue;
                }
                out.extend_from_slice(&hdr[..8]);
                match zrle.as_deref_mut() {
                    Some(z) => {
                        out.extend_from_slice(&ENC_ZRLE.to_be_bytes());
                        out.extend_from_slice(&z.encode(conv, w, h, px));
                    }
                    None => {
                        out.extend_from_slice(&ENC_RAW.to_be_bytes());
                        conv.convert_raw(px, &mut out);
                    }
                }
                count += 1;
            }
        }
    }
    out[2..4].copy_from_slice(&count.to_be_bytes());
    Ok((out, resized))
}

#[cfg(test)]
mod tests {
    use super::merge_request;

    fn req(inc: u8, x: u16, y: u16, w: u16, h: u16) -> Vec<u8> {
        let mut r = vec![3, inc];
        for v in [x, y, w, h] {
            r.extend_from_slice(&v.to_be_bytes());
        }
        r
    }

    #[test]
    fn merges_update_requests() {
        assert_eq!(
            merge_request(None, req(1, 0, 0, 10, 10), 800, 600),
            req(1, 0, 0, 10, 10)
        );
        // Same region: non-incremental wins.
        assert_eq!(
            merge_request(
                Some(req(0, 0, 0, 800, 600)),
                req(1, 0, 0, 800, 600),
                800,
                600
            ),
            req(0, 0, 0, 800, 600)
        );
        // Different regions widen to the full screen, incremental only if both were.
        assert_eq!(
            merge_request(Some(req(1, 0, 0, 1, 1)), req(1, 5, 5, 10, 10), 800, 600),
            req(1, 0, 0, 800, 600)
        );
        assert_eq!(
            merge_request(Some(req(0, 0, 0, 1, 1)), req(1, 5, 5, 10, 10), 800, 600),
            req(0, 0, 0, 800, 600)
        );
    }
}
