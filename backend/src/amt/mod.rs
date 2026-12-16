//! Intel AMT management over WS-Man.

pub mod boot;
pub mod capabilities;
pub mod digest;
pub mod events;
pub mod inventory;
pub mod power;
pub mod wsman;
pub mod xml;

pub use wsman::WsmanClient;

#[derive(Debug, thiserror::Error)]
pub enum AmtError {
    #[error("tiempo de espera agotado")]
    Timeout,
    #[error("AMT no responde (sin conexión)")]
    Offline,
    #[error("credenciales AMT incorrectas")]
    Auth,
    #[error("error de protocolo: {0}")]
    Protocol(String),
    #[error("fallo SOAP en {class}: {code} ({reason})")]
    Fault {
        class: String,
        code: String,
        reason: String,
    },
    #[error("{method} devolvió ReturnValue={code} ({})", return_value_meaning(*.code))]
    ReturnValue { method: String, code: u32 },
    #[error("no soportado por este firmware: {0}")]
    Unsupported(String),
    #[error("destino bloqueado por la política de red: {0}")]
    Policy(String),
}

impl AmtError {
    /// Stable, sanitised code for audit logs and the API.
    pub fn code(&self) -> &'static str {
        match self {
            AmtError::Timeout => "timeout",
            AmtError::Offline => "offline",
            AmtError::Auth => "auth_failed",
            AmtError::Protocol(_) => "protocol_error",
            AmtError::Fault { .. } => "soap_fault",
            AmtError::ReturnValue { .. } => "return_value",
            AmtError::Unsupported(_) => "unsupported",
            AmtError::Policy(_) => "network_policy",
        }
    }
}

/// Common CIM / AMT method return codes.
pub fn return_value_meaning(code: u32) -> &'static str {
    match code {
        0 => "completado",
        1 => "no soportado",
        2 => "error desconocido / fallo",
        3 => "tiempo agotado",
        4 => "fallo",
        5 => "parámetro inválido",
        6 => "en uso",
        7 => "transición de estado no válida",
        16 => "no permitido",
        36 => "parámetro inválido (AMT)",
        38 => "no permitido (AMT)",
        2058 => "permiso denegado / requiere consentimiento",
        4096 => "método iniciado (asíncrono)",
        _ => "código no documentado",
    }
}
