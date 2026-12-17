//! Capability discovery (provisioning mode, consent, redirection/KVM state) and KVM enablement.

use serde::Serialize;

use super::AmtError;
use super::boot::{self, BootCaps};
use super::power::{self, PowerInfo};
use super::wsman::WsmanClient;

#[derive(Debug, Clone, Serialize)]
pub struct Capabilities {
    pub amt_version: Option<String>,
    /// 1 = ACM (admin control), 4 = CCM (client control).
    pub provisioning_mode: Option<u32>,
    pub provisioning_mode_name: String,
    pub provisioning_state: Option<u32>,
    /// 0 none, 1 KVM only, 0xFFFFFFFF all redirection requires user consent.
    pub opt_in_required: Option<u32>,
    pub redirection_listener: bool,
    pub sol_enabled: bool,
    pub ider_enabled: bool,
    pub kvm_enabled: bool,
    pub kvm_enabled_by_mebx: Option<bool>,
    pub kvm_port_5900: Option<bool>,
    pub kvm_session_timeout_min: Option<u32>,
    pub boot: BootCaps,
    pub power: Option<PowerInfo>,
    /// Human-readable notes about what is missing (e.g. MEBx changes needed).
    pub notes: Vec<String>,
}

pub async fn discover(c: &WsmanClient) -> Result<Capabilities, AmtError> {
    // Fail fast on auth/offline with the first call, then tolerate per-resource gaps.
    let setup = c.get("AMT_SetupAndConfigurationService", &[]).await?;
    let mode = setup.u32_of("ProvisioningMode");
    let mut notes = Vec::new();

    let amt_version = amt_version(c).await.ok().flatten();
    let opt_in = c.get("IPS_OptInService", &[]).await.ok();
    let redir = c.get("AMT_RedirectionService", &[]).await.ok();
    let kvm_sap = c.get("CIM_KVMRedirectionSAP", &[]).await.ok();
    let kvm_set = c.get("IPS_KVMRedirectionSettingData", &[]).await.ok();
    let boot = boot::capabilities(c).await.unwrap_or_default();
    let power = power::query(c).await.ok();

    let redir_state = redir
        .as_ref()
        .and_then(|r| r.u32_of("EnabledState"))
        .unwrap_or(32768);
    let listener = redir
        .as_ref()
        .and_then(|r| r.bool_of("ListenerEnabled"))
        .unwrap_or(false);
    // CIM_KVMRedirectionSAP EnabledState: 2 enabled, 6 enabled-but-offline (no session), 3 disabled.
    let kvm_state = kvm_sap.as_ref().and_then(|k| k.u32_of("EnabledState"));
    let kvm_enabled = matches!(kvm_state, Some(2) | Some(6));
    let by_mebx = kvm_set.as_ref().and_then(|k| k.bool_of("EnabledByMEBx"));

    if kvm_sap.is_none() {
        notes.push("Este firmware no expone KVM (CIM_KVMRedirectionSAP no disponible).".into());
    } else if by_mebx == Some(false) {
        notes.push("KVM está deshabilitado en MEBx: entra en MEBx (Ctrl+P en el arranque) > Intel AMT Configuration > User Consent / KVM Feature Selection y actívalo.".into());
    }
    if !listener {
        notes.push(
            "El listener de redirección (TCP 16994/16995) está apagado; 'Activar KVM' lo enciende."
                .into(),
        );
    }
    if mode == Some(4) {
        notes.push("Modo CCM: AMT exige consentimiento del usuario (código en pantalla) para KVM y algunas operaciones.".into());
    }

    Ok(Capabilities {
        amt_version,
        provisioning_mode: mode,
        provisioning_mode_name: match mode {
            Some(1) => "ACM".into(),
            Some(4) => "CCM".into(),
            Some(m) => format!("modo {m}"),
            None => "desconocido".into(),
        },
        provisioning_state: setup.u32_of("ProvisioningState"),
        opt_in_required: opt_in.as_ref().and_then(|o| o.u32_of("OptInRequired")),
        redirection_listener: listener,
        sol_enabled: redir_state == 32770 || redir_state == 32771,
        ider_enabled: redir_state == 32769 || redir_state == 32771,
        kvm_enabled,
        kvm_enabled_by_mebx: by_mebx,
        kvm_port_5900: kvm_set
            .as_ref()
            .and_then(|k| k.bool_of("Is5900PortEnabled")),
        kvm_session_timeout_min: kvm_set.as_ref().and_then(|k| k.u32_of("SessionTimeout")),
        boot,
        power,
        notes,
    })
}

/// AMT firmware version from CIM_SoftwareIdentity (InstanceID "AMT").
pub async fn amt_version(c: &WsmanClient) -> Result<Option<String>, AmtError> {
    let all = c.enumerate("CIM_SoftwareIdentity").await?;
    Ok(all
        .iter()
        .find(|e| e.text_of("InstanceID") == Some("AMT"))
        .and_then(|e| e.text_of("VersionString"))
        .map(String::from))
}

/// Enable the redirection listener with SOL+IDER, then KVM. Verifies the result.
pub async fn enable_redirection(c: &WsmanClient) -> Result<Capabilities, AmtError> {
    let before = discover(c).await?;
    if before.kvm_enabled_by_mebx == Some(false) {
        return Err(AmtError::Unsupported(
            "KVM deshabilitado en MEBx; requiere cambio presencial".into(),
        ));
    }

    // AMT_RedirectionService: 32771 = IDER + SOL enabled; ListenerEnabled opens 16994/16995.
    if !before.redirection_listener || !before.sol_enabled || !before.ider_enabled {
        c.invoke(
            "AMT_RedirectionService",
            "RequestStateChange",
            &[],
            "<h:RequestedState>32771</h:RequestedState>",
        )
        .await?;
        let mut r = c.get("AMT_RedirectionService", &[]).await?;
        if r.bool_of("ListenerEnabled") != Some(true) {
            r.set_text("ListenerEnabled", "true");
            c.put("AMT_RedirectionService", &[], &r).await?;
        }
    }

    if !before.kvm_enabled {
        c.invoke(
            "CIM_KVMRedirectionSAP",
            "RequestStateChange",
            &[],
            "<h:RequestedState>2</h:RequestedState>",
        )
        .await?;
    }

    let after = discover(c).await?;
    if !after.redirection_listener || !after.kvm_enabled {
        return Err(AmtError::Protocol(format!(
            "AMT aceptó la activación pero el estado no cambió (listener={}, kvm={})",
            after.redirection_listener, after.kvm_enabled
        )));
    }
    Ok(after)
}

/// Changes to AMT's own configuration; `None` leaves a setting as it is.
#[derive(Debug, Default, Clone, serde::Deserialize)]
pub struct AmtConfig {
    pub sol: Option<bool>,
    pub ider: Option<bool>,
    pub kvm: Option<bool>,
    /// User consent: "none" | "kvm" | "all".
    pub opt_in: Option<String>,
    /// KVM session timeout in minutes (1–65535).
    pub kvm_session_timeout_min: Option<u32>,
}

fn opt_in_value(s: &str) -> Option<u32> {
    match s {
        "none" => Some(0),
        "kvm" => Some(1),
        "all" => Some(0xFFFF_FFFF),
        _ => None,
    }
}

/// Apply `cfg`, then read everything back and check AMT kept each requested value.
pub async fn configure(c: &WsmanClient, cfg: &AmtConfig) -> Result<Capabilities, AmtError> {
    let opt_in = match cfg.opt_in.as_deref() {
        Some(s) => Some(
            opt_in_value(s)
                .ok_or_else(|| AmtError::Unsupported(format!("consentimiento desconocido: {s}")))?,
        ),
        None => None,
    };
    if let Some(t) = cfg.kvm_session_timeout_min
        && !(1..=65535).contains(&t)
    {
        return Err(AmtError::Unsupported(
            "el tiempo de sesión KVM va de 1 a 65535 minutos".into(),
        ));
    }
    let before = discover(c).await?;

    if opt_in.is_some_and(|v| Some(v) != before.opt_in_required) {
        if before.provisioning_mode == Some(4) {
            return Err(AmtError::Unsupported(
                "en modo CCM AMT exige siempre consentimiento; solo en ACM se puede cambiar".into(),
            ));
        }
        let mut o = c.get("IPS_OptInService", &[]).await?;
        o.set_text("OptInRequired", &opt_in.unwrap_or_default().to_string());
        c.put("IPS_OptInService", &[], &o).await?;
    }

    let sol = cfg.sol.unwrap_or(before.sol_enabled);
    let ider = cfg.ider.unwrap_or(before.ider_enabled);
    if sol != before.sol_enabled || ider != before.ider_enabled {
        // 32768 none, +1 IDER, +2 SOL.
        let state = 32768 + u32::from(ider) + 2 * u32::from(sol);
        c.invoke(
            "AMT_RedirectionService",
            "RequestStateChange",
            &[],
            &format!("<h:RequestedState>{state}</h:RequestedState>"),
        )
        .await?;
    }
    let want_kvm = cfg.kvm.unwrap_or(before.kvm_enabled);
    // The listener carries SOL, IDE-R and Intel-port KVM: keep it on while any of them is on.
    let want_listener = sol || ider || want_kvm;
    if want_listener != before.redirection_listener {
        let mut r = c.get("AMT_RedirectionService", &[]).await?;
        r.set_text("ListenerEnabled", &want_listener.to_string());
        c.put("AMT_RedirectionService", &[], &r).await?;
    }
    if want_kvm != before.kvm_enabled {
        if want_kvm && before.kvm_enabled_by_mebx == Some(false) {
            return Err(AmtError::Unsupported(
                "KVM deshabilitado en MEBx; requiere cambio presencial".into(),
            ));
        }
        c.invoke(
            "CIM_KVMRedirectionSAP",
            "RequestStateChange",
            &[],
            &format!(
                "<h:RequestedState>{}</h:RequestedState>",
                if want_kvm { 2 } else { 3 }
            ),
        )
        .await?;
    }
    if let Some(t) = cfg.kvm_session_timeout_min
        && Some(t) != before.kvm_session_timeout_min
    {
        let mut k = c.get("IPS_KVMRedirectionSettingData", &[]).await?;
        k.set_text("SessionTimeout", &t.to_string());
        c.put("IPS_KVMRedirectionSettingData", &[], &k).await?;
    }

    let after = discover(c).await?;
    let mut wrong = Vec::new();
    if after.sol_enabled != sol {
        wrong.push("SOL");
    }
    if after.ider_enabled != ider {
        wrong.push("IDE-R");
    }
    if after.kvm_enabled != want_kvm {
        wrong.push("KVM");
    }
    if opt_in.is_some() && after.opt_in_required != opt_in {
        wrong.push("consentimiento");
    }
    if cfg.kvm_session_timeout_min.is_some()
        && after.kvm_session_timeout_min != cfg.kvm_session_timeout_min
    {
        wrong.push("tiempo de sesión KVM");
    }
    if !wrong.is_empty() {
        return Err(AmtError::Protocol(format!(
            "AMT aceptó los cambios pero no se aplicaron: {}",
            wrong.join(", ")
        )));
    }
    Ok(after)
}

#[cfg(test)]
mod tests {
    #[test]
    fn opt_in_values() {
        assert_eq!(super::opt_in_value("none"), Some(0));
        assert_eq!(super::opt_in_value("kvm"), Some(1));
        assert_eq!(super::opt_in_value("all"), Some(u32::MAX));
        assert_eq!(super::opt_in_value("x"), None);
    }
}
