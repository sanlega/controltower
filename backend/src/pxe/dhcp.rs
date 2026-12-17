//! proxyDHCP (UDP 67 and 4011): never hands out addresses, it only adds the boot server and
//! file to the LAN's DHCP exchange (same approach as dnsmasq `dhcp-range=…,proxy`).
//! PXE firmware gets the iPXE binary over TFTP; iPXE (user class "iPXE") gets the script URL.

use std::net::{Ipv4Addr, SocketAddr};

pub const DISCOVER: u8 = 1;
pub const OFFER: u8 = 2;
pub const REQUEST: u8 = 3;
pub const ACK: u8 = 5;

#[derive(Debug, Clone)]
pub struct Req {
    pub xid: [u8; 4],
    pub flags: [u8; 2],
    pub giaddr: Ipv4Addr,
    pub chaddr: [u8; 16],
    pub msg_type: u8,
    pub vendor: String,
    /// Option 93 client system architecture: 0 BIOS, 7/9 x64 UEFI.
    pub arch: Option<u16>,
    pub user_class: String,
    pub uuid: Option<Vec<u8>>,
    pub server_id: Option<Ipv4Addr>,
}

impl Req {
    pub fn mac(&self) -> [u8; 6] {
        self.chaddr[..6].try_into().unwrap()
    }
    pub fn is_pxe(&self) -> bool {
        self.vendor.starts_with("PXEClient")
    }
}

pub fn parse(b: &[u8]) -> Option<Req> {
    if b.len() < 240 || b[0] != 1 || b[1] != 1 || b[2] != 6 || b[236..240] != [99, 130, 83, 99] {
        return None;
    }
    let mut r = Req {
        xid: b[4..8].try_into().ok()?,
        flags: b[10..12].try_into().ok()?,
        giaddr: Ipv4Addr::new(b[24], b[25], b[26], b[27]),
        chaddr: b[28..44].try_into().ok()?,
        msg_type: 0,
        vendor: String::new(),
        arch: None,
        user_class: String::new(),
        uuid: None,
        server_id: None,
    };
    let mut i = 240;
    while i < b.len() {
        let code = b[i];
        if code == 0 {
            i += 1;
            continue;
        }
        if code == 255 || i + 1 >= b.len() {
            break;
        }
        let len = b[i + 1] as usize;
        let v = b.get(i + 2..i + 2 + len)?;
        match code {
            53 if len == 1 => r.msg_type = v[0],
            54 if len == 4 => r.server_id = Some(Ipv4Addr::new(v[0], v[1], v[2], v[3])),
            60 => r.vendor = String::from_utf8_lossy(v).into_owned(),
            77 => r.user_class = String::from_utf8_lossy(v).into_owned(),
            93 if len >= 2 => r.arch = Some(u16::from_be_bytes([v[0], v[1]])),
            97 => r.uuid = Some(v.to_vec()),
            _ => {}
        }
        i += 2 + len;
    }
    Some(r)
}

/// Boot file for this client: script URL for iPXE, else the iPXE binary for its firmware.
/// None = not a client we can boot (no answer, the firmware moves on).
pub fn boot_file(r: &Req, script_url: &str, efi_binary: &str) -> Option<String> {
    if !r.is_pxe() {
        return None;
    }
    // "iPXE" in the user class (option 77; some builds prefix the length byte).
    if r.user_class.ends_with("iPXE") {
        return Some(script_url.to_string());
    }
    match r.arch {
        None | Some(0) => Some("undionly.kpxe".into()),
        Some(7) | Some(9) => Some(efi_binary.into()),
        _ => None,
    }
}

pub fn reply(r: &Req, msg_type: u8, server: Ipv4Addr, file: &str) -> Vec<u8> {
    let mut p = vec![0u8; 236];
    p[0] = 2;
    p[1] = 1;
    p[2] = 6;
    p[4..8].copy_from_slice(&r.xid);
    p[10..12].copy_from_slice(&r.flags);
    p[20..24].copy_from_slice(&server.octets());
    p[24..28].copy_from_slice(&r.giaddr.octets());
    p[28..44].copy_from_slice(&r.chaddr);
    // UEFI firmware (EDK2 and derivatives) treats a proxy offer carrying option 43 as "PXE10"
    // and then expects a boot menu; without one it drops the offer and rediscovers forever.
    // Like dnsmasq: for UEFI send a plain "BINL" proxy offer (no 43, no file) so the client
    // asks port 4011 for the file; iPXE takes the file straight from the offer.
    let uefi = r.arch.is_some_and(|a| a >= 6) && !r.user_class.ends_with("iPXE");
    let file = if uefi && msg_type == OFFER { "" } else { file };
    let f = file.as_bytes();
    p[108..108 + f.len().min(127)].copy_from_slice(&f[..f.len().min(127)]);
    if uefi {
        let sname = server.to_string();
        p[44..44 + sname.len()].copy_from_slice(sname.as_bytes());
    }
    p.extend_from_slice(&[99, 130, 83, 99]);
    p.extend_from_slice(&[53, 1, msg_type]);
    p.extend_from_slice(&[54, 4]);
    p.extend_from_slice(&server.octets());
    p.extend_from_slice(&[60, 9]);
    p.extend_from_slice(b"PXEClient");
    if let Some(u) = &r.uuid {
        p.extend_from_slice(&[97, u.len() as u8]);
        p.extend_from_slice(u);
    }
    if !uefi {
        // BIOS PXE: PXE_DISCOVERY_CONTROL = 8, i.e. boot the file in this offer, no menu.
        p.extend_from_slice(&[43, 4, 6, 1, 8, 255]);
    }
    p.push(255);
    p
}

/// Where a reply goes: the relay if there is one, else broadcast on the client's port.
pub fn destinations(r: &Req, directed: Option<Ipv4Addr>) -> Vec<SocketAddr> {
    if !r.giaddr.is_unspecified() {
        return vec![SocketAddr::new(r.giaddr.into(), 67)];
    }
    let mut v = vec![SocketAddr::new(Ipv4Addr::BROADCAST.into(), 68)];
    if let Some(b) = directed {
        v.push(SocketAddr::new(b.into(), 68));
    }
    v
}

#[cfg(test)]
mod tests {
    use super::*;

    fn discover(opts: &[u8]) -> Vec<u8> {
        let mut p = vec![0u8; 240];
        p[0] = 1;
        p[1] = 1;
        p[2] = 6;
        p[4..8].copy_from_slice(&[1, 2, 3, 4]);
        p[28..34].copy_from_slice(&[0x10, 0xe7, 0xc6, 0, 0, 1]);
        p[236..240].copy_from_slice(&[99, 130, 83, 99]);
        p.extend_from_slice(&[53, 1, DISCOVER]);
        p.extend_from_slice(opts);
        p.push(255);
        p
    }

    #[test]
    fn uefi_pxe_discover_gets_efi_binary_offer() {
        let mut o = vec![60, 32];
        o.extend_from_slice(b"PXEClient:Arch:00007:UNDI:003016");
        o.extend_from_slice(&[93, 2, 0, 7, 97, 3, 0, 1, 2]);
        let r = parse(&discover(&o)).unwrap();
        assert_eq!(r.msg_type, DISCOVER);
        assert_eq!(r.arch, Some(7));
        assert_eq!(r.mac(), [0x10, 0xe7, 0xc6, 0, 0, 1]);
        let f = boot_file(&r, "http://s/boot.ipxe", "snponly.efi").unwrap();
        assert_eq!(f, "snponly.efi");
        let out = reply(&r, OFFER, Ipv4Addr::new(192, 168, 1, 2), &f);
        assert_eq!(out[0], 2);
        assert_eq!(&out[4..8], &[1, 2, 3, 4]);
        assert_eq!(&out[20..24], &[192, 168, 1, 2]);
        // UEFI offer is a plain proxy offer: no file, no option 43 (the file comes on 4011).
        assert_eq!(out[108], 0);
        assert!(!out[240..].windows(2).any(|w| w == [43, 4]));
        let ack = reply(&r, ACK, Ipv4Addr::new(192, 168, 1, 2), &f);
        assert_eq!(&ack[108..119], b"snponly.efi");
        assert_eq!(&ack[44..55], b"192.168.1.2");
        let back = &out[240..];
        assert_eq!(&back[..3], &[53, 1, OFFER]);
        assert!(back.windows(11).any(|w| w == b"\x3c\x09PXEClient"));
        assert!(back.windows(5).any(|w| w == [97, 3, 0, 1, 2]));
    }

    #[test]
    fn ipxe_gets_script_and_non_pxe_is_ignored() {
        let mut o = vec![60, 9];
        o.extend_from_slice(b"PXEClient");
        o.extend_from_slice(&[77, 4]);
        o.extend_from_slice(b"iPXE");
        let r = parse(&discover(&o)).unwrap();
        assert_eq!(
            boot_file(&r, "http://s/boot.ipxe", "ipxe.efi").as_deref(),
            Some("http://s/boot.ipxe")
        );
        let plain = parse(&discover(&[])).unwrap();
        assert!(boot_file(&plain, "u", "ipxe.efi").is_none());
        assert!(parse(&[0u8; 100]).is_none());
    }
}
