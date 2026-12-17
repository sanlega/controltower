//! BootManager: next-boot overrides via AMT_BootSettingData, CIM_BootConfigSetting and CIM_BootService.
//!
//! Sequence (same as MeshCommander/DMT): Put AMT_BootSettingData -> ChangeBootOrder ->
//! SetBootConfigRole(Role=1) -> power on/reset. Acceptance by AMT does not mean the
//! machine has finished booting into the target.

use serde::{Deserialize, Serialize};

use super::AmtError;
use super::wsman::{WsmanClient, epr};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum BootTarget {
    /// Clear all overrides: normal boot.
    Normal,
    Bios,
    Pxe,
    HardDrive,
    Optical,
    /// Boot from the AMT virtual CD (USB-R / IDE-R session must be active).
    VirtualMedia,
    /// Boot from the AMT virtual removable disk (IMG mounted).
    VirtualFloppy,
}

#[derive(Debug, Clone, Default, Serialize)]
pub struct BootCaps {
    pub bios_setup: bool,
    pub pxe: bool,
    pub hard_drive: bool,
    pub optical: bool,
    pub ider: bool,
    pub sol: bool,
}

impl BootCaps {
    pub fn supports(&self, t: BootTarget) -> bool {
        match t {
            BootTarget::Normal => true,
            BootTarget::Bios => self.bios_setup,
            BootTarget::Pxe => self.pxe,
            BootTarget::HardDrive => self.hard_drive,
            BootTarget::Optical => self.optical,
            BootTarget::VirtualMedia | BootTarget::VirtualFloppy => self.ider,
        }
    }
}

pub async fn capabilities(c: &WsmanClient) -> Result<BootCaps, AmtError> {
    let r = c.get("AMT_BootCapabilities", &[]).await?;
    let b = |n| r.bool_of(n).unwrap_or(false);
    Ok(BootCaps {
        bios_setup: b("BIOSSetup"),
        pxe: b("ForcePXEBoot"),
        hard_drive: b("ForceHardDriveBoot"),
        optical: b("ForceCDorDVDBoot"),
        ider: b("IDER"),
        sol: b("SOL"),
    })
}

/// Extra next-boot flags.
#[derive(Debug, Clone, Copy, Default, Deserialize)]
pub struct BootOptions {
    /// Redirect BIOS/boot text to the SOL console. None = on for BIOS setup and virtual media when SOL is available.
    #[serde(default)]
    pub use_sol: Option<bool>,
    /// ForcedProgressEvents: BIOS reports boot progress to AMT's event log.
    #[serde(default)]
    pub progress_events: bool,
}

impl BootOptions {
    pub fn resolve_use_sol(&self, target: BootTarget, caps: &BootCaps) -> Result<bool, AmtError> {
        let vm = matches!(target, BootTarget::VirtualMedia | BootTarget::VirtualFloppy);
        match self.use_sol {
            Some(true) if !caps.sol => {
                Err(AmtError::Unsupported("consola SOL en el arranque".into()))
            }
            Some(v) => Ok(v && target != BootTarget::Normal),
            None => Ok((vm || target == BootTarget::Bios) && caps.sol),
        }
    }
}

const BOOT_SETTING_SEL: &[(&str, &str)] = &[("InstanceID", "Intel(r) AMT:BootSettingData 0")];
const BOOT_CONFIG_SEL: &[(&str, &str)] = &[("InstanceID", "Intel(r) AMT: Boot Configuration 0")];
/// Read-only fields on newer firmware; including them in a Put makes AMT reject it.
const READ_ONLY: &[&str] = &[
    "WinREBootEnabled",
    "UEFILocalPBABootEnabled",
    "UEFIHTTPSBootEnabled",
    "SecureBootControlEnabled",
    "BootguardStatus",
    "OptionsCleared",
    "BIOSLastStatus",
    "UefiBootParametersArray",
    "UefiBootNumberOfParams",
    "RPEEnabled",
    "RSEPassword",
    "PlatformErase",
];

#[derive(Debug, Clone, Serialize)]
pub struct BootSettings {
    pub bios_setup: bool,
    pub bios_pause: bool,
    pub use_ider: bool,
    pub ider_boot_device: u32,
    pub use_sol: bool,
    pub progress_events: bool,
}

pub async fn current(c: &WsmanClient) -> Result<BootSettings, AmtError> {
    let r = c.get("AMT_BootSettingData", BOOT_SETTING_SEL).await?;
    Ok(BootSettings {
        bios_setup: r.bool_of("BIOSSetup").unwrap_or(false),
        bios_pause: r.bool_of("BIOSPause").unwrap_or(false),
        use_ider: r.bool_of("UseIDER").unwrap_or(false),
        ider_boot_device: r.u32_of("IDERBootDevice").unwrap_or(0),
        use_sol: r.bool_of("UseSOL").unwrap_or(false),
        progress_events: r.bool_of("ForcedProgressEvents").unwrap_or(false),
    })
}

/// Configure the next boot. Does not change power state. Returns whether UseSOL was set.
pub async fn configure(
    c: &WsmanClient,
    target: BootTarget,
    caps: &BootCaps,
    opts: BootOptions,
) -> Result<bool, AmtError> {
    if !caps.supports(target) {
        return Err(AmtError::Unsupported(format!("arranque {target:?}")));
    }
    let use_sol = opts.resolve_use_sol(target, caps)?;
    let progress = opts.progress_events && target != BootTarget::Normal;
    // 1. Read + rewrite AMT_BootSettingData with only the flags this target needs (no mixing).
    let mut s = c.get("AMT_BootSettingData", BOOT_SETTING_SEL).await?;
    for f in READ_ONLY {
        s.remove_children(f);
    }
    let vm = matches!(target, BootTarget::VirtualMedia | BootTarget::VirtualFloppy);
    let flags: &[(&str, String)] = &[
        ("BIOSPause", "false".into()),
        ("BIOSSetup", (target == BootTarget::Bios).to_string()),
        ("BootMediaIndex", "0".into()),
        ("ConfigurationDataReset", "false".into()),
        ("FirmwareVerbosity", "0".into()),
        ("ForcedProgressEvents", progress.to_string()),
        (
            "IDERBootDevice",
            if target == BootTarget::VirtualMedia {
                "1"
            } else {
                "0"
            }
            .into(),
        ),
        ("LockKeyboard", "false".into()),
        ("LockPowerButton", "false".into()),
        ("LockResetButton", "false".into()),
        ("LockSleepButton", "false".into()),
        ("ReflashBIOS", "false".into()),
        ("SecureErase", "false".into()),
        ("UseIDER", vm.to_string()),
        ("UseSOL", use_sol.to_string()),
        ("UseSafeMode", "false".into()),
        ("UserPasswordBypass", "false".into()),
    ];
    for (k, v) in flags {
        s.set_text(k, v);
    }
    c.put("AMT_BootSettingData", BOOT_SETTING_SEL, &s).await?;

    // 2. Boot source order: one forced source, or empty for BIOS/normal/virtual media.
    let source = match target {
        BootTarget::Pxe => Some("Intel(r) AMT: Force PXE Boot"),
        BootTarget::HardDrive => Some("Intel(r) AMT: Force Hard-drive Boot"),
        BootTarget::Optical => Some("Intel(r) AMT: Force CD/DVD Boot"),
        _ => None,
    };
    let params = source
        .map(|id| {
            format!(
                "<h:Source>{}</h:Source>",
                epr("CIM_BootSourceSetting", &[("InstanceID", id)])
            )
        })
        .unwrap_or_default();
    c.invoke(
        "CIM_BootConfigSetting",
        "ChangeBootOrder",
        BOOT_CONFIG_SEL,
        &params,
    )
    .await?;

    // 3. Make that configuration the one used for the next boot (Role 1 = IsNext).
    let role = if target == BootTarget::Normal {
        32768
    } else {
        1
    };
    let params = format!(
        "<h:BootConfigSetting>{}</h:BootConfigSetting><h:Role>{role}</h:Role>",
        epr("CIM_BootConfigSetting", BOOT_CONFIG_SEL)
    );
    let r = c
        .invoke(
            "CIM_BootService",
            "SetBootConfigRole",
            &[
                ("CreationClassName", "CIM_BootService"),
                ("Name", "Intel(r) AMT Boot Service"),
                ("SystemCreationClassName", "CIM_ComputerSystem"),
                ("SystemName", "Intel(r) AMT"),
            ],
            &params,
        )
        .await;
    // Role 32768 ("not next") is optional on some firmware; clearing the flags is what matters.
    if target == BootTarget::Normal {
        if let Err(e) = r {
            tracing::debug!(error = %e, "SetBootConfigRole(32768) rechazado; se ignora al limpiar");
        }
    } else {
        r?;
    }

    // 4. Verify what AMT stored.
    let now = current(c).await?;
    let ok = match target {
        BootTarget::Bios => now.bios_setup && !now.use_ider,
        BootTarget::VirtualMedia | BootTarget::VirtualFloppy => now.use_ider && !now.bios_setup,
        _ => !now.bios_setup && !now.use_ider,
    };
    if !ok || now.use_sol != use_sol || now.progress_events != progress {
        return Err(AmtError::Protocol(format!(
            "AMT aceptó la configuración {target:?} pero no quedó aplicada"
        )));
    }
    Ok(use_sol)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn use_sol_defaults_and_validation() {
        let sol = BootCaps {
            ider: true,
            sol: true,
            ..Default::default()
        };
        let no_sol = BootCaps {
            ider: true,
            ..Default::default()
        };
        let d = BootOptions::default();
        assert!(d.resolve_use_sol(BootTarget::VirtualMedia, &sol).unwrap());
        assert!(
            !d.resolve_use_sol(BootTarget::VirtualMedia, &no_sol)
                .unwrap()
        );
        assert!(!d.resolve_use_sol(BootTarget::Pxe, &sol).unwrap());
        assert!(d.resolve_use_sol(BootTarget::Bios, &sol).unwrap());
        assert!(!d.resolve_use_sol(BootTarget::Bios, &no_sol).unwrap());
        let on = BootOptions {
            use_sol: Some(true),
            ..d
        };
        assert!(on.resolve_use_sol(BootTarget::Bios, &sol).unwrap());
        assert!(!on.resolve_use_sol(BootTarget::Normal, &sol).unwrap());
        assert!(on.resolve_use_sol(BootTarget::Bios, &no_sol).is_err());
        let off = BootOptions {
            use_sol: Some(false),
            ..d
        };
        assert!(!off.resolve_use_sol(BootTarget::VirtualMedia, &sol).unwrap());
    }
}
