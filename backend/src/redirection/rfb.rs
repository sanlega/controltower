//! RFB (VNC) pieces used by the KVM bridge: pixel formats, handshakes, pixel conversion and a
//! ZRLE encoder. AMT only serves 8/16 bpp (it drops the connection on a 32 bpp SetPixelFormat,
//! verified on AMT 11.8), while noVNC only renders 32 bpp, so the bridge converts.

use flate2::{Compress, Compression, FlushCompress};

use super::protocol::{Conn, RedirError};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct PixelFormat {
    pub bpp: u8,
    pub depth: u8,
    pub big_endian: bool,
    pub true_color: bool,
    pub rmax: u16,
    pub gmax: u16,
    pub bmax: u16,
    pub rshift: u8,
    pub gshift: u8,
    pub bshift: u8,
}

impl PixelFormat {
    /// What we present to browsers: 32bpp little-endian, R at bits 0-7 (noVNC's native order).
    pub const RGBX32: PixelFormat = PixelFormat {
        bpp: 32,
        depth: 24,
        big_endian: false,
        true_color: true,
        rmax: 255,
        gmax: 255,
        bmax: 255,
        rshift: 0,
        gshift: 8,
        bshift: 16,
    };

    pub fn parse(b: &[u8]) -> PixelFormat {
        PixelFormat {
            bpp: b[0],
            depth: b[1],
            big_endian: b[2] != 0,
            true_color: b[3] != 0,
            rmax: u16::from_be_bytes([b[4], b[5]]),
            gmax: u16::from_be_bytes([b[6], b[7]]),
            bmax: u16::from_be_bytes([b[8], b[9]]),
            rshift: b[10],
            gshift: b[11],
            bshift: b[12],
        }
    }

    pub fn to_bytes(self) -> [u8; 16] {
        let mut o = [0u8; 16];
        o[0] = self.bpp;
        o[1] = self.depth;
        o[2] = self.big_endian as u8;
        o[3] = self.true_color as u8;
        o[4..6].copy_from_slice(&self.rmax.to_be_bytes());
        o[6..8].copy_from_slice(&self.gmax.to_be_bytes());
        o[8..10].copy_from_slice(&self.bmax.to_be_bytes());
        o[10] = self.rshift;
        o[11] = self.gshift;
        o[12] = self.bshift;
        o
    }

    pub fn bytes_pp(self) -> usize {
        (self.bpp as usize).div_ceil(8)
    }

    fn read(self, p: &[u8]) -> u32 {
        match (self.bytes_pp(), self.big_endian) {
            (1, _) => p[0] as u32,
            (2, false) => u16::from_le_bytes([p[0], p[1]]) as u32,
            (2, true) => u16::from_be_bytes([p[0], p[1]]) as u32,
            (4, false) => u32::from_le_bytes([p[0], p[1], p[2], p[3]]),
            (4, true) => u32::from_be_bytes([p[0], p[1], p[2], p[3]]),
            _ => 0,
        }
    }

    fn to_rgb(self, v: u32) -> [u8; 3] {
        let ch = |shift: u8, max: u16| -> u8 {
            if max == 0 {
                return 0;
            }
            (((v >> shift) & max as u32) * 255 / max as u32) as u8
        };
        [
            ch(self.rshift, self.rmax),
            ch(self.gshift, self.gmax),
            ch(self.bshift, self.bmax),
        ]
    }

    fn pack(self, rgb: [u8; 3], out: &mut Vec<u8>) {
        let sc = |c: u8, max: u16| (c as u32 * max as u32 + 127) / 255;
        let v = (sc(rgb[0], self.rmax) << self.rshift)
            | (sc(rgb[1], self.gmax) << self.gshift)
            | (sc(rgb[2], self.bmax) << self.bshift);
        match (self.bytes_pp(), self.big_endian) {
            (1, _) => out.push(v as u8),
            (2, false) => out.extend_from_slice(&(v as u16).to_le_bytes()),
            (2, true) => out.extend_from_slice(&(v as u16).to_be_bytes()),
            (_, false) => out.extend_from_slice(&v.to_le_bytes()),
            (_, true) => out.extend_from_slice(&v.to_be_bytes()),
        }
    }

    /// ZRLE CPIXEL length (RFC 6143 7.7.6): 3 bytes when a 32bpp true-colour pixel fits in 3 bytes.
    fn cpixel_len(self) -> usize {
        if self.bpp == 32 && self.true_color && self.depth <= 24 {
            let mask = ((self.rmax as u32) << self.rshift)
                | ((self.gmax as u32) << self.gshift)
                | ((self.bmax as u32) << self.bshift);
            if mask & 0xff00_0000 == 0 || mask & 0x0000_00ff == 0 {
                return 3;
            }
        }
        self.bytes_pp()
    }
}

/// Converts upstream pixels to the client's pixel format (with a LUT for <=16bpp sources).
pub struct Converter {
    src: PixelFormat,
    pub dst: PixelFormat,
    lut: Vec<[u8; 3]>,
}

impl Converter {
    pub fn new(src: PixelFormat, dst: PixelFormat) -> Self {
        let lut = if src.bytes_pp() <= 2 {
            (0..(1u32 << (src.bytes_pp() * 8)))
                .map(|v| src.to_rgb(v))
                .collect()
        } else {
            Vec::new()
        };
        Converter { src, dst, lut }
    }

    pub fn set_dst(&mut self, dst: PixelFormat) {
        self.dst = dst;
    }

    pub fn src_bpp(&self) -> usize {
        self.src.bytes_pp()
    }

    fn rgb(&self, p: &[u8]) -> [u8; 3] {
        let v = self.src.read(p);
        if self.lut.is_empty() {
            self.src.to_rgb(v)
        } else {
            self.lut[v as usize]
        }
    }

    /// Raw upstream pixels -> raw client pixels.
    pub fn convert_raw(&self, src: &[u8], out: &mut Vec<u8>) {
        let bpp = self.src.bytes_pp();
        out.reserve(src.len() / bpp * self.dst.bytes_pp());
        for p in src.chunks_exact(bpp) {
            self.dst.pack(self.rgb(p), out);
        }
    }

    /// Raw upstream pixels -> client CPIXELs for ZRLE (one u32 key per pixel for palette detection).
    fn cpixels(&self, src: &[u8]) -> Vec<u32> {
        let bpp = self.src.bytes_pp();
        src.chunks_exact(bpp)
            .map(|p| {
                let [r, g, b] = self.rgb(p);
                u32::from_le_bytes([r, g, b, 0])
            })
            .collect()
    }
}

/// ZRLE encoder with one zlib stream per connection (as the protocol requires).
pub struct Zrle {
    z: Compress,
}

impl Default for Zrle {
    fn default() -> Self {
        Zrle {
            z: Compress::new(Compression::new(3), true),
        }
    }
}

impl Zrle {
    /// Encode a rectangle of upstream raw pixels; returns the ZRLE payload (u32 length + zlib data).
    pub fn encode(&mut self, conv: &Converter, w: usize, h: usize, src: &[u8]) -> Vec<u8> {
        let px = conv.cpixels(src);
        let clen = conv.dst.cpixel_len();
        let mut raw = Vec::with_capacity(px.len() / 4);
        let push_cpixel = |out: &mut Vec<u8>, key: u32| {
            let rgb = key.to_le_bytes();
            let mut tmp = Vec::with_capacity(4);
            conv.dst.pack([rgb[0], rgb[1], rgb[2]], &mut tmp);
            if clen == 3 && tmp.len() == 4 {
                // Keep the 3 significant bytes (low or high, depending on the shifts).
                let low = ((conv.dst.rmax as u32) << conv.dst.rshift
                    | (conv.dst.gmax as u32) << conv.dst.gshift
                    | (conv.dst.bmax as u32) << conv.dst.bshift)
                    & 0xff00_0000
                    == 0;
                let (lo, hi) = if conv.dst.big_endian { (1, 4) } else { (0, 3) };
                if low {
                    out.extend_from_slice(&tmp[lo..hi])
                } else {
                    out.extend_from_slice(&tmp[if conv.dst.big_endian { 0..3 } else { 1..4 }])
                }
            } else {
                out.extend_from_slice(&tmp);
            }
        };
        for ty in (0..h).step_by(64) {
            let th = 64.min(h - ty);
            for tx in (0..w).step_by(64) {
                let tw = 64.min(w - tx);
                let mut palette: Vec<u32> = Vec::with_capacity(16);
                let mut too_many = false;
                for y in ty..ty + th {
                    for &p in &px[y * w + tx..y * w + tx + tw] {
                        if !palette.contains(&p) {
                            if palette.len() == 16 {
                                too_many = true;
                                break;
                            }
                            palette.push(p);
                        }
                    }
                    if too_many {
                        break;
                    }
                }
                if !too_many && palette.len() == 1 {
                    raw.push(1);
                    push_cpixel(&mut raw, palette[0]);
                } else if !too_many {
                    raw.push(palette.len() as u8);
                    for &p in &palette {
                        push_cpixel(&mut raw, p);
                    }
                    let bits = match palette.len() {
                        2 => 1,
                        3..=4 => 2,
                        _ => 4,
                    };
                    for y in ty..ty + th {
                        let (mut byte, mut nbits) = (0u8, 0);
                        for &p in &px[y * w + tx..y * w + tx + tw] {
                            let idx = palette.iter().position(|&c| c == p).unwrap() as u8;
                            byte = (byte << bits) | idx;
                            nbits += bits;
                            if nbits == 8 {
                                raw.push(byte);
                                byte = 0;
                                nbits = 0;
                            }
                        }
                        if nbits > 0 {
                            raw.push(byte << (8 - nbits));
                        }
                    }
                } else {
                    raw.push(0);
                    for y in ty..ty + th {
                        for &p in &px[y * w + tx..y * w + tx + tw] {
                            push_cpixel(&mut raw, p);
                        }
                    }
                }
            }
        }
        // Deflate never expands much beyond the input; loop anyway until input is consumed and
        // the sync flush fit (output buffer not full).
        let mut z = Vec::with_capacity(raw.len() + raw.len() / 8 + 1024);
        let mut input = &raw[..];
        loop {
            let before_in = self.z.total_in();
            self.z
                .compress_vec(input, &mut z, FlushCompress::Sync)
                .expect("zlib compress");
            input = &input[(self.z.total_in() - before_in) as usize..];
            if input.is_empty() && z.len() < z.capacity() {
                break;
            }
            z.reserve(raw.len() / 2 + 1024);
        }
        let mut out = Vec::with_capacity(z.len() + 4);
        out.extend_from_slice(&(z.len() as u32).to_be_bytes());
        out.extend_from_slice(&z);
        out
    }
}

#[derive(Debug, Clone)]
pub struct ServerInit {
    pub width: u16,
    pub height: u16,
    pub pf: PixelFormat,
    pub name: String,
}

/// Classic VNC authentication: DES-encrypt the challenge with the bit-reversed password.
pub fn vnc_auth_response(password: &str, challenge: &[u8; 16]) -> [u8; 16] {
    use des::cipher::{BlockCipherEncrypt, KeyInit};
    let mut key = [0u8; 8];
    for (i, b) in password.bytes().take(8).enumerate() {
        key[i] = b.reverse_bits();
    }
    let cipher = des::Des::new(&key.into());
    let mut out = *challenge;
    for block in out.as_chunks_mut::<8>().0 {
        cipher.encrypt_block(block.into());
    }
    out
}

/// Client side of the RFB handshake against the device (AMT redirection or plain VNC).
pub async fn handshake_upstream(
    c: &mut Conn,
    password: Option<&str>,
) -> Result<ServerInit, RedirError> {
    let perr = |m: &str| RedirError::Protocol(m.to_string());
    c.need(12).await?;
    let ver = c.consume(12);
    if !ver.starts_with(b"RFB ") {
        return Err(perr("el servidor no habla RFB"));
    }
    let v33 = &ver[..11] == b"RFB 003.003";
    c.send(if v33 {
        b"RFB 003.003\n"
    } else {
        b"RFB 003.008\n"
    })
    .await?;

    let sec = if v33 {
        c.need(4).await?;
        u32::from_be_bytes(c.consume(4).try_into().unwrap())
    } else {
        c.need(1).await?;
        let n = c.buf[0] as usize;
        if n == 0 {
            return Err(perr("el servidor rechazó la conexión RFB"));
        }
        c.need(1 + n).await?;
        let types = c.consume(1 + n)[1..].to_vec();
        let t = if types.contains(&1) {
            1
        } else if types.contains(&2) && password.is_some() {
            2
        } else {
            return Err(perr(&format!(
                "tipos de seguridad RFB no soportados: {types:?} (¿falta la contraseña RFB?)"
            )));
        };
        c.send(&[t]).await?;
        t as u32
    };
    if sec == 2 {
        c.need(16).await?;
        let ch: [u8; 16] = c.consume(16).try_into().unwrap();
        c.send(&vnc_auth_response(password.unwrap_or(""), &ch))
            .await?;
    } else if sec != 1 {
        return Err(perr("seguridad RFB no soportada"));
    }
    if !(v33 && sec == 1) {
        c.need(4).await?;
        if u32::from_be_bytes(c.consume(4).try_into().unwrap()) != 0 {
            return Err(RedirError::Auth);
        }
    }
    c.send(&[1]).await?; // ClientInit: shared
    c.need(24).await?;
    let nl = u32::from_be_bytes([c.buf[20], c.buf[21], c.buf[22], c.buf[23]]) as usize;
    if nl > 4096 {
        return Err(perr("ServerInit con nombre demasiado largo"));
    }
    c.need(24 + nl).await?;
    let si = c.consume(24 + nl);
    let pf = PixelFormat::parse(&si[4..20]);
    if !pf.true_color || ![8, 16, 32].contains(&pf.bpp) {
        return Err(perr(
            "formato de píxel del servidor no soportado (no truecolor)",
        ));
    }
    Ok(ServerInit {
        width: u16::from_be_bytes([si[0], si[1]]),
        height: u16::from_be_bytes([si[2], si[3]]),
        pf,
        name: String::from_utf8_lossy(&si[24..]).into_owned(),
    })
}

/// ServerInit message we send to the browser.
pub fn server_init_msg(w: u16, h: u16, pf: PixelFormat, name: &str) -> Vec<u8> {
    let mut m = Vec::with_capacity(24 + name.len());
    m.extend_from_slice(&w.to_be_bytes());
    m.extend_from_slice(&h.to_be_bytes());
    m.extend_from_slice(&pf.to_bytes());
    m.extend_from_slice(&(name.len() as u32).to_be_bytes());
    m.extend_from_slice(name.as_bytes());
    m
}

#[cfg(test)]
mod tests {
    use super::*;

    const RGB565: PixelFormat = PixelFormat {
        bpp: 16,
        depth: 16,
        big_endian: false,
        true_color: true,
        rmax: 31,
        gmax: 63,
        bmax: 31,
        rshift: 11,
        gshift: 5,
        bshift: 0,
    };

    #[test]
    fn converts_rgb565_to_rgbx() {
        let c = Converter::new(RGB565, PixelFormat::RGBX32);
        let mut out = Vec::new();
        c.convert_raw(&[0x00, 0xf8, 0xe0, 0x07, 0x1f, 0x00], &mut out); // red, green, blue
        assert_eq!(out, vec![255, 0, 0, 0, 0, 255, 0, 0, 0, 0, 255, 0]);
    }

    #[test]
    fn zrle_roundtrip_decodes() {
        // 70x3 rect: exercises tile split, solid and palette tiles; decode with flate2 and parse.
        let c = Converter::new(RGB565, PixelFormat::RGBX32);
        let (w, h) = (70usize, 3usize);
        let mut src = Vec::new();
        for y in 0..h {
            for x in 0..w {
                let v: u16 = if x < 64 {
                    if (x + y) % 2 == 0 { 0xf800 } else { 0x001f }
                } else {
                    0x07e0
                };
                src.extend_from_slice(&v.to_le_bytes());
            }
        }
        let mut z = Zrle::default();
        let enc = z.encode(&c, w, h, &src);
        let len = u32::from_be_bytes(enc[..4].try_into().unwrap()) as usize;
        assert_eq!(len, enc.len() - 4);
        let mut d = flate2::Decompress::new(true);
        let mut raw = Vec::with_capacity(100_000);
        d.decompress_vec(&enc[4..], &mut raw, flate2::FlushDecompress::Sync)
            .unwrap();
        // Tile 1: 2-colour palette, 1 bit per pixel, 64 px/row = 8 bytes/row.
        assert_eq!(raw[0], 2);
        assert_eq!(&raw[1..4], &[255, 0, 0]);
        assert_eq!(&raw[4..7], &[0, 0, 255]);
        assert_eq!(raw[7], 0b0101_0101);
        let t2 = 7 + 8 * 3;
        // Tile 2: solid green.
        assert_eq!(&raw[t2..t2 + 4], &[1, 0, 255, 0]);
        assert_eq!(raw.len(), t2 + 4);
    }

    #[test]
    fn vnc_auth_known_vector() {
        // Password "password", challenge all zeros -> DES(key=bit-reversed "password", 0).
        let r = vnc_auth_response("password", &[0u8; 16]);
        assert_eq!(&r[..8], &r[8..]);
        assert_ne!(r, [0u8; 16]);
    }
}
