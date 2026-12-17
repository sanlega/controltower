//! Dev harness against real hardware: drives an AMT KVM session directly (no browser, no bridge)
//! and logs every server message with timestamps.
//! `AMT_HOST=.. AMT_PASSWORD=.. SECS=20 KEEPALIVE=1 MOUSE=1 ENC=0,-223 cargo run --example kvmloop`
use amt_control::redirection::protocol::{self, RedirProtocol};
use amt_control::redirection::rfb;
use std::time::{Duration, Instant};
use tokio::io::{AsyncReadExt, AsyncWriteExt};

fn env(k: &str, d: &str) -> String {
    std::env::var(k).unwrap_or_else(|_| d.to_string())
}

#[tokio::main]
async fn main() {
    let ip: std::net::IpAddr = env("AMT_HOST", "").parse().unwrap();
    let pass = std::env::var("AMT_PASSWORD").unwrap();
    let secs: u64 = env("SECS", "20").parse().unwrap();
    let keepalive = env("KEEPALIVE", "1") == "1";
    let mouse = env("MOUSE", "1") == "1";
    let encs: Vec<i32> = env("ENC", "0,-223")
        .split(',')
        .map(|s| s.parse().unwrap())
        .collect();

    let mut conn = protocol::connect(
        (ip, 16994).into(),
        false,
        "admin",
        &pass,
        RedirProtocol::Kvm,
        Duration::from_secs(10),
    )
    .await
    .unwrap();
    protocol::open_kvm(&mut conn).await.unwrap();
    let si = rfb::handshake_upstream(&mut conn, None).await.unwrap();
    let bpp = si.pf.bytes_pp();
    println!("init {}x{} bytes/px {}", si.width, si.height, bpp);
    let mut m = vec![2u8, 0];
    m.extend_from_slice(&(encs.len() as u16).to_be_bytes());
    for e in &encs {
        m.extend_from_slice(&e.to_be_bytes());
    }
    let fbur = |inc: u8| {
        let mut r = vec![3u8, inc, 0, 0, 0, 0];
        r.extend_from_slice(&si.width.to_be_bytes());
        r.extend_from_slice(&si.height.to_be_bytes());
        r
    };
    m.extend_from_slice(&fbur(0));
    let (mut rd, mut wr) = tokio::io::split(conn.stream);
    wr.write_all(&m).await.unwrap();
    let mut buf = conn.buf;
    let t0 = Instant::now();
    let mut tick = tokio::time::interval(Duration::from_secs(1));
    let mut n_tick = 0u32;
    let mut rb = vec![0u8; 65536];
    let ms = |t: Instant| t.elapsed().as_millis();
    loop {
        if t0.elapsed() > Duration::from_secs(secs) {
            println!("{} ms: done, session alive", ms(t0));
            break;
        }
        tokio::select! {
            _ = tick.tick() => {
                n_tick += 1;
                if mouse {
                    let x = 100 + (n_tick * 37 % 400) as u16;
                    let mut p = vec![5u8, 0];
                    p.extend_from_slice(&x.to_be_bytes());
                    p.extend_from_slice(&200u16.to_be_bytes());
                    wr.write_all(&p).await.unwrap();
                }
                if keepalive && n_tick.is_multiple_of(3) {
                    let mut ka = vec![6u8, 0, 0, 0];
                    ka.extend_from_slice(&16u32.to_be_bytes());
                    ka.extend_from_slice(b"\0KvmDataChannel\0");
                    wr.write_all(&ka).await.unwrap();
                }
            }
            r = rd.read(&mut rb) => {
                let n = r.unwrap();
                if n == 0 { println!("{} ms: AMT CLOSED (buffered {})", ms(t0), buf.len()); break; }
                buf.extend_from_slice(&rb[..n]);
                // Parse whole messages.
                loop {
                    if buf.is_empty() { break; }
                    match buf[0] {
                        0 => {
                            if buf.len() < 4 { break; }
                            let nr = u16::from_be_bytes([buf[2], buf[3]]) as usize;
                            let mut off = 4;
                            let mut ok = true;
                            let mut enc_seen = Vec::new();
                            for _ in 0..nr {
                                if buf.len() < off + 12 { ok = false; break; }
                                let w = u16::from_be_bytes([buf[off + 4], buf[off + 5]]) as usize;
                                let h = u16::from_be_bytes([buf[off + 6], buf[off + 7]]) as usize;
                                let e = i32::from_be_bytes([buf[off + 8], buf[off + 9], buf[off + 10], buf[off + 11]]);
                                off += 12;
                                if e == 0 { off += w * h * bpp; }
                                else if e == 16 { if buf.len() < off + 4 { ok = false; break; } off += 4 + u32::from_be_bytes([buf[off], buf[off + 1], buf[off + 2], buf[off + 3]]) as usize; }
                                else if e != -223 { println!("{} ms: enc {e} rect {w}x{h}, {} bytes buffered (not decoded)", ms(t0), buf.len()); buf.clear(); wr.write_all(&fbur(1)).await.unwrap(); ok = false; break; }
                                if !enc_seen.contains(&e) { enc_seen.push(e); }
                            }
                            if !ok || buf.len() < off { break; }
                            buf.drain(..off);
                            println!("{} ms: update {nr} rects encs {enc_seen:?} ({off} bytes)", ms(t0));
                            wr.write_all(&fbur(1)).await.unwrap();
                        }
                        2 => { println!("{} ms: bell", ms(t0)); buf.drain(..1); }
                        3 => {
                            if buf.len() < 8 { break; }
                            let l = 8 + u32::from_be_bytes([buf[4], buf[5], buf[6], buf[7]]) as usize;
                            if buf.len() < l { break; }
                            println!("{} ms: server cut text {:?}", ms(t0), String::from_utf8_lossy(&buf[8..l]));
                            buf.drain(..l);
                        }
                        t => { println!("{} ms: unknown msg {t} ({} bytes buffered)", ms(t0), buf.len()); buf.clear(); }
                    }
                }
            }
        }
    }
}
