//! Hardware inventory from CIM/AMT classes. Missing data stays `None` ("No disponible"), never invented.

use serde::{Deserialize, Serialize};

use super::AmtError;
use super::wsman::WsmanClient;
use super::xml::Element;

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct Inventory {
    pub manufacturer: Option<String>,
    pub model: Option<String>,
    pub serial: Option<String>,
    pub board: Option<String>,
    pub cpu: Option<String>,
    pub cpu_max_mhz: Option<u32>,
    pub memory: Vec<MemoryModule>,
    pub memory_total_mb: Option<u64>,
    pub bios_vendor: Option<String>,
    pub bios_version: Option<String>,
    pub bios_date: Option<String>,
    pub me_version: Option<String>,
    pub amt_version: Option<String>,
    pub network: Vec<NetworkPort>,
    pub disks: Vec<Disk>,
    /// Classes the firmware refused or did not expose.
    pub unavailable: Vec<String>,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct MemoryModule {
    pub slot: Option<String>,
    pub capacity_mb: Option<u64>,
    pub speed_mhz: Option<u32>,
    pub manufacturer: Option<String>,
    pub part_number: Option<String>,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct NetworkPort {
    pub name: Option<String>,
    pub mac: Option<String>,
    pub ip: Option<String>,
    pub dhcp: Option<bool>,
    pub link_up: Option<bool>,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct Disk {
    pub model: Option<String>,
    pub serial: Option<String>,
    pub capacity_gb: Option<f64>,
}

fn s(e: &Element, n: &str) -> Option<String> {
    e.text_of(n)
        .filter(|v| !v.is_empty() && *v != "Not Specified" && *v != "To Be Filled By O.E.M.")
        .map(String::from)
}

pub async fn collect(c: &WsmanClient) -> Result<Inventory, AmtError> {
    let mut inv = Inventory::default();
    // First call surfaces auth/offline errors; the rest degrade to "unavailable".
    let sw = c.enumerate("CIM_SoftwareIdentity").await?;
    for e in &sw {
        match e.text_of("InstanceID") {
            Some("AMT") => inv.amt_version = s(e, "VersionString"),
            Some("Flash") => inv.me_version = s(e, "VersionString"),
            _ => {}
        }
    }

    macro_rules! try_enum {
        ($class:expr) => {
            match c.enumerate($class).await {
                Ok(v) => v,
                Err(e @ (AmtError::Offline | AmtError::Timeout | AmtError::Auth)) => return Err(e),
                Err(_) => {
                    inv.unavailable.push($class.to_string());
                    Vec::new()
                }
            }
        };
    }

    if let Some(ch) = try_enum!("CIM_Chassis").first() {
        inv.manufacturer = s(ch, "Manufacturer");
        inv.model = s(ch, "Model");
        inv.serial = s(ch, "SerialNumber");
    }
    if let Some(card) = try_enum!("CIM_Card").first() {
        inv.board = match (s(card, "Manufacturer"), s(card, "Model")) {
            (Some(m), Some(md)) => Some(format!("{m} {md}")),
            (a, b) => a.or(b),
        };
        if inv.manufacturer.is_none() {
            inv.manufacturer = s(card, "Manufacturer");
        }
    }
    for chip in try_enum!("CIM_Chip") {
        // CIM_Chip enumeration also returns memory chips (subclasses); the CPU is tagged "CPU n".
        let is_cpu = chip.name == "CIM_Chip"
            && (chip.text_of("Tag").is_some_and(|t| t.starts_with("CPU"))
                || chip
                    .text_of("ElementName")
                    .is_some_and(|n| n.contains("Processor")));
        if is_cpu && inv.cpu.is_none() {
            inv.cpu = s(&chip, "Version");
        }
    }
    if let Some(p) = try_enum!("CIM_Processor").first() {
        inv.cpu_max_mhz = p.u32_of("MaxClockSpeed");
    }
    for m in try_enum!("CIM_PhysicalMemory") {
        let cap = m
            .text_of("Capacity")
            .and_then(|v| v.parse::<u64>().ok())
            .map(|b| b / 1024 / 1024);
        inv.memory.push(MemoryModule {
            slot: s(&m, "BankLabel").or_else(|| s(&m, "ElementName")),
            capacity_mb: cap,
            speed_mhz: m.u32_of("Speed").filter(|v| *v > 0),
            manufacturer: s(&m, "Manufacturer"),
            part_number: s(&m, "PartNumber"),
        });
    }
    let total: u64 = inv.memory.iter().filter_map(|m| m.capacity_mb).sum();
    inv.memory_total_mb = (total > 0).then_some(total);
    if let Some(b) = try_enum!("CIM_BIOSElement").first() {
        inv.bios_vendor = s(b, "Manufacturer");
        inv.bios_version = s(b, "Version");
        inv.bios_date = b
            .find("Datetime")
            .map(|d| d.text.trim().to_string())
            .filter(|d| !d.is_empty());
    }
    for p in try_enum!("AMT_EthernetPortSettings") {
        inv.network.push(NetworkPort {
            name: s(&p, "ElementName"),
            mac: s(&p, "MACAddress"),
            ip: s(&p, "IPAddress"),
            dhcp: p.bool_of("DHCPEnabled"),
            link_up: p.bool_of("LinkIsUp"),
        });
    }
    for d in try_enum!("CIM_MediaAccessDevice") {
        let cap = d
            .text_of("MaxMediaSize")
            .and_then(|v| v.parse::<f64>().ok())
            .map(|kb| (kb / 1_000_000.0 * 10.0).round() / 10.0);
        inv.disks.push(Disk {
            model: s(&d, "ElementName"),
            serial: s(&d, "DeviceID"),
            capacity_gb: cap,
        });
    }
    Ok(inv)
}
