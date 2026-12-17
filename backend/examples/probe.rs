//! Dev probe against real hardware: `AMT_HOST=.. AMT_PASSWORD=.. cargo run --example probe -- [enable] [kvm]`
use amt_control::amt::{WsmanClient, capabilities, power};
use amt_control::redirection::protocol::{self, RedirProtocol};
use std::time::Duration;

#[tokio::main]
async fn main() {
    let host = std::env::var("AMT_HOST").unwrap();
    let pass = std::env::var("AMT_PASSWORD").unwrap();
    let args: Vec<String> = std::env::args().collect();
    let ip: std::net::IpAddr = host.parse().unwrap();
    let c = WsmanClient::new(
        (ip, 16992).into(),
        false,
        "admin",
        &pass,
        Duration::from_secs(15),
    )
    .unwrap();
    if let Ok(cls) = std::env::var("ENUM") {
        for e in c.enumerate(&cls).await.unwrap() {
            println!("{}", e.to_xml());
        }
        return;
    }
    println!("power: {:?}", power::query(&c).await);
    let caps = if args.iter().any(|a| a == "enable") {
        capabilities::enable_redirection(&c).await
    } else {
        capabilities::discover(&c).await
    };
    println!("caps: {caps:#?}");
    if args.iter().any(|a| a == "kvm") {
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
        conn.need(12).await.unwrap();
        let ver = conn.consume(12);
        println!("RFB version: {:?}", String::from_utf8_lossy(&ver));
        conn.send(b"RFB 003.008\n").await.unwrap();
        conn.need(1).await.unwrap();
        let n = conn.buf[0] as usize;
        conn.need(1 + n).await.unwrap();
        let sec = conn.consume(1 + n);
        println!("security types: {:?}", &sec[1..]);
        conn.send(&[1]).await.unwrap();
        conn.need(4).await.unwrap();
        println!("security result: {:?}", conn.consume(4));
        conn.send(&[1]).await.unwrap(); // shared
        conn.need(24).await.unwrap();
        let si = conn.buf[..24].to_vec();
        let nl = u32::from_be_bytes([si[20], si[21], si[22], si[23]]) as usize;
        conn.need(24 + nl).await.unwrap();
        let si = conn.consume(24 + nl);
        println!(
            "w={} h={} bpp={} depth={} name={:?}",
            u16::from_be_bytes([si[0], si[1]]),
            u16::from_be_bytes([si[2], si[3]]),
            si[4],
            si[5],
            String::from_utf8_lossy(&si[24..])
        );
        // SetPixelFormat 32bpp depth 24 truecolor (what noVNC sends)
        let bpp: usize = std::env::var("BPP")
            .ok()
            .and_then(|v| v.parse().ok())
            .unwrap_or(16);
        if bpp == 32 {
            conn.send(&[
                0u8, 0, 0, 0, 32, 24, 0, 1, 0, 255, 0, 255, 0, 255, 16, 8, 0, 0, 0, 0,
            ])
            .await
            .unwrap();
        }
        // SetEncodings: raw only
        conn.send(&[2, 0, 0, 1, 0, 0, 0, 0]).await.unwrap();
        // FB update request full
        let (w, h) = (
            u16::from_be_bytes([si[0], si[1]]),
            u16::from_be_bytes([si[2], si[3]]),
        );
        let mut r = vec![3u8, 0, 0, 0, 0, 0];
        r.extend_from_slice(&w.to_be_bytes());
        r.extend_from_slice(&h.to_be_bytes());
        conn.send(&r).await.unwrap();
        conn.io_timeout = Duration::from_secs(10);
        match conn.need(16).await {
            Ok(()) => {
                let b = &conn.buf;
                println!(
                    "msg type {} rects {} first rect {}x{} enc {}",
                    b[0],
                    u16::from_be_bytes([b[2], b[3]]),
                    u16::from_be_bytes([b[8], b[9]]),
                    u16::from_be_bytes([b[10], b[11]]),
                    i32::from_be_bytes([b[12], b[13], b[14], b[15]])
                );
                let (rw, rh) = (
                    u16::from_be_bytes([b[8], b[9]]) as usize,
                    u16::from_be_bytes([b[10], b[11]]) as usize,
                );
                let want = 16 + rw * rh * (bpp / 8);
                let t = std::time::Instant::now();
                match conn.need(want).await {
                    Ok(()) => println!(
                        "got full raw rect ({} bytes) in {:?}; extra buffered {}",
                        want,
                        t.elapsed(),
                        conn.buf.len() - want
                    ),
                    Err(e) => println!("rect read failed: {e}, have {}", conn.buf.len()),
                }
            }
            Err(e) => println!("no update: {e}"),
        }
    }
}
