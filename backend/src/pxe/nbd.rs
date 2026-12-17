//! Read-only NBD server (fixed newstyle, port 10809) exporting whole ISOs, for live systems
//! that keep reading their boot medium after the initramfs (archiso `archiso_nbd_srv=` with
//! `copytoram=n`, e.g. Omarchy's second root image). Same exception as the HTTP listener:
//! source in AMT_ALLOWED_CIDRS, PXE enabled, export name = "<image id>/<per-image key>".

use std::net::SocketAddr;

use tokio::fs::File;
use tokio::io::{AsyncRead, AsyncReadExt, AsyncSeekExt, AsyncWrite, AsyncWriteExt};

use super::{in_allowed, log};
use crate::app::AppState;

pub const PORT: u16 = 10809;

const IHAVEOPT: u64 = 0x4948_4156_454F_5054;
const REPLY_MAGIC: u64 = 0x0003_e889_0455_65a9;
const OPT_EXPORT_NAME: u32 = 1;
const OPT_ABORT: u32 = 2;
const OPT_INFO: u32 = 6;
const OPT_GO: u32 = 7;
const REP_ACK: u32 = 1;
const REP_INFO: u32 = 3;
const REP_ERR_UNSUP: u32 = 0x8000_0001;
const REP_ERR_UNKNOWN: u32 = 0x8000_0006;
const FLAGS_RO: u16 = 1 | 2; // HAS_FLAGS | READ_ONLY
const MAX_READ: u32 = 32 << 20;

pub async fn listen(st: AppState, l: tokio::net::TcpListener) {
    loop {
        let Ok((mut s, from)) = l.accept().await else {
            continue;
        };
        let st = st.clone();
        tokio::spawn(async move {
            if !(st.pxe.settings().enabled && in_allowed(&st, from.ip())) {
                return;
            }
            let _ = s.set_nodelay(true);
            let st2 = st.clone();
            let open = move |name: String| open_export(st2.clone(), name, from);
            let _ = serve(&mut s, open).await;
        });
    }
}

/// The ISO behind an export name, if the key matches.
async fn open_export(st: AppState, name: String, from: SocketAddr) -> Option<(File, u64)> {
    let (img, key) = name.rsplit_once('/')?;
    if key != st.pxe.key(img) {
        return None;
    }
    let (filename, stored): (String, String) =
        sqlx::query_as("SELECT filename, stored_name FROM media_images WHERE id = ?")
            .bind(img)
            .fetch_optional(&st.db)
            .await
            .ok()??;
    let f = File::open(st.cfg.media_path.join(stored)).await.ok()?;
    let len = f.metadata().await.ok()?.len();
    log(
        &st,
        None,
        Some(from.ip()),
        "nbd",
        &format!("{filename}: disco por red"),
    )
    .await;
    Some((f, len))
}

async fn reply<S: AsyncWrite + Unpin>(
    s: &mut S,
    opt: u32,
    typ: u32,
    data: &[u8],
) -> std::io::Result<()> {
    let mut b = Vec::with_capacity(20 + data.len());
    b.extend_from_slice(&REPLY_MAGIC.to_be_bytes());
    b.extend_from_slice(&opt.to_be_bytes());
    b.extend_from_slice(&typ.to_be_bytes());
    b.extend_from_slice(&(data.len() as u32).to_be_bytes());
    b.extend_from_slice(data);
    s.write_all(&b).await
}

/// Handshake, then serve reads until the client disconnects. Writes get EPERM.
pub async fn serve<S, F, Fut>(s: &mut S, open: F) -> std::io::Result<()>
where
    S: AsyncRead + AsyncWrite + Unpin,
    F: Fn(String) -> Fut,
    Fut: Future<Output = Option<(File, u64)>>,
{
    let mut hello = b"NBDMAGIC".to_vec();
    hello.extend_from_slice(&IHAVEOPT.to_be_bytes());
    hello.extend_from_slice(&3u16.to_be_bytes()); // FIXED_NEWSTYLE | NO_ZEROES
    s.write_all(&hello).await?;
    let no_zeroes = s.read_u32().await? & 2 != 0;
    let (mut f, len) = loop {
        if s.read_u64().await? != IHAVEOPT {
            return Ok(());
        }
        let opt = s.read_u32().await?;
        let n = s.read_u32().await?;
        if n > 4096 {
            return Ok(());
        }
        let mut data = vec![0; n as usize];
        s.read_exact(&mut data).await?;
        match opt {
            OPT_EXPORT_NAME => {
                let Some((f, len)) = open(String::from_utf8_lossy(&data).into()).await else {
                    return Ok(()); // the protocol's only answer to an unknown name
                };
                s.write_all(&len.to_be_bytes()).await?;
                s.write_all(&FLAGS_RO.to_be_bytes()).await?;
                if !no_zeroes {
                    s.write_all(&[0; 124]).await?;
                }
                break (f, len);
            }
            OPT_INFO | OPT_GO => {
                let nl = data
                    .get(..4)
                    .map(|b| u32::from_be_bytes(b.try_into().unwrap()) as usize);
                let name = nl.and_then(|nl| data.get(4..4 + nl));
                let found = match name {
                    Some(name) => open(String::from_utf8_lossy(name).into()).await,
                    None => None,
                };
                let Some((f, len)) = found else {
                    reply(s, opt, REP_ERR_UNKNOWN, &[]).await?;
                    continue;
                };
                let mut info = 0u16.to_be_bytes().to_vec(); // NBD_INFO_EXPORT
                info.extend_from_slice(&len.to_be_bytes());
                info.extend_from_slice(&FLAGS_RO.to_be_bytes());
                reply(s, opt, REP_INFO, &info).await?;
                reply(s, opt, REP_ACK, &[]).await?;
                if opt == OPT_GO {
                    break (f, len);
                }
            }
            OPT_ABORT => {
                let _ = reply(s, opt, REP_ACK, &[]).await;
                return Ok(());
            }
            _ => reply(s, opt, REP_ERR_UNSUP, &[]).await?,
        }
    };
    let mut buf = Vec::new();
    loop {
        if s.read_u32().await? != 0x2560_9513 {
            return Ok(());
        }
        let _flags = s.read_u16().await?;
        let typ = s.read_u16().await?;
        let handle = s.read_u64().await?;
        let off = s.read_u64().await?;
        let n = s.read_u32().await?;
        let err = match typ {
            0 if n <= MAX_READ && off.checked_add(n as u64).is_some_and(|e| e <= len) => {
                buf.resize(n as usize, 0);
                f.seek(std::io::SeekFrom::Start(off)).await?;
                f.read_exact(&mut buf).await?;
                0
            }
            1 => {
                // Swallow the payload so the stream stays in sync, then refuse.
                tokio::io::copy(&mut (&mut *s).take(n as u64), &mut tokio::io::sink()).await?;
                1 // EPERM
            }
            2 => return Ok(()),
            _ => 22, // EINVAL
        };
        let mut h = Vec::with_capacity(16);
        h.extend_from_slice(&0x6744_6698u32.to_be_bytes());
        h.extend_from_slice(&(err as u32).to_be_bytes());
        h.extend_from_slice(&handle.to_be_bytes());
        s.write_all(&h).await?;
        if err == 0 && typ == 0 {
            s.write_all(&buf).await?;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn go_read_and_refuse_write() {
        let p = std::env::temp_dir().join(format!("nbdtest-{}", std::process::id()));
        std::fs::write(&p, (0..=255u8).cycle().take(4096).collect::<Vec<_>>()).unwrap();
        let (mut c, mut sv) = tokio::io::duplex(1 << 16);
        let p2 = p.clone();
        let server = tokio::spawn(async move {
            serve(&mut sv, |name| {
                let p = p2.clone();
                async move {
                    (name == "img/key").then_some(())?;
                    Some((File::open(p).await.ok()?, 4096))
                }
            })
            .await
        });
        let mut h = [0u8; 18];
        c.read_exact(&mut h).await.unwrap();
        assert_eq!(&h[..8], b"NBDMAGIC");
        c.write_u32(3).await.unwrap();
        // Unknown name, then the right one.
        for (name, want) in [("img/bad", REP_ERR_UNKNOWN), ("img/key", REP_INFO)] {
            c.write_u64(IHAVEOPT).await.unwrap();
            c.write_u32(OPT_GO).await.unwrap();
            c.write_u32(4 + name.len() as u32 + 2).await.unwrap();
            c.write_u32(name.len() as u32).await.unwrap();
            c.write_all(name.as_bytes()).await.unwrap();
            c.write_u16(0).await.unwrap();
            assert_eq!(c.read_u64().await.unwrap(), REPLY_MAGIC);
            assert_eq!(c.read_u32().await.unwrap(), OPT_GO);
            assert_eq!(c.read_u32().await.unwrap(), want);
            let n = c.read_u32().await.unwrap();
            let mut d = vec![0; n as usize];
            c.read_exact(&mut d).await.unwrap();
            if want == REP_INFO {
                assert_eq!(&d[2..10], &4096u64.to_be_bytes());
                let mut ack = [0u8; 20];
                c.read_exact(&mut ack).await.unwrap();
                assert_eq!(u32::from_be_bytes(ack[12..16].try_into().unwrap()), REP_ACK);
            }
        }
        let req = |typ: u16, off: u64, n: u32| {
            let mut r = 0x2560_9513u32.to_be_bytes().to_vec();
            r.extend_from_slice(&0u16.to_be_bytes());
            r.extend_from_slice(&typ.to_be_bytes());
            r.extend_from_slice(&7u64.to_be_bytes());
            r.extend_from_slice(&off.to_be_bytes());
            r.extend_from_slice(&n.to_be_bytes());
            r
        };
        c.write_all(&req(0, 256 + 10, 4)).await.unwrap();
        let mut r = [0u8; 20];
        c.read_exact(&mut r).await.unwrap();
        assert_eq!(&r[4..8], &[0, 0, 0, 0]);
        assert_eq!(&r[16..], &[10, 11, 12, 13]);
        let mut w = req(1, 0, 3);
        w.extend_from_slice(b"abc");
        c.write_all(&w).await.unwrap();
        let mut r = [0u8; 16];
        c.read_exact(&mut r).await.unwrap();
        assert_eq!(&r[4..8], &1u32.to_be_bytes());
        c.write_all(&req(0, 4090, 10)).await.unwrap(); // past the end
        c.read_exact(&mut r).await.unwrap();
        assert_eq!(&r[4..8], &22u32.to_be_bytes());
        c.write_all(&req(2, 0, 0)).await.unwrap();
        server.await.unwrap().unwrap();
        std::fs::remove_file(p).unwrap();
    }
}
