//! Wake-on-LAN: power on a machine whose AMT is unreachable (or a host without AMT power control).

use std::net::{IpAddr, Ipv4Addr, SocketAddr};

use axum::Json;
use axum::extract::{Path, State};
use serde_json::{Value, json};

use crate::app::AppState;
use crate::audit;
use crate::auth::AuthUser;
use crate::error::{ApiError, ApiResult};

/// "aa:bb:cc:dd:ee:ff" / "aa-bb-…" / "aabbccddeeff" -> bytes.
pub fn parse_mac(s: &str) -> Option<[u8; 6]> {
    let hex: String = s
        .chars()
        .filter(|c| !matches!(c, ':' | '-' | '.'))
        .collect();
    if hex.len() != 12 || !hex.chars().all(|c| c.is_ascii_hexdigit()) {
        return None;
    }
    let mut out = [0u8; 6];
    for (i, b) in out.iter_mut().enumerate() {
        *b = u8::from_str_radix(&hex[i * 2..i * 2 + 2], 16).ok()?;
    }
    Some(out)
}

pub fn format_mac(m: [u8; 6]) -> String {
    m.iter()
        .map(|b| format!("{b:02x}"))
        .collect::<Vec<_>>()
        .join(":")
}

/// 6 × 0xFF followed by the MAC 16 times.
pub fn magic_packet(mac: [u8; 6]) -> [u8; 102] {
    let mut p = [0xffu8; 102];
    for i in 0..16 {
        p[6 + i * 6..12 + i * 6].copy_from_slice(&mac);
    }
    p
}

/// MAC to wake: the one set on the device, else the first NIC from the AMT inventory.
pub async fn device_mac(st: &AppState, id: &str, settings: &str) -> ApiResult<[u8; 6]> {
    let set: Value = serde_json::from_str(settings).unwrap_or(json!({}));
    if let Some(m) = set["wol_mac"].as_str().and_then(parse_mac) {
        return Ok(m);
    }
    let inv: Option<String> =
        sqlx::query_scalar("SELECT data FROM device_inventory WHERE device_id = ?")
            .bind(id)
            .fetch_optional(&st.db)
            .await?;
    inv.and_then(|d| serde_json::from_str::<Value>(&d).ok())
        .and_then(|v| {
            v["network"]
                .as_array()?
                .iter()
                .find_map(|n| n["mac"].as_str().and_then(parse_mac))
        })
        .ok_or_else(|| {
            ApiError::bad_request(
                "no hay MAC: indícala en la ficha del equipo o lee el inventario de AMT",
            )
        })
}

/// POST /devices/{id}/wol — send the magic packet to the directed broadcast of the allowed
/// network that contains the device, and to the limited broadcast.
pub async fn post_wol(
    State(st): State<AppState>,
    u: AuthUser,
    Path(id): Path<String>,
) -> ApiResult<Json<Value>> {
    Ok(Json(wake(&st, &id, &u.username).await?))
}

/// Send the magic packet for one device (also used by bulk operations).
pub async fn wake(st: &AppState, id: &str, user: &str) -> ApiResult<Value> {
    let id = id.to_string();
    let row = st.devices.row(&id).await?;
    let mac = device_mac(st, &id, &row.settings).await?;
    // Policy check: only wake machines on networks we are allowed to reach.
    let addr = st
        .cfg
        .policy
        .resolve(&row.host, row.wsman_port as u16)
        .await
        .map_err(|e| ApiError::forbidden(format!("destino no permitido: {e}")))?;
    let mut targets = vec![SocketAddr::new(IpAddr::V4(Ipv4Addr::BROADCAST), 9)];
    if let Some(net) = st.cfg.policy.cidrs.iter().find(|n| n.contains(&addr.ip()))
        && let IpAddr::V4(b) = net.broadcast()
        && net.prefix_len() < 31
    {
        targets.push(SocketAddr::new(IpAddr::V4(b), 9));
    }
    let sock = tokio::net::UdpSocket::bind("0.0.0.0:0")
        .await
        .map_err(ApiError::internal)?;
    sock.set_broadcast(true).map_err(ApiError::internal)?;
    let pkt = magic_packet(mac);
    let mut sent = vec![];
    for t in &targets {
        if sock.send_to(&pkt, t).await.is_ok() {
            sent.push(t.to_string());
        }
    }
    let ok = !sent.is_empty();
    audit::record(
        &st.db,
        Some(user),
        Some((&id, &row.name)),
        "device.wol",
        if ok { "success" } else { "failure" },
        None,
        &uuid::Uuid::new_v4().to_string(),
        Some(json!({ "mac": format_mac(mac), "sent_to": sent })),
    )
    .await;
    if !ok {
        return Err(ApiError::internal(
            "no se pudo enviar el paquete Wake-on-LAN",
        ));
    }
    Ok(json!({ "mac": format_mac(mac), "sent_to": sent }))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_and_builds_magic_packet() {
        let m = parse_mac("10-E7-C6-AA-BB-CC").unwrap();
        assert_eq!(format_mac(m), "10:e7:c6:aa:bb:cc");
        assert_eq!(parse_mac("10e7c6aabbcc"), Some(m));
        assert_eq!(parse_mac("10:e7:c6:aa:bb"), None);
        assert_eq!(parse_mac("zz:e7:c6:aa:bb:cc"), None);
        let p = magic_packet(m);
        assert_eq!(&p[..6], &[0xff; 6]);
        assert!(p[6..].chunks(6).all(|c| c == m));
    }
}
