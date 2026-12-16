//! Power state query and control via CIM_PowerManagementService.

use serde::{Deserialize, Serialize};

use super::AmtError;
use super::wsman::{WsmanClient, epr};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum PowerAction {
    On,
    PowerCycle,
    Off,
    Reset,
    GracefulOff,
    GracefulReset,
}

impl PowerAction {
    pub fn cim_state(self) -> u32 {
        match self {
            PowerAction::On => 2,
            PowerAction::PowerCycle => 5,
            PowerAction::Off => 8,
            PowerAction::Reset => 10,
            PowerAction::GracefulOff => 12,
            PowerAction::GracefulReset => 14,
        }
    }

    pub fn from_cim(v: u32) -> Option<Self> {
        Some(match v {
            2 => PowerAction::On,
            5 => PowerAction::PowerCycle,
            8 => PowerAction::Off,
            10 => PowerAction::Reset,
            12 => PowerAction::GracefulOff,
            14 => PowerAction::GracefulReset,
            _ => return None,
        })
    }

    pub fn is_destructive(self) -> bool {
        !matches!(self, PowerAction::On)
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum PowerState {
    On,
    Sleep,
    Hibernate,
    Off,
    Unknown,
}

impl PowerState {
    pub fn from_cim(v: u32) -> Self {
        match v {
            2 => PowerState::On,
            3 | 4 => PowerState::Sleep,
            7 => PowerState::Hibernate,
            6 | 8 | 9 | 12 | 13 => PowerState::Off,
            _ => PowerState::Unknown,
        }
    }
}

#[derive(Debug, Clone, Serialize)]
pub struct PowerInfo {
    pub state: PowerState,
    pub cim_state: u32,
    /// Actions the firmware currently accepts (from AvailableRequestedPowerStates).
    pub available: Vec<PowerAction>,
}

pub async fn query(c: &WsmanClient) -> Result<PowerInfo, AmtError> {
    let r = c.get("CIM_AssociatedPowerManagementService", &[]).await?;
    let cim_state = r.u32_of("PowerState").unwrap_or(0);
    let available = r
        .children_named("AvailableRequestedPowerStates")
        .filter_map(|e| e.text.trim().parse().ok())
        .filter_map(PowerAction::from_cim)
        .collect();
    Ok(PowerInfo {
        state: PowerState::from_cim(cim_state),
        cim_state,
        available,
    })
}

pub async fn request(c: &WsmanClient, action: PowerAction) -> Result<(), AmtError> {
    let params = format!(
        "<h:PowerState>{}</h:PowerState><h:ManagedElement>{}</h:ManagedElement>",
        action.cim_state(),
        epr(
            "CIM_ComputerSystem",
            &[
                ("CreationClassName", "CIM_ComputerSystem"),
                ("Name", "ManagedSystem")
            ]
        )
    );
    c.invoke(
        "CIM_PowerManagementService",
        "RequestPowerStateChange",
        &[
            ("CreationClassName", "CIM_PowerManagementService"),
            ("Name", "Intel(r) AMT Power Management Service"),
            ("SystemCreationClassName", "CIM_ComputerSystem"),
            ("SystemName", "Intel(r) AMT"),
        ],
        &params,
    )
    .await?;
    Ok(())
}
