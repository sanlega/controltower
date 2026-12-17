//! Serial-over-LAN over the AMT redirection channel, bridged to xterm.js.
//! Message layout from MeshCentral's amt-redir-ws (Apache-2.0): settings 0x20 -> 0x21,
//! ack 0x27, host->client data 0x2A, client->host data 0x28, keepalive 0x2B.

use std::net::SocketAddr;
use std::sync::Arc;
use std::sync::atomic::Ordering;
use std::time::{Duration, Instant};

use axum::extract::ws::{Message, WebSocket};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::time::timeout;

use super::protocol::{self, RedirError, RedirProtocol};
use crate::sessions::RemoteSession;

pub async fn open(
    addr: SocketAddr,
    tls: bool,
    user: &str,
    pass: &str,
    t: Duration,
) -> Result<protocol::Conn, RedirError> {
    let mut c = protocol::connect(addr, tls, user, pass, RedirProtocol::Sol, t).await?;
    let mut m = vec![0x20, 0, 0, 0];
    m.extend_from_slice(&1u32.to_le_bytes()); // sequence
    for v in [10000u16, 100, 0, 10000, 100, 0] {
        // MaxTxBuffer, TxTimeout, TxOverflowTimeout, RxTimeout, RxFlushTimeout, Heartbeat
        m.extend_from_slice(&v.to_le_bytes());
    }
    m.extend_from_slice(&0u32.to_le_bytes());
    c.send(&m).await?;
    c.need(23).await?;
    if c.buf[0] != 0x21 {
        return Err(RedirError::Protocol(format!(
            "SOL: esperaba 0x21, recibido {:#04x}",
            c.buf[0]
        )));
    }
    c.consume(23);
    let mut ack = vec![0x27, 0, 0, 0];
    ack.extend_from_slice(&2u32.to_le_bytes());
    ack.extend_from_slice(&[0, 0, 0x1b, 0, 0, 0]);
    c.send(&ack).await?;
    Ok(c)
}

/// Bridge until close. Terminal bytes are never logged.
pub async fn run_bridge(
    mut ws: WebSocket,
    conn: protocol::Conn,
    session: Arc<RemoteSession>,
    idle: Duration,
) -> Result<String, String> {
    let (mut rd, mut wr) = tokio::io::split(conn.stream);
    let mut buf = conn.buf;
    let mut seq: u32 = 3;
    let mut rbuf = vec![0u8; 16 * 1024];
    let mut tick = tokio::time::interval(Duration::from_secs(2));
    let mut last_input = Instant::now();
    let mut last_ping = Instant::now();
    session.set_status("active");

    let r = async {
        loop {
            tokio::select! {
                _ = session.cancel.cancelled() => return Ok("sesión cerrada".to_string()),
                _ = tick.tick() => {
                    if last_input.elapsed() > idle {
                        return Ok("cerrada por inactividad".into());
                    }
                    let mut ka = vec![0x2B, 0, 0, 0];
                    ka.extend_from_slice(&seq.to_le_bytes());
                    seq = seq.wrapping_add(1);
                    wr.write_all(&ka).await.map_err(|_| "conexión SOL cerrada".to_string())?;
                    // A quiet console (BIOS menu) sends nothing to the browser; proxies such as
                    // Cloudflare drop websockets after 100 s without traffic.
                    if last_ping.elapsed() >= Duration::from_secs(30) {
                        last_ping = Instant::now();
                        ws.send(Message::Ping(Vec::new().into())).await.map_err(|_| "navegador desconectado".to_string())?;
                    }
                }
                msg = ws.recv() => {
                    let data: Vec<u8> = match msg {
                        Some(Ok(Message::Binary(b))) => b.to_vec(),
                        Some(Ok(Message::Text(t))) => t.as_bytes().to_vec(),
                        Some(Ok(Message::Close(_))) | None | Some(Err(_)) => return Ok("navegador desconectado".into()),
                        Some(Ok(_)) => continue,
                    };
                    last_input = Instant::now();
                    for chunk in data.chunks(4000) {
                        let mut m = vec![0x28, 0, 0, 0];
                        m.extend_from_slice(&seq.to_le_bytes());
                        seq = seq.wrapping_add(1);
                        m.extend_from_slice(&(chunk.len() as u16).to_le_bytes());
                        m.extend_from_slice(chunk);
                        session.stats.bytes_up.fetch_add(m.len() as u64, Ordering::Relaxed);
                        timeout(Duration::from_secs(10), wr.write_all(&m)).await.map_err(|_| "AMT no acepta datos".to_string())?.map_err(|_| "conexión SOL cerrada".to_string())?;
                    }
                }
                r = rd.read(&mut rbuf) => {
                    match r {
                        Ok(0) | Err(_) => return Ok("AMT cerró la sesión SOL".into()),
                        Ok(n) => buf.extend_from_slice(&rbuf[..n]),
                    }
                    loop {
                        if buf.is_empty() { break; }
                        let len = match buf[0] {
                            0x2A => {
                                if buf.len() < 10 { break; }
                                10 + u16::from_le_bytes([buf[8], buf[9]]) as usize
                            }
                            0x2B => 8,
                            0x29 => 10,
                            0x21 => 23,
                            t => return Err(format!("mensaje SOL desconocido: {t:#04x}")),
                        };
                        if buf.len() < len { break; }
                        let m: Vec<u8> = buf.drain(..len).collect();
                        if m[0] == 0x2A && len > 10 {
                            session.stats.bytes_down.fetch_add((len - 10) as u64, Ordering::Relaxed);
                            ws.send(Message::Binary(m[10..].to_vec().into())).await.map_err(|_| "navegador desconectado".to_string())?;
                        }
                    }
                }
            }
        }
    }
    .await;
    super::kvm::close_with_reason(&mut ws, &r).await;
    r
}
