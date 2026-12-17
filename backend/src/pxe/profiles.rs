//! Works out how to network-boot an ISO from its contents, the way netboot.xyz does per
//! distro: which kernel/initrds to load over HTTP and which cmdline makes the live system
//! fetch its root image over HTTP. Unknown ISOs fall back to iPXE `sanboot` of the whole ISO.

use serde::{Deserialize, Serialize};

use super::iso::{Entry, Iso};

#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq)]
pub struct Boot {
    /// arch | ubuntu | debian-live | fedora-live | rhel-installer | opensuse | alpine | windows | sanboot | custom
    pub kind: String,
    /// Paths inside the ISO (no leading slash).
    pub kernel: String,
    pub initrds: Vec<String>,
    /// `{base}` = URL of the ISO's root folder, `{iso}` = URL of the whole ISO,
    /// `{nbd_srv}` / `{nbd_name}` = NBD server and export of the whole ISO.
    pub cmdline: String,
}

fn ls(iso: &Iso, dir: &str) -> Vec<Entry> {
    match iso.find(dir) {
        Ok(Some(e)) if e.dir => iso.list(&e).unwrap_or_default(),
        _ => vec![],
    }
}

fn exists(iso: &Iso, path: &str) -> bool {
    matches!(iso.find(path), Ok(Some(_)))
}

/// First file in `dir` whose lowercase name satisfies `f`, as "dir/name".
fn pick(iso: &Iso, dir: &str, f: impl Fn(&str) -> bool) -> Option<String> {
    let mut v: Vec<String> = ls(iso, dir)
        .into_iter()
        .filter(|e| !e.dir && f(&e.name.to_lowercase()))
        .map(|e| e.name)
        .collect();
    v.sort();
    v.into_iter()
        .next()
        .map(|n| format!("{}/{n}", dir.trim_matches('/')))
}

fn linux(kind: &str, kernel: String, initrds: Vec<String>, cmdline: &str) -> Boot {
    Boot {
        kind: kind.into(),
        kernel,
        initrds,
        cmdline: cmdline.into(),
    }
}

pub fn detect(iso: &Iso) -> Boot {
    archiso(iso)
        .or_else(|| windows(iso))
        .or_else(|| casper(iso))
        .or_else(|| debian_live(iso))
        .or_else(|| fedora(iso))
        .or_else(|| opensuse(iso))
        .or_else(|| alpine(iso))
        .unwrap_or_else(|| Boot {
            kind: "sanboot".into(),
            ..Default::default()
        })
}

/// Arch, CachyOS, EndeavourOS, SystemRescue…: `<dir>/boot/x86_64/vmlinuz-*` + `<dir>/x86_64/airootfs.sfs`.
/// The ISO's own PXE syslinux entry (archiso_pxe-linux.cfg, label *_http) wins when present.
fn archiso(iso: &Iso) -> Option<Boot> {
    for d in ls(iso, "/").into_iter().filter(|e| e.dir) {
        let dir = d.name;
        if !exists(iso, &format!("/{dir}/x86_64/airootfs.sfs")) {
            continue;
        }
        let kdir = format!("{dir}/boot/x86_64");
        let mut b = None;
        if let Ok(Some(e)) = iso.find("/boot/syslinux/archiso_pxe-linux.cfg")
            && let Ok(cfg) = iso.read_small(&e, 64 * 1024)
        {
            b = syslinux_http_entry(&String::from_utf8_lossy(&cfg));
        }
        let (kernel, mut initrds) = match b {
            Some((k, i)) => (k, i),
            None => {
                let k = pick(iso, &kdir, |n| n.starts_with("vmlinuz"))?;
                let suffix = k.rsplit('/').next()?.trim_start_matches("vmlinuz");
                let i = pick(iso, &kdir, |n| {
                    n == format!("initramfs{suffix}.img").to_lowercase()
                })
                .or_else(|| {
                    pick(iso, &kdir, |n| {
                        n.starts_with("initramfs") && !n.contains("fallback")
                    })
                })?;
                (k, vec![i])
            }
        };
        // CPU microcode goes first (Arch ships it as separate initrds).
        for uc in ["amd-ucode.img", "intel-ucode.img"].iter().rev() {
            let p = format!("{dir}/boot/{uc}");
            if exists(iso, &p) && !initrds.contains(&p) {
                initrds.insert(0, p);
            }
        }
        // HTTP boot copies airootfs to RAM and unmounts the medium; ISOs with more root images next to it
        // (Omarchy's omarchy-root.sfs) read them from the medium later, so they get it over NBD instead.
        let extra = ls(iso, &format!("/{dir}/x86_64")).into_iter().any(|e| {
            let n = e.name.to_lowercase();
            !e.dir && (n.ends_with(".sfs") || n.ends_with(".erofs")) && !n.starts_with("airootfs.")
        });
        let src = if extra {
            "archiso_nbd_srv={nbd_srv} archiso_nbd_name={nbd_name} copytoram=n"
        } else {
            "archiso_http_srv={base}/"
        };
        return Some(linux(
            "arch",
            kernel,
            initrds,
            // net.ifnames=0 + BOOTIF (as Arch's own netboot does): otherwise udev renames eth0 while ipconfig
            // is configuring it and the initramfs loops on "SIOCGIFFLAGS: No such device".
            &format!(
                "archisobasedir={dir} {src} ip=dhcp net.ifnames=0 BOOTIF=01-${{netX/mac:hexhyp}}"
            ),
        ));
    }
    None
}

/// LINUX / INITRD of the HTTP entry of an archiso PXE syslinux file.
fn syslinux_http_entry(cfg: &str) -> Option<(String, Vec<String>)> {
    // The block from the `LABEL *_http` line to the next `LABEL` line ("MENU LABEL" doesn't count).
    let block: Vec<&str> = cfg
        .lines()
        .skip_while(|l| !(l.starts_with("LABEL ") && l.trim().ends_with("_http")))
        .enumerate()
        .take_while(|(i, l)| *i == 0 || !l.starts_with("LABEL "))
        .map(|(_, l)| l)
        .collect();
    let field = |k: &str| {
        block.iter().find_map(|l| {
            l.trim()
                .strip_prefix(k)
                .map(|v| v.trim().trim_start_matches("::/").to_string())
        })
    };
    let kernel = field("LINUX ")?;
    let initrds = field("INITRD ")?
        .split(',')
        .map(|s| s.trim().trim_start_matches("::/").to_string())
        .collect();
    Some((kernel, initrds))
}

fn windows(iso: &Iso) -> Option<Boot> {
    exists(iso, "/sources/boot.wim").then(|| Boot {
        kind: "windows".into(),
        ..Default::default()
    })
}

/// Ubuntu and derivatives (Mint, Pop!_OS, Kubuntu…): casper fetches the whole ISO into RAM.
fn casper(iso: &Iso) -> Option<Boot> {
    let dir = ls(iso, "/")
        .into_iter()
        .find(|e| e.dir && e.name.to_lowercase().starts_with("casper"))?
        .name;
    let k = pick(iso, &dir, |n| n.starts_with("vmlinuz"))?;
    let i = pick(iso, &dir, |n| n.starts_with("initrd"))?;
    Some(linux(
        "ubuntu",
        k,
        vec![i],
        "boot=casper netboot=url url={iso} ip=dhcp",
    ))
}

/// Debian live, Kali live, Clonezilla, GParted…: live-boot `fetch=` of the squashfs.
fn debian_live(iso: &Iso) -> Option<Boot> {
    let k = pick(iso, "live", |n| n.starts_with("vmlinuz"))?;
    let i = pick(iso, "live", |n| n.starts_with("initrd"))?;
    let sq = pick(iso, "live", |n| n.ends_with(".squashfs"))?;
    Some(linux(
        "debian-live",
        k,
        vec![i],
        &format!("boot=live components fetch={{base}}/{sq} ip=dhcp"),
    ))
}

/// Fedora live (dracut livenet) or RHEL-like installers (Rocky, Alma, CentOS Stream, Fedora DVD).
fn fedora(iso: &Iso) -> Option<Boot> {
    let k = pick(iso, "images/pxeboot", |n| n.starts_with("vmlinuz"))?;
    let i = pick(iso, "images/pxeboot", |n| n.starts_with("initrd"))?;
    if let Some(sq) = pick(iso, "LiveOS", |n| n.ends_with(".img")) {
        return Some(linux(
            "fedora-live",
            k,
            vec![i],
            &format!("root=live:{{base}}/{sq} rd.live.image ip=dhcp"),
        ));
    }
    Some(linux(
        "rhel-installer",
        k,
        vec![i],
        "inst.repo={base} ip=dhcp",
    ))
}

fn opensuse(iso: &Iso) -> Option<Boot> {
    let dir = "boot/x86_64/loader";
    let k = pick(iso, dir, |n| n == "linux")?;
    let i = pick(iso, dir, |n| n == "initrd")?;
    Some(linux("opensuse", k, vec![i], "install={base} ip=dhcp"))
}

/// Alpine: `boot/vmlinuz-<flavor>` + `initramfs-<flavor>` + `modloop-<flavor>`, packages in /apks.
fn alpine(iso: &Iso) -> Option<Boot> {
    if !exists(iso, "/apks") {
        return None;
    }
    let k = pick(iso, "boot", |n| n.starts_with("vmlinuz-"))?;
    let flavor = k
        .rsplit('/')
        .next()?
        .trim_start_matches("vmlinuz-")
        .to_string();
    let i = pick(iso, "boot", |n| n == format!("initramfs-{flavor}"))?;
    Some(linux(
        "alpine",
        k,
        vec![i],
        &format!("ip=dhcp alpine_repo={{base}}/apks modloop={{base}}/boot/modloop-{flavor}"),
    ))
}

fn basename(p: &str) -> &str {
    p.rsplit('/').next().unwrap_or(p)
}

/// iPXE script for one image. `base` = URL of the ISO root, `iso_url` = whole ISO,
/// `nbd` = (server, export name) of the whole ISO.
pub fn script(
    b: &Boot,
    name: &str,
    base: &str,
    iso_url: &str,
    wimboot: &str,
    nbd: (&str, &str),
) -> String {
    let name = name.replace(['\r', '\n'], " ");
    let mut s = format!("#!ipxe\necho AMT Control: arrancando {name} ({})\n", b.kind);
    let fill = |c: &str| {
        c.replace("{base}", base)
            .replace("{iso}", iso_url)
            .replace("{nbd_srv}", nbd.0)
            .replace("{nbd_name}", nbd.1)
    };
    match b.kind.as_str() {
        "sanboot" => s += &format!("sanboot --no-describe {iso_url} || goto fail\n"),
        "windows" => {
            s += &format!("kernel {wimboot} || goto fail\n");
            for (path, n) in [
                ("bootmgr", "bootmgr"),
                ("boot/bcd", "BCD"),
                ("boot/boot.sdi", "boot.sdi"),
                ("sources/boot.wim", "boot.wim"),
            ] {
                s += &format!("initrd {base}/{path} {n} || goto fail\n");
            }
            s += "boot || goto fail\n";
        }
        _ => {
            // EFI-stub kernels pick up iPXE's initrds by name through `initrd=` arguments.
            let names: String = b
                .initrds
                .iter()
                .map(|i| format!(" initrd={}", basename(i)))
                .collect();
            s += &format!(
                "kernel {base}/{}{names} {} || goto fail\n",
                b.kernel,
                fill(&b.cmdline)
            );
            for i in &b.initrds {
                s += &format!("initrd -n {} {base}/{i} || goto fail\n", basename(i));
            }
            s += "boot || goto fail\n";
        }
    }
    s += ":fail\necho Fallo al arrancar la imagen; vuelvo al siguiente dispositivo en 15 s\nsleep 15\nexit 1\n";
    s
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn archiso_http_entry_from_syslinux() {
        let cfg = "LABEL arch64_nbd\nLINUX ::/arch/boot/x86_64/vmlinuz-nbd\n\nLABEL arch64_http\nMENU LABEL x\nLINUX ::/arch/boot/x86_64/vmlinuz-linux-cachyos-lts\nINITRD ::/arch/boot/x86_64/initramfs-linux-cachyos-lts.img\nAPPEND archisobasedir=arch\n";
        let (k, i) = syslinux_http_entry(cfg).unwrap();
        assert_eq!(k, "arch/boot/x86_64/vmlinuz-linux-cachyos-lts");
        assert_eq!(i, ["arch/boot/x86_64/initramfs-linux-cachyos-lts.img"]);
    }

    #[test]
    fn linux_script_has_named_initrds_and_urls() {
        let b = linux(
            "arch",
            "arch/boot/x86_64/vmlinuz".into(),
            vec![
                "arch/boot/intel-ucode.img".into(),
                "arch/boot/x86_64/initramfs.img".into(),
            ],
            "archisobasedir=arch archiso_http_srv={base}/ ip=dhcp",
        );
        let s = script(
            &b,
            "Cachy",
            "http://s/i",
            "http://s/i.iso",
            "http://s/w",
            ("s", "i/k"),
        );
        assert!(s.starts_with("#!ipxe\n"));
        assert!(s.contains("kernel http://s/i/arch/boot/x86_64/vmlinuz initrd=intel-ucode.img initrd=initramfs.img archisobasedir=arch archiso_http_srv=http://s/i/ ip=dhcp"));
        assert!(s.contains("initrd -n initramfs.img http://s/i/arch/boot/x86_64/initramfs.img"));
        let nbd = linux(
            "arch",
            "k".into(),
            vec![],
            "archiso_nbd_srv={nbd_srv} archiso_nbd_name={nbd_name}",
        );
        let s = script(
            &nbd,
            "Omarchy",
            "http://s/i",
            "http://s/i.iso",
            "http://s/w",
            ("10.0.0.1", "img/key"),
        );
        assert!(s.contains("archiso_nbd_srv=10.0.0.1 archiso_nbd_name=img/key"));
    }

    #[test]
    fn unknown_iso_falls_back_to_sanboot() {
        let p = std::env::temp_dir().join(format!("pxe-prof-{}.iso", uuid::Uuid::new_v4()));
        crate::pxe::iso::tests::build_iso(&p);
        let b = detect(&Iso::open(&p).unwrap());
        assert_eq!(b.kind, "sanboot");
        std::fs::remove_file(p).ok();
    }

    /// Manual check: PXE_TEST_ISO=/path/to.iso cargo test detect_real_iso -- --ignored --nocapture
    #[test]
    #[ignore]
    fn detect_real_iso() {
        let p = std::env::var("PXE_TEST_ISO").unwrap();
        let b = detect(&Iso::open(std::path::Path::new(&p)).unwrap());
        println!(
            "{}",
            script(
                &b,
                "test",
                "http://srv/iso",
                "http://srv/image.iso",
                "http://srv/wimboot",
                ("srv", "img/key")
            )
        );
    }
}
