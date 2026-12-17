//! Storage redirection (IDE-R wire protocol; exposed to the host as USB-R on AMT 11+).
//!
//! The backend emulates a read-only ATAPI CD-ROM (ISO) or removable disk (IMG) and answers the
//! SCSI commands the firmware forwards, reading blocks from a local image. Ported from the logic
//! of MeshCentral's amt-ider (Apache-2.0); fixed there: READ CAPACITY for CD checked the floppy.

use std::net::SocketAddr;
use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use tokio::io::{AsyncReadExt, AsyncSeekExt, AsyncWriteExt};
use tokio_util::sync::CancellationToken;

use super::protocol::{self, RedirError, RedirProtocol};

const DEV_FLOPPY: u8 = 0xA0;
const DEV_CD: u8 = 0xB0;

#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum StartMode {
    /// Device appears on next reboot.
    Reboot,
    Graceful,
    /// Hot-plug now.
    Now,
}

impl StartMode {
    fn toggle(self) -> u32 {
        match self {
            StartMode::Reboot => 0x01 + 0x08,
            StartMode::Graceful => 0x01 + 0x10,
            StartMode::Now => 0x01 + 0x18,
        }
    }
}

#[derive(Debug, Default)]
pub struct IderStats {
    pub bytes_sent: AtomicU64,
    pub reads: AtomicU64,
    /// Set once the firmware reports the redirected device as enabled (REGS_STATUS).
    pub status: Mutex<IderStatus>,
}

#[derive(Debug, Clone, Default, serde::Serialize)]
pub struct IderStatus {
    /// Session established with AMT (firmware allowed storage redirection).
    pub established: bool,
    /// Firmware reported the virtual device enabled.
    pub device_enabled: bool,
    /// The host has sent SCSI commands (it sees the device).
    pub host_accessing: bool,
    pub firmware: Option<String>,
    pub last_error: Option<String>,
}

pub struct MediaSpec {
    pub path: PathBuf,
    pub size: u64,
    pub cdrom: bool,
}

struct State {
    file: tokio::fs::File,
    size: u64,
    cdrom: bool,
    out_seq: u32,
    in_seq: u32,
    readbfr: usize,
    ready: bool,
}

impl State {
    fn has(&self, dev: u8) -> bool {
        (dev == DEV_CD) == self.cdrom
    }
    fn block(&self) -> u64 {
        if self.cdrom { 2048 } else { 512 }
    }
}

async fn send(
    w: &mut protocol::WriteHalf,
    st: &mut State,
    cmd: u8,
    data: &[u8],
    completed: bool,
    dma: bool,
) -> Result<(), RedirError> {
    let mut attr = if cmd > 50 && completed { 2 } else { 0 };
    if dma {
        attr += 1;
    }
    let mut m = Vec::with_capacity(8 + data.len());
    m.extend_from_slice(&[cmd, 0, 0, attr]);
    m.extend_from_slice(&st.out_seq.to_le_bytes());
    st.out_seq = st.out_seq.wrapping_add(1);
    m.extend_from_slice(data);
    tokio::time::timeout(Duration::from_secs(30), w.write_all(&m))
        .await
        .map_err(|_| RedirError::Timeout)?
        .map_err(|_| RedirError::Closed)
}

/// Ends a SCSI command: "good" status when `sense` is 0, otherwise CHECK CONDITION with the
/// sense key/ASC/ASCQ. MeshCentral's port sends "good" for some not-ready cases (its flag is
/// inverted); the HP BIOS then believes a floppy is present and hangs before probing the CD.
async fn end_response(
    w: &mut protocol::WriteHalf,
    st: &mut State,
    sense: u8,
    dev: u8,
    asc: u8,
    asq: u8,
) -> Result<(), RedirError> {
    let d: [u8; 23] = if sense == 0 {
        [
            0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0xc5, 0, 3, 0, 0, 0, dev, 0x50, 0, 0, 0,
        ]
    } else {
        [
            0,
            0,
            0,
            0,
            0,
            0,
            0,
            0,
            0,
            0,
            0,
            0,
            0x87,
            sense << 4,
            3,
            0,
            0,
            0,
            dev,
            0x51,
            sense,
            asc,
            asq,
        ]
    };
    send(w, st, 0x51, &d, true, false).await
}

async fn data_to_host(
    w: &mut protocol::WriteHalf,
    st: &mut State,
    dev: u8,
    completed: bool,
    data: &[u8],
    dma: bool,
) -> Result<(), RedirError> {
    let l = data.len();
    let dl = if dma { 0 } else { l };
    let mut h = vec![
        0,
        (l & 0xff) as u8,
        (l >> 8) as u8,
        0,
        if dma { 0xb4 } else { 0xb5 },
        0,
        2,
        0,
        (dl & 0xff) as u8,
        (dl >> 8) as u8,
        dev,
        0x58,
    ];
    if completed {
        h.extend_from_slice(&[0x85, 0, 3, 0, 0, 0, dev, 0x50, 0, 0, 0, 0, 0, 0]);
    } else {
        h.extend_from_slice(&[0; 14]);
    }
    h.extend_from_slice(data);
    send(w, st, 0x54, &h, completed, dma).await
}

const MODE_3F_CD: &[u8] = &[
    0x00, 0x28, 0x01, 0x80, 0x00, 0x00, 0x00, 0x00, 0x01, 0x06, 0x00, 0xff, 0x00, 0x00, 0x00, 0x00,
    0x2a, 0x18, 0x00, 0x00, 0x00, 0x00, 0x02, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x80, 0x00, 0x00,
    0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00,
];
const MODE_CD_1A: &[u8] = &[
    0x00, 0x12, 0x01, 0x80, 0x00, 0x00, 0x00, 0x00, 0x1A, 0x0A, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00,
    0x00, 0x00, 0x00, 0x00,
];
const MODE_CD_1D: &[u8] = &[
    0x00, 0x12, 0x01, 0x80, 0x00, 0x00, 0x00, 0x00, 0x1D, 0x0A, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00,
    0x00, 0x00, 0x00, 0x00,
];
const MODE_CD_2A: &[u8] = &[
    0x00, 0x20, 0x01, 0x80, 0x00, 0x00, 0x00, 0x00, 0x2a, 0x18, 0x00, 0x00, 0x00, 0x00, 0x20, 0x00,
    0x00, 0x00, 0x00, 0x00, 0x00, 0x80, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00,
    0x00, 0x00,
];
const MODE_CD_ERR: &[u8] = &[
    0x00, 0x0E, 0x01, 0x80, 0x00, 0x00, 0x00, 0x00, 0x01, 0x06, 0x00, 0xFF, 0x00, 0x00, 0x00, 0x00,
];
const MODE_FLOPPY_ERR: &[u8] = &[
    0x00, 0x12, 0x24, 0x80, 0x00, 0x00, 0x00, 0x00, 0x01, 0x0A, 0x00, 0x01, 0x00, 0x00, 0x00, 0x00,
    0x02, 0x00, 0x00, 0x00,
];
const MODE_LS120_ERR: &[u8] = &[
    0x00, 0x12, 0x31, 0x80, 0x00, 0x00, 0x00, 0x00, 0x01, 0x0A, 0x00, 0x01, 0x00, 0x00, 0x00, 0x00,
    0x02, 0x00, 0x00, 0x00,
];
const MODE_FLOPPY_5: &[u8] = &[
    0x00, 0x26, 0x24, 0x80, 0x00, 0x00, 0x00, 0x00, 0x05, 0x1E, 0x04, 0xB0, 0x02, 0x12, 0x02, 0x00,
    0x00, 0x50, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x28, 0x00, 0x00, 0x00,
    0x00, 0x00, 0x00, 0x00, 0x02, 0xD0, 0x00, 0x00,
];
const MODE_LS120_5: &[u8] = &[
    0x00, 0x26, 0x31, 0x80, 0x00, 0x00, 0x00, 0x00, 0x05, 0x1E, 0x10, 0xA9, 0x08, 0x20, 0x02, 0x00,
    0x03, 0xC3, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x28, 0x00, 0x00, 0x00,
    0x00, 0x00, 0x00, 0x00, 0x02, 0xD0, 0x00, 0x00,
];
const MODE_3F_FLOPPY: &[u8] = &[
    0x00, 0x5c, 0x24, 0x80, 0x00, 0x00, 0x00, 0x00, 0x01, 0x0a, 0x00, 0x01, 0x00, 0x00, 0x00, 0x00,
    0x02, 0x00, 0x00, 0x00, 0x03, 0x16, 0x00, 0xa0, 0x00, 0x00, 0x00, 0x00, 0x00, 0x12, 0x02, 0x00,
    0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0xa0, 0x00, 0x00, 0x00, 0x05, 0x1e, 0x04, 0xb0, 0x02, 0x12,
    0x02, 0x00, 0x00, 0x50, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x28, 0x00,
    0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x02, 0xd0, 0x00, 0x00, 0x08, 0x0a, 0x00, 0x00, 0x00, 0x00,
    0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x0b, 0x06, 0x00, 0x00, 0x00, 0x11, 0x24, 0x31,
];
const MODE_3F_LS120: &[u8] = &[
    0x00, 0x5c, 0x24, 0x80, 0x00, 0x00, 0x00, 0x00, 0x01, 0x0a, 0x00, 0x01, 0x00, 0x00, 0x00, 0x00,
    0x02, 0x00, 0x00, 0x00, 0x03, 0x16, 0x00, 0xa0, 0x00, 0x00, 0x00, 0x00, 0x00, 0x12, 0x02, 0x00,
    0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0xa0, 0x00, 0x00, 0x00, 0x05, 0x1E, 0x10, 0xA9, 0x08, 0x20,
    0x02, 0x00, 0x03, 0xC3, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x28, 0x00,
    0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x02, 0xD0, 0x00, 0x00, 0x08, 0x0a, 0x00, 0x00, 0x00, 0x00,
    0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x0b, 0x06, 0x00, 0x00, 0x00, 0x11, 0x24, 0x31,
];

/// GET CONFIGURATION feature descriptors for a read-only CD-ROM.
fn get_configuration(sendall: bool, first: u16, buflen: usize) -> Vec<u8> {
    let feats: &[(u16, &[u8])] = &[
        (0x1, &[0x00, 0x01, 0x03, 0x04, 0x00, 0x00, 0x00, 0x02]),
        (0x2, &[0x00, 0x02, 0x03, 0x04, 0x00, 0x00, 0x00, 0x00]),
        (0x3, &[0x00, 0x03, 0x03, 0x04, 0x29, 0x00, 0x00, 0x02]),
        (
            0x10,
            &[
                0x00, 0x10, 0x01, 0x08, 0x00, 0x00, 0x08, 0x00, 0x00, 0x01, 0x00, 0x00,
            ],
        ),
        (0x1E, &[0x00, 0x1E, 0x03, 0x00]),
        (0x100, &[0x01, 0x00, 0x03, 0x00]),
        (0x105, &[0x01, 0x05, 0x03, 0x00]),
    ];
    let mut r = 0x0008u32.to_be_bytes().to_vec();
    if first == 0 {
        r.extend_from_slice(&[0x00, 0x00, 0x03, 0x04, 0x00, 0x08, 0x01, 0x00]);
    }
    for (code, d) in feats {
        if first == *code || (sendall && first < *code) {
            r.extend_from_slice(d);
        }
    }
    let mut out = (r.len() as u32).to_be_bytes().to_vec();
    out.extend_from_slice(&r);
    out.truncate(buflen);
    out
}

async fn read_media(
    w: &mut protocol::WriteHalf,
    st: &mut State,
    stats: &IderStats,
    dev: u8,
    lba: u64,
    blocks: u64,
    dma: bool,
) -> Result<(), RedirError> {
    let total_blocks = st.size / st.block();
    if lba + blocks > total_blocks {
        return end_response(w, st, 0x05, dev, 0x21, 0x00).await;
    }
    if blocks == 0 {
        return end_response(w, st, 0x00, dev, 0x00, 0x00).await;
    }
    let mut off = lba * st.block();
    let mut remaining = (blocks * st.block()) as usize;
    st.file
        .seek(std::io::SeekFrom::Start(off))
        .await
        .map_err(|e| RedirError::Protocol(format!("lectura de imagen: {e}")))?;
    let mut buf = vec![0u8; st.readbfr];
    while remaining > 0 {
        let n = remaining.min(st.readbfr);
        st.file
            .read_exact(&mut buf[..n])
            .await
            .map_err(|e| RedirError::Protocol(format!("lectura de imagen: {e}")))?;
        remaining -= n;
        off += n as u64;
        data_to_host(w, st, dev, remaining == 0, &buf[..n], dma).await?;
        stats.bytes_sent.fetch_add(n as u64, Ordering::Relaxed);
    }
    stats.reads.fetch_add(1, Ordering::Relaxed);
    let _ = off;
    Ok(())
}

async fn handle_scsi(
    w: &mut protocol::WriteHalf,
    st: &mut State,
    stats: &IderStats,
    dev: u8,
    cdb: &[u8],
    feature: u8,
    dev_flags: u8,
) -> Result<(), RedirError> {
    let dma = feature & 1 == 1;
    let be16 = |i: usize| u16::from_be_bytes([cdb[i], cdb[i + 1]]) as usize;
    let be32 = |i: usize| u32::from_be_bytes([cdb[i], cdb[i + 1], cdb[i + 2], cdb[i + 3]]) as u64;
    stats.status.lock().unwrap().host_accessing = true;
    match cdb[0] {
        0x00 => {
            // TEST UNIT READY
            if !st.has(dev) {
                return end_response(w, st, 0x02, dev, 0x3a, 0x00).await;
            }
            if !st.ready {
                st.ready = true;
                return end_response(w, st, 0x06, dev, 0x28, 0x00).await; // medium changed -> ready
            }
            end_response(w, st, 0x00, dev, 0x00, 0x00).await
        }
        0x08 => {
            let lba = (((cdb[1] & 0x1f) as u64) << 16) | ((cdb[2] as u64) << 8) | cdb[3] as u64;
            let len = if cdb[4] == 0 { 256 } else { cdb[4] as u64 };
            read_media(w, st, stats, dev, lba, len, dma).await
        }
        0x0a | 0x2a | 0x2e => end_response(w, st, 0x02, dev, 0x3a, 0x00).await, // read-only media
        0x1a => {
            // MODE SENSE(6)
            if cdb[2] == 0x3f && cdb[3] == 0 {
                if !st.has(dev) {
                    return end_response(w, st, 0x02, dev, 0x3a, 0x00).await;
                }
                let a = if dev == DEV_CD { 0x05 } else { 0x00 };
                return data_to_host(w, st, dev, true, &[0, a, 0x80, 0], dma).await;
            }
            end_response(w, st, 0x05, dev, 0x24, 0x00).await
        }
        0x1b => end_response(w, st, 0, dev, 0, 0).await, // START/STOP (eject)
        0x1e => {
            if !st.has(dev) {
                return end_response(w, st, 0x02, dev, 0x3a, 0x00).await;
            }
            end_response(w, st, 0x00, dev, 0x00, 0x00).await
        }
        0x23 => {
            // READ FORMAT CAPACITIES
            if !st.has(dev) || st.size == 0 {
                return end_response(w, st, 0x05, dev, 0x24, 0x00).await;
            }
            let mut d = 8u32.to_be_bytes().to_vec();
            d.extend_from_slice(&[0x00, 0x00, 0x0b, 0x40, 0x02, 0x00, 0x02, 0x00]);
            data_to_host(w, st, dev, true, &d, dma).await
        }
        0x25 => {
            // READ CAPACITY: last LBA + block size
            if !st.has(dev) || st.size == 0 {
                return end_response(w, st, 0x02, dev, 0x3a, 0x00).await;
            }
            let last = (st.size / st.block()).saturating_sub(1) as u32;
            let mut d = last.to_be_bytes().to_vec();
            d.extend_from_slice(&[0, 0, if dev == DEV_CD { 0x08 } else { 0x02 }, 0]);
            data_to_host(w, st, dev_flags, true, &d, dma).await
        }
        0x28 => read_media(w, st, stats, dev, be32(2), be16(7) as u64, dma).await,
        0x43 => {
            // READ TOC
            if dev != DEV_CD {
                return end_response(w, st, 0x05, dev, 0x20, 0x00).await;
            }
            let msf = cdb[1] & 0x02 != 0;
            let mut format = cdb[2] & 0x07;
            if format == 0 {
                format = cdb[9] >> 6;
            }
            let d: &[u8] = match (format, msf) {
                (1, _) => &[
                    0x00, 0x0a, 0x01, 0x01, 0x00, 0x14, 0x01, 0x00, 0x00, 0x00, 0x00, 0x00,
                ],
                (0, true) => &[
                    0x00, 0x12, 0x01, 0x01, 0x00, 0x14, 0x01, 0x00, 0x00, 0x00, 0x02, 0x00, 0x00,
                    0x14, 0xaa, 0x00, 0x00, 0x00, 0x34, 0x13,
                ],
                (0, false) => &[
                    0x00, 0x12, 0x01, 0x01, 0x00, 0x14, 0x01, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00,
                    0x14, 0xaa, 0x00, 0x00, 0x00, 0x00, 0x00,
                ],
                _ => return end_response(w, st, 0x05, dev, 0x24, 0x00).await,
            };
            data_to_host(w, st, dev, true, d, dma).await
        }
        0x46 => {
            let buflen = be16(7);
            if buflen == 0 {
                let mut d = 0x3cu32.to_be_bytes().to_vec();
                d.extend_from_slice(&8u32.to_be_bytes());
                return data_to_host(w, st, dev, true, &d, dma).await;
            }
            let d = get_configuration(cdb[1] != 2, be16(2) as u16, buflen);
            data_to_host(w, st, dev, true, &d, dma).await
        }
        0x4a => {
            // GET EVENT STATUS NOTIFICATION
            if cdb[1] != 0x01 && cdb[4] != 0x10 {
                return end_response(w, st, 0x05, dev, 0x26, 0x01).await;
            }
            let present = if st.has(dev) { 0x02 } else { 0x00 };
            data_to_host(w, st, dev, true, &[0x00, present, 0x80, 0x00], dma).await
        }
        0x4c => {
            let mut d = vec![0u8; 12];
            d.extend_from_slice(&[
                0x87, 0x50, 0x03, 0x00, 0x00, 0x00, 0xb0, 0x51, 0x05, 0x20, 0x00,
            ]);
            send(w, st, 0x51, &d, true, false).await
        }
        0x51 | 0x55 => end_response(w, st, 0x05, dev, 0x20, 0x00).await,
        0x5a => {
            // MODE SENSE(10)
            let buflen = be16(7);
            if buflen == 0 {
                let mut d = 0x3cu32.to_be_bytes().to_vec();
                d.extend_from_slice(&8u32.to_be_bytes());
                return data_to_host(w, st, dev, true, &d, dma).await;
            }
            if !st.has(dev) {
                return end_response(w, st, 0x02, dev, 0x3a, 0x00).await;
            }
            let sectors = st.size / st.block();
            let small = sectors <= 0xb40;
            let page: Option<&[u8]> = match (cdb[2] & 0x3f, dev == DEV_CD) {
                (0x01, true) => Some(MODE_CD_ERR),
                (0x01, false) => Some(if small {
                    MODE_FLOPPY_ERR
                } else {
                    MODE_LS120_ERR
                }),
                (0x05, false) => Some(if small { MODE_FLOPPY_5 } else { MODE_LS120_5 }),
                (0x3f, true) => Some(MODE_3F_CD),
                (0x3f, false) => Some(if small { MODE_3F_FLOPPY } else { MODE_3F_LS120 }),
                (0x1a, true) => Some(MODE_CD_1A),
                (0x1d, true) => Some(MODE_CD_1D),
                (0x2a, true) => Some(MODE_CD_2A),
                _ => None,
            };
            match page {
                Some(p) => data_to_host(w, st, dev, true, p, dma).await,
                None => end_response(w, st, 0x05, dev, 0x20, 0x00).await,
            }
        }
        _ => end_response(w, st, 0x05, dev, 0x20, 0x00).await,
    }
}

/// Run a storage redirection session until cancelled or the firmware closes it.
pub async fn run(
    addr: SocketAddr,
    tls: bool,
    user: &str,
    pass: &str,
    media: MediaSpec,
    start: StartMode,
    connect_timeout: Duration,
    stats: Arc<IderStats>,
    cancel: CancellationToken,
) -> Result<String, RedirError> {
    let file = tokio::fs::File::open(&media.path)
        .await
        .map_err(|e| RedirError::Protocol(format!("no se pudo abrir la imagen: {e}")))?;
    let conn =
        protocol::connect(addr, tls, user, pass, RedirProtocol::Ider, connect_timeout).await?;
    let (mut rd, mut w) = tokio::io::split(conn.stream);
    let mut buf = conn.buf;
    let mut st = State {
        file,
        size: media.size,
        cdrom: media.cdrom,
        out_seq: 0,
        in_seq: 0,
        readbfr: 8192,
        ready: false,
    };

    // OPEN_SESSION: rx_timeout 30000, tx_timeout 0, heartbeat 20000, version 1.
    let mut open = Vec::new();
    open.extend_from_slice(&30000u16.to_le_bytes());
    open.extend_from_slice(&0u16.to_le_bytes());
    open.extend_from_slice(&20000u16.to_le_bytes());
    open.extend_from_slice(&1u32.to_le_bytes());
    send(&mut w, &mut st, 0x40, &open, false, false).await?;

    let mut rbuf = vec![0u8; 16 * 1024];
    // AMT closes an idle session (~60 s) unless we heartbeat within the interval we announced.
    let mut heartbeat = tokio::time::interval(Duration::from_secs(10));
    loop {
        // Process every complete message in the buffer.
        loop {
            if buf.len() < 8 {
                break;
            }
            let need = match buf[0] {
                0x41 => {
                    if buf.len() < 30 {
                        break;
                    }
                    30 + buf[29] as usize
                }
                0x43 | 0x44 | 0x45 | 0x4B => 8,
                0x46 => 9,
                0x49 => 13,
                0x4A => 11,
                0x50 => 28,
                0x53 => {
                    if buf.len() < 14 {
                        break;
                    }
                    14 + u16::from_le_bytes([buf[9], buf[10]]) as usize
                }
                c => {
                    return Err(RedirError::Protocol(format!(
                        "comando IDER desconocido {c:#04x}"
                    )));
                }
            };
            if buf.len() < need {
                break;
            }
            let m: Vec<u8> = buf.drain(..need).collect();
            let seq = u32::from_le_bytes([m[4], m[5], m[6], m[7]]);
            if seq != st.in_seq {
                return Err(RedirError::Protocol(format!(
                    "IDER fuera de secuencia ({seq} != {})",
                    st.in_seq
                )));
            }
            st.in_seq = st.in_seq.wrapping_add(1);
            match m[0] {
                0x41 => {
                    let readbfr = u16::from_le_bytes([m[16], m[17]]) as usize;
                    if m[21] != 0 || readbfr == 0 || readbfr > 8192 {
                        return Err(RedirError::Protocol(
                            "parámetros de sesión IDER no soportados".into(),
                        ));
                    }
                    st.readbfr = readbfr;
                    {
                        let mut s = stats.status.lock().unwrap();
                        s.established = true;
                        s.firmware = Some(format!("IDER {}.{} fw {}.{}", m[8], m[9], m[10], m[11]));
                    }
                    let mut d = vec![3u8];
                    d.extend_from_slice(&start.toggle().to_le_bytes());
                    send(&mut w, &mut st, 0x48, &d, false, false).await?;
                }
                0x43 => return Ok("AMT cerró la sesión de almacenamiento".into()),
                0x44 => send(&mut w, &mut st, 0x45, &[], false, false).await?,
                0x46 => {
                    st.ready = false;
                    send(&mut w, &mut st, 0x47, &[], false, false).await?; // ResetOccurredResponse
                }
                0x49 => {
                    let value = u32::from_le_bytes([m[9], m[10], m[11], m[12]]);
                    match m[8] {
                        1 if value & 1 != 0 => {
                            let mut d = vec![3u8];
                            d.extend_from_slice(&start.toggle().to_le_bytes());
                            send(&mut w, &mut st, 0x48, &d, false, false).await?;
                        }
                        2 => stats.status.lock().unwrap().device_enabled = value & 2 != 0,
                        3 => {
                            if value != 1 {
                                stats.status.lock().unwrap().last_error = Some(
                                    "el firmware rechazó habilitar el dispositivo virtual".into(),
                                );
                            } else {
                                stats.status.lock().unwrap().device_enabled = true;
                            }
                        }
                        _ => {}
                    }
                }
                0x4A => {
                    stats.status.lock().unwrap().last_error =
                        Some(format!("AMT informó error IDER {:#04x}", m[8]))
                }
                0x50 => {
                    let dev = if m[14] & 0x10 != 0 {
                        DEV_CD
                    } else {
                        DEV_FLOPPY
                    };
                    handle_scsi(&mut w, &mut st, &stats, dev, &m[16..28], m[9], m[14]).await?;
                }
                0x53 => {
                    // Writes are refused: read-only media.
                    send(
                        &mut w,
                        &mut st,
                        0x51,
                        &[
                            0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0x87, 0x70, 0x03, 0, 0, 0, 0xa0,
                            0x51, 0x07, 0x27, 0x00,
                        ],
                        true,
                        false,
                    )
                    .await?;
                }
                _ => {} // heartbeat / pong
            }
        }
        tokio::select! {
            _ = cancel.cancelled() => {
                let _ = send(&mut w, &mut st, 0x42, &[], false, false).await; // CLOSE
                return Ok("desmontado".into());
            }
            _ = heartbeat.tick() => send(&mut w, &mut st, 0x4B, &[], false, false).await?,
            r = tokio::time::timeout(Duration::from_secs(90), rd.read(&mut rbuf)) => {
                match r {
                    Err(_) => return Err(RedirError::Timeout),
                    Ok(Ok(0)) | Ok(Err(_)) => return Err(RedirError::Closed),
                    Ok(Ok(n)) => buf.extend_from_slice(&rbuf[..n]),
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn get_configuration_truncates_and_sizes() {
        let full = super::get_configuration(true, 0, 1000);
        assert_eq!(
            u32::from_be_bytes(full[..4].try_into().unwrap()) as usize,
            full.len() - 4
        );
        assert_eq!(super::get_configuration(true, 0, 10).len(), 10);
    }
}
