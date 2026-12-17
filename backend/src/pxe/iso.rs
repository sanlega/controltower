//! Minimal read-only ISO 9660 reader: enough to list directories and locate files by path so
//! the PXE HTTP server can serve kernels, initrds and root images straight from an uploaded ISO.
//! Names come from Rock Ridge (NM) when present, else Joliet, else the plain ISO name.

use std::fs::File;
use std::io::{Read, Seek, SeekFrom};
use std::path::{Path, PathBuf};

const SECTOR: u64 = 2048;

#[derive(Debug, Clone)]
pub struct Entry {
    pub name: String,
    pub dir: bool,
    /// (byte offset in the ISO, length) of each extent; files over 4 GiB use several.
    pub extents: Vec<(u64, u64)>,
}

impl Entry {
    pub fn size(&self) -> u64 {
        self.extents.iter().map(|e| e.1).sum()
    }
}

#[derive(Clone, Copy, PartialEq)]
enum Names {
    RockRidge(usize),
    Joliet,
    Plain,
}

pub struct Iso {
    path: PathBuf,
    root: Entry,
    names: Names,
}

fn le32(b: &[u8], i: usize) -> u32 {
    u32::from_le_bytes([b[i], b[i + 1], b[i + 2], b[i + 3]])
}

fn read_at(f: &mut File, off: u64, len: usize) -> std::io::Result<Vec<u8>> {
    let mut v = vec![0u8; len];
    f.seek(SeekFrom::Start(off))?;
    f.read_exact(&mut v)?;
    Ok(v)
}

/// One directory record: (name bytes, system-use area, flags, lba, size).
struct Rec<'a> {
    name: &'a [u8],
    su: &'a [u8],
    flags: u8,
    lba: u32,
    size: u32,
}

fn records(data: &[u8]) -> Vec<Rec<'_>> {
    let mut out = Vec::new();
    let mut i = 0;
    while i < data.len() {
        let len = data[i] as usize;
        if len == 0 {
            // Records never cross a sector: skip the padding to the next one.
            i = (i / SECTOR as usize + 1) * SECTOR as usize;
            continue;
        }
        if i + len > data.len() || len < 34 {
            break;
        }
        let r = &data[i..i + len];
        let nl = r[32] as usize;
        if 33 + nl > len {
            break;
        }
        let su_start = 33 + nl + (1 - nl % 2);
        out.push(Rec {
            name: &r[33..33 + nl],
            su: if su_start < len { &r[su_start..] } else { &[] },
            flags: r[25],
            lba: le32(r, 2),
            size: le32(r, 10),
        });
        i += len;
    }
    out
}

/// Rock Ridge alternate name (NM entries, possibly split with the CONTINUE flag).
fn rr_name(su: &[u8], skip: usize) -> Option<String> {
    let mut i = skip;
    let mut name: Option<Vec<u8>> = None;
    while i + 4 <= su.len() {
        let len = su[i + 2] as usize;
        if len < 4 || i + len > su.len() {
            break;
        }
        if &su[i..i + 2] == b"NM" && len >= 5 {
            let flags = su[i + 4];
            if flags & 0x06 == 0 {
                name.get_or_insert_with(Vec::new)
                    .extend_from_slice(&su[i + 5..i + len]);
            }
        }
        if &su[i..i + 2] == b"ST" {
            break;
        }
        i += len;
    }
    name.map(|n| String::from_utf8_lossy(&n).into_owned())
}

fn has_sp(su: &[u8]) -> Option<usize> {
    (su.len() >= 7 && &su[0..2] == b"SP" && su[4] == 0xBE && su[5] == 0xEF).then(|| su[6] as usize)
}

fn plain_name(n: &[u8]) -> String {
    let s = String::from_utf8_lossy(n);
    let s = s.split(';').next().unwrap_or("");
    s.strip_suffix('.').unwrap_or(s).to_string()
}

fn joliet_name(n: &[u8]) -> String {
    let u: Vec<u16> = n
        .as_chunks::<2>()
        .0
        .iter()
        .map(|c| u16::from_be_bytes(*c))
        .collect();
    let s = String::from_utf16_lossy(&u);
    s.split(';').next().unwrap_or("").to_string()
}

impl Iso {
    pub fn open(path: &Path) -> std::io::Result<Iso> {
        let bad = |m: &str| std::io::Error::new(std::io::ErrorKind::InvalidData, m.to_string());
        let mut f = File::open(path)?;
        let mut pvd_root = None;
        let mut joliet_root = None;
        for s in 16..64u64 {
            let d = read_at(&mut f, s * SECTOR, SECTOR as usize)?;
            if &d[1..6] != b"CD001" {
                return Err(bad("no es una imagen ISO 9660"));
            }
            let root = || -> (u64, u64) { (le32(&d, 156 + 2) as u64, le32(&d, 156 + 10) as u64) };
            match d[0] {
                1 => pvd_root = Some(root()),
                2 if d[88] == 0x25 && d[89] == 0x2F && matches!(d[90], 0x40 | 0x43 | 0x45) => {
                    joliet_root = Some(root())
                }
                255 => break,
                _ => {}
            }
        }
        let (lba, size) = pvd_root.ok_or_else(|| bad("ISO sin descriptor primario"))?;
        // Rock Ridge is announced by an SP entry in the root's "." record.
        let first = read_at(&mut f, lba * SECTOR, (size as usize).min(SECTOR as usize))?;
        let rr = records(&first).first().and_then(|r| has_sp(r.su));
        let (names, (lba, size)) = match (rr, joliet_root) {
            (Some(skip), _) => (Names::RockRidge(skip), (lba, size)),
            (None, Some(j)) => (Names::Joliet, j),
            _ => (Names::Plain, (lba, size)),
        };
        Ok(Iso {
            path: path.to_path_buf(),
            root: Entry {
                name: String::new(),
                dir: true,
                extents: vec![(lba * SECTOR, size)],
            },
            names,
        })
    }

    pub fn list(&self, dir: &Entry) -> std::io::Result<Vec<Entry>> {
        let mut f = File::open(&self.path)?;
        let (off, len) = dir.extents[0];
        let data = read_at(&mut f, off, len as usize)?;
        let mut out: Vec<Entry> = Vec::new();
        let mut continuing = false;
        for r in records(&data) {
            if r.name == [0] || r.name == [1] {
                continue;
            }
            let name = match self.names {
                Names::RockRidge(skip) => rr_name(r.su, skip).unwrap_or_else(|| plain_name(r.name)),
                Names::Joliet => joliet_name(r.name),
                Names::Plain => plain_name(r.name),
            };
            let ext = (r.lba as u64 * SECTOR, r.size as u64);
            // Multi-extent files: records with flag 0x80 continue into the next one.
            if continuing && let Some(last) = out.last_mut() {
                last.extents.push(ext);
            } else {
                out.push(Entry {
                    name,
                    dir: r.flags & 0x02 != 0,
                    extents: vec![ext],
                });
            }
            continuing = r.flags & 0x80 != 0;
        }
        Ok(out)
    }

    pub fn root(&self) -> &Entry {
        &self.root
    }

    /// Find a file or directory by path ("/arch/boot/x86_64/vmlinuz-linux"), case-insensitive.
    pub fn find(&self, path: &str) -> std::io::Result<Option<Entry>> {
        let mut cur = self.root.clone();
        for part in path.split('/').filter(|p| !p.is_empty()) {
            if !cur.dir {
                return Ok(None);
            }
            match self
                .list(&cur)?
                .into_iter()
                .find(|e| e.name.eq_ignore_ascii_case(part))
            {
                Some(e) => cur = e,
                None => return Ok(None),
            }
        }
        Ok(Some(cur))
    }

    /// Whole content of a small file (configs, never kernels).
    pub fn read_small(&self, e: &Entry, max: u64) -> std::io::Result<Vec<u8>> {
        let mut f = File::open(&self.path)?;
        let mut out = Vec::new();
        for &(off, len) in &e.extents {
            if out.len() as u64 + len > max {
                return Err(std::io::Error::other("fichero demasiado grande"));
            }
            out.extend(read_at(&mut f, off, len as usize)?);
        }
        Ok(out)
    }

    pub fn path(&self) -> &Path {
        &self.path
    }
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;

    fn rec(name: &[u8], su: &[u8], lba: u32, size: u32, flags: u8) -> Vec<u8> {
        let pad = if name.len().is_multiple_of(2) { 1 } else { 0 };
        let len = 33 + name.len() + pad + su.len();
        let mut r = vec![0u8; len];
        r[0] = len as u8;
        r[2..6].copy_from_slice(&lba.to_le_bytes());
        r[10..14].copy_from_slice(&size.to_le_bytes());
        r[25] = flags;
        r[32] = name.len() as u8;
        r[33..33 + name.len()].copy_from_slice(name);
        r[33 + name.len() + pad..].copy_from_slice(su);
        r
    }

    fn nm(name: &str) -> Vec<u8> {
        let mut v = vec![b'N', b'M', (5 + name.len()) as u8, 1, 0];
        v.extend_from_slice(name.as_bytes());
        v
    }

    /// Tiny Rock Ridge ISO: /boot/vmlinuz-Linux ("kernel!") and /README.txt ("hi").
    pub fn build_iso(path: &Path) {
        let mut img = vec![0u8; 2048 * 24];
        let pvd = &mut img[16 * 2048..17 * 2048];
        pvd[0] = 1;
        pvd[1..6].copy_from_slice(b"CD001");
        let root_rec = rec(&[0], &[], 18, 2048, 2);
        pvd[156..156 + root_rec.len()].copy_from_slice(&root_rec);
        let term = &mut img[17 * 2048..18 * 2048];
        term[0] = 255;
        term[1..6].copy_from_slice(b"CD001");
        // Root directory at sector 18.
        let sp = [b'S', b'P', 7, 1, 0xBE, 0xEF, 0];
        let mut root = rec(&[0], &sp, 18, 2048, 2);
        root.extend(rec(&[1], &[], 18, 2048, 2));
        root.extend(rec(b"BOOT", &nm("boot"), 19, 2048, 2));
        root.extend(rec(b"README.TXT;1", &nm("README.txt"), 21, 2, 0));
        img[18 * 2048..18 * 2048 + root.len()].copy_from_slice(&root);
        // /boot at sector 19.
        let mut boot = rec(&[0], &[], 19, 2048, 2);
        boot.extend(rec(&[1], &[], 18, 2048, 2));
        boot.extend(rec(b"VMLINUZ_.;1", &nm("vmlinuz-Linux"), 20, 7, 0));
        img[19 * 2048..19 * 2048 + boot.len()].copy_from_slice(&boot);
        img[20 * 2048..20 * 2048 + 7].copy_from_slice(b"kernel!");
        img[21 * 2048..21 * 2048 + 2].copy_from_slice(b"hi");
        std::fs::write(path, img).unwrap();
    }

    #[test]
    fn reads_rock_ridge_names_and_files() {
        let p = std::env::temp_dir().join(format!("pxe-iso-{}.iso", uuid::Uuid::new_v4()));
        build_iso(&p);
        let iso = Iso::open(&p).unwrap();
        let names: Vec<String> = iso
            .list(iso.root())
            .unwrap()
            .into_iter()
            .map(|e| e.name)
            .collect();
        assert_eq!(names, ["boot", "README.txt"]);
        let k = iso.find("/BOOT/vmlinuz-linux").unwrap().unwrap();
        assert_eq!(k.size(), 7);
        assert_eq!(iso.read_small(&k, 100).unwrap(), b"kernel!");
        assert!(iso.find("/boot/missing").unwrap().is_none());
        assert!(iso.find("/README.txt/x").unwrap().is_none());
        std::fs::remove_file(p).ok();
    }

    /// Manual check against a real ISO: PXE_TEST_ISO=/path/to.iso cargo test real_iso -- --ignored
    #[test]
    #[ignore]
    fn real_iso() {
        let p = std::env::var("PXE_TEST_ISO").unwrap();
        let iso = Iso::open(Path::new(&p)).unwrap();
        fn walk(iso: &Iso, e: &Entry, pre: &str, depth: usize) {
            for c in iso.list(e).unwrap() {
                println!("{pre}/{} {}", c.name, c.size());
                if c.dir && depth < 3 {
                    walk(iso, &c, &format!("{pre}/{}", c.name), depth + 1);
                }
            }
        }
        walk(&iso, iso.root(), "", 0);
    }
}
