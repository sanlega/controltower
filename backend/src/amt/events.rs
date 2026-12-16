//! AMT firmware event log (AMT_MessageLog), decoded from the 21-byte PET-style records.

use base64::Engine;
use serde::Serialize;

use super::AmtError;
use super::wsman::WsmanClient;

#[derive(Debug, Clone, Serialize)]
pub struct AmtEvent {
    /// Unix seconds (AMT clock, UTC).
    pub time: u32,
    pub severity: &'static str,
    pub entity: String,
    pub sensor_type: u8,
    pub event_type: u8,
    pub offset: u8,
    pub description: String,
    pub data: String,
}

const MSG_LOG_SEL: &[(&str, &str)] = &[
    ("CreationClassName", "AMT_MessageLog"),
    ("Name", "Intel(r) AMT:MessageLog 1"),
];

pub async fn read(c: &WsmanClient, max: usize) -> Result<Vec<AmtEvent>, AmtError> {
    let r = match c
        .invoke("AMT_MessageLog", "PositionToFirstRecord", MSG_LOG_SEL, "")
        .await
    {
        Ok(r) => r,
        // AMT answers 2 when the log has no records (verified on AMT 11.8).
        Err(AmtError::ReturnValue { code: 2, .. }) => return Ok(Vec::new()),
        Err(e) => return Err(e),
    };
    let mut iter = r.text_of("IterationIdentifier").unwrap_or("1").to_string();
    let mut out = Vec::new();
    while out.len() < max {
        let p = format!(
            "<h:IterationIdentifier>{iter}</h:IterationIdentifier><h:MaxReadRecords>390</h:MaxReadRecords>"
        );
        let r = c
            .invoke("AMT_MessageLog", "GetRecords", MSG_LOG_SEL, &p)
            .await?;
        let recs = r.children_named("RecordArray").filter_map(|e| {
            base64::engine::general_purpose::STANDARD
                .decode(e.text.trim())
                .ok()
        });
        for rec in recs {
            if let Some(ev) = decode(&rec) {
                out.push(ev);
            }
        }
        if r.bool_of("NoMoreRecords").unwrap_or(true) {
            break;
        }
        match r.text_of("IterationIdentifier") {
            Some(i) if i != iter => iter = i.to_string(),
            _ => break,
        }
    }
    out.sort_by_key(|e| std::cmp::Reverse(e.time));
    out.truncate(max);
    Ok(out)
}

pub fn decode(r: &[u8]) -> Option<AmtEvent> {
    if r.len() < 21 {
        return None;
    }
    let time = u32::from_le_bytes([r[0], r[1], r[2], r[3]]);
    let (sensor_type, event_type, offset, severity, entity) = (r[5], r[6], r[7], r[9], r[11]);
    let data = &r[13..21];
    Some(AmtEvent {
        time,
        severity: match severity {
            1 => "monitor",
            2 => "information",
            4 => "ok",
            8 => "non_critical",
            16 => "critical",
            32 => "non_recoverable",
            _ => "unspecified",
        },
        entity: entity_name(entity),
        sensor_type,
        event_type,
        offset,
        description: describe(sensor_type, event_type, offset, data),
        data: hex::encode(data),
    })
}

fn entity_name(e: u8) -> String {
    match e {
        3 => "Processor".into(),
        7 => "System board".into(),
        11 => "Add-in card".into(),
        23 => "System chassis".into(),
        32 => "Memory module".into(),
        34 => "BIOS".into(),
        35 => "Operating system".into(),
        36 => "System bus".into(),
        37 => "Intel AMT".into(),
        38 => "Intel ME".into(),
        n => format!("Entidad {n}"),
    }
}

fn describe(sensor: u8, etype: u8, offset: u8, data: &[u8]) -> String {
    match (sensor, offset & 0x0f) {
        // System Firmware Progress / Error (IPMI sensor type 0x0F)
        (15, 0) => format!(
            "Error de firmware del sistema (código {:#04x})",
            data.get(1).copied().unwrap_or(0)
        ),
        (15, 1) => "Bloqueo del firmware del sistema".into(),
        (15, 2) => format!(
            "Progreso del firmware: {}",
            progress(data.get(1).copied().unwrap_or(0))
        ),
        (5, _) => "Intrusión en el chasis".into(),
        (6, _) => "Violación de seguridad de la plataforma".into(),
        (18, _) if etype == 0x6f => "Evento de sistema (arranque/reinicio)".into(),
        (29, _) => "Inicio del sistema".into(),
        (34, _) => "Estado de energía ACPI".into(),
        (36, _) => "Evento de watchdog/agente".into(),
        _ => format!("Sensor {sensor:#04x}, tipo {etype:#04x}, offset {offset:#04x}"),
    }
}

fn progress(code: u8) -> &'static str {
    match code {
        0x01 => "inicializando memoria",
        0x02 => "inicializando disco duro",
        0x03 => "inicializando procesador secundario",
        0x04 => "autenticación de usuario",
        0x05 => "entrando en setup",
        0x06 => "inicializando USB",
        0x07 => "inicializando PCI",
        0x08 => "inicializando option ROM",
        0x09 => "inicializando vídeo",
        0x0a => "inicializando caché",
        0x0c => "inicializando teclado",
        0x0d => "inicializando controladora integrada",
        0x13 => "iniciando arranque del SO",
        0x14 => "inicializando procesador",
        _ => "otro",
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn decodes_record() {
        let mut r = [0u8; 21];
        r[0..4].copy_from_slice(&1_700_000_000u32.to_le_bytes());
        r[5] = 15;
        r[6] = 0x6f;
        r[7] = 2;
        r[9] = 2;
        r[11] = 34;
        r[14] = 0x09;
        let e = super::decode(&r).unwrap();
        assert_eq!(e.time, 1_700_000_000);
        assert_eq!(e.entity, "BIOS");
        assert!(e.description.contains("vídeo"));
    }
}
