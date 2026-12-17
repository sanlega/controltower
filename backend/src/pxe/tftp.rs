//! Read-only TFTP (RFC 1350 + blksize/tsize options, RFC 2347/2348/2349) serving only the
//! iPXE binaries. Everything else (kernels, root images) goes over HTTP from iPXE.

use std::net::SocketAddr;
use std::path::Path;
use std::time::Duration;

use tokio::net::UdpSocket;

pub const FILES: [&str; 3] = ["undionly.kpxe", "ipxe.efi", "snponly.efi"];

#[derive(Debug, PartialEq)]
pub struct Rrq {
    pub file: String,
    pub blksize: Option<usize>,
    pub tsize: bool,
}

pub fn parse_rrq(b: &[u8]) -> Option<Rrq> {
    if b.len() < 4 || b[..2] != [0, 1] {
        return None;
    }
    let mut parts = b[2..]
        .split(|&c| c == 0)
        .map(|s| String::from_utf8_lossy(s).into_owned());
    let file = parts.next()?;
    let _mode = parts.next()?;
    let mut r = Rrq {
        // Firmware sends "/ipxe.efi" or "ipxe.efi": keep the last component only.
        file: file
            .rsplit(['/', '\\'])
            .next()
            .unwrap_or_default()
            .to_string(),
        blksize: None,
        tsize: false,
    };
    while let (Some(k), Some(v)) = (parts.next(), parts.next()) {
        match k.to_ascii_lowercase().as_str() {
            "blksize" => r.blksize = v.parse::<usize>().ok().map(|n| n.clamp(8, 1468)),
            "tsize" => r.tsize = true,
            _ => {}
        }
    }
    Some(r)
}

fn error(code: u8, msg: &str) -> Vec<u8> {
    let mut p = vec![0, 5, 0, code];
    p.extend_from_slice(msg.as_bytes());
    p.push(0);
    p
}

/// Send `data` to `peer` from a fresh socket (the transfer id), waiting for each ACK.
async fn send_all(sock: &UdpSocket, peer: SocketAddr, r: &Rrq, data: &[u8]) -> Result<(), String> {
    let blk = r.blksize.unwrap_or(512);
    let mut buf = [0u8; 1500];
    // Send `pkt` until the peer ACKs block `want`.
    async fn exchange(
        sock: &UdpSocket,
        peer: SocketAddr,
        pkt: &[u8],
        want: u16,
        buf: &mut [u8],
    ) -> Result<(), String> {
        for _ in 0..6 {
            sock.send_to(pkt, peer).await.map_err(|e| e.to_string())?;
            let deadline = tokio::time::Instant::now() + Duration::from_secs(2);
            loop {
                match tokio::time::timeout_at(deadline, sock.recv_from(buf)).await {
                    Err(_) => break,
                    Ok(Err(e)) => return Err(e.to_string()),
                    Ok(Ok((n, from))) => {
                        if from != peer || n < 4 {
                            continue;
                        }
                        if buf[1] == 5 {
                            return Err("el cliente canceló la transferencia".into());
                        }
                        if buf[1] == 4 && u16::from_be_bytes([buf[2], buf[3]]) == want {
                            return Ok(());
                        }
                    }
                }
            }
        }
        Err("sin respuesta del cliente".into())
    }

    if r.blksize.is_some() || r.tsize {
        let mut o = vec![0, 6];
        if let Some(b) = r.blksize {
            o.extend_from_slice(format!("blksize\0{b}\0").as_bytes());
        }
        if r.tsize {
            o.extend_from_slice(format!("tsize\0{}\0", data.len()).as_bytes());
        }
        match exchange(sock, peer, &o, 0, &mut buf).await {
            Ok(()) => {}
            // PXE ROMs often ask for tsize, read it and abort; they then retry without it.
            Err(e) if e.contains("canceló") => return Ok(()),
            Err(e) => return Err(e),
        }
    }
    let mut block: u16 = 1;
    let mut off = 0;
    loop {
        let end = (off + blk).min(data.len());
        let mut pkt = vec![0, 3];
        pkt.extend_from_slice(&block.to_be_bytes());
        pkt.extend_from_slice(&data[off..end]);
        exchange(sock, peer, &pkt, block, &mut buf).await?;
        if end - off < blk {
            return Ok(());
        }
        off = end;
        block = block.wrapping_add(1);
    }
}

/// Handle one read request; returns the file name served, for the log.
pub async fn serve(dir: &Path, peer: SocketAddr, pkt: &[u8]) -> Result<String, String> {
    let sock = UdpSocket::bind("0.0.0.0:0")
        .await
        .map_err(|e| e.to_string())?;
    let Some(r) = parse_rrq(pkt) else {
        let _ = sock.send_to(&error(4, "only RRQ"), peer).await;
        return Err("petición TFTP no soportada".into());
    };
    if !FILES.contains(&r.file.as_str()) {
        let _ = sock.send_to(&error(1, "not found"), peer).await;
        return Err(format!("fichero no permitido: {}", r.file));
    }
    let data = match tokio::fs::read(dir.join(&r.file)).await {
        Ok(d) => d,
        Err(_) => {
            let _ = sock.send_to(&error(1, "not found"), peer).await;
            return Err(format!("falta {} en el servidor", r.file));
        }
    };
    send_all(&sock, peer, &r, &data).await.map(|_| r.file)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_rrq_with_options() {
        let r =
            parse_rrq(b"\x00\x01/ipxe.efi\x00octet\x00tsize\x000\x00blksize\x001468\x00").unwrap();
        assert_eq!(
            r,
            Rrq {
                file: "ipxe.efi".into(),
                blksize: Some(1468),
                tsize: true
            }
        );
        assert!(parse_rrq(b"\x00\x02x\x00octet\x00").is_none());
    }

    #[tokio::test]
    async fn serves_whitelisted_file_end_to_end() {
        let dir = std::env::temp_dir().join(format!("tftp-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(&dir).unwrap();
        let content: Vec<u8> = (0..1300u32).map(|i| i as u8).collect();
        std::fs::write(dir.join("undionly.kpxe"), &content).unwrap();
        let client = UdpSocket::bind("127.0.0.1:0").await.unwrap();
        let peer = client.local_addr().unwrap();
        let d2 = dir.clone();
        let server = tokio::spawn(async move {
            serve(
                &d2,
                peer,
                b"\x00\x01undionly.kpxe\x00octet\x00blksize\x001024\x00",
            )
            .await
        });
        let mut got = vec![];
        let mut buf = [0u8; 2048];
        loop {
            let (n, from) = client.recv_from(&mut buf).await.unwrap();
            match buf[1] {
                6 => {
                    client.send_to(&[0, 4, 0, 0], from).await.unwrap();
                }
                3 => {
                    got.extend_from_slice(&buf[4..n]);
                    client.send_to(&[0, 4, buf[2], buf[3]], from).await.unwrap();
                    if n - 4 < 1024 {
                        break;
                    }
                }
                _ => panic!("paquete inesperado"),
            };
        }
        assert_eq!(server.await.unwrap().unwrap(), "undionly.kpxe");
        assert_eq!(got, content);
        let bad = serve(&dir, peer, b"\x00\x01../etc/passwd\x00octet\x00").await;
        assert!(bad.is_err());
        std::fs::remove_dir_all(dir).ok();
    }
}
