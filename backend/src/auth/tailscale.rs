//! Sign in with Tailscale: ask the local tailscaled (LocalAPI `whois`) who owns the tailnet IP
//! the request came from, and map that login to an app user. Request headers are never trusted,
//! so this only works for direct connections over the tailnet (not through a reverse proxy).

use std::net::{IpAddr, SocketAddr};
use std::time::Duration;

use ipnet::IpNet;
use serde_json::Value;
use tokio::io::{AsyncRead, AsyncReadExt, AsyncWrite, AsyncWriteExt};

/// Tailscale's address ranges (CGNAT IPv4 and the ULA IPv6 prefix).
pub fn is_tailnet(ip: IpAddr) -> bool {
    let ip = match ip {
        IpAddr::V6(v6) => v6.to_ipv4_mapped().map(IpAddr::V4).unwrap_or(ip),
        v4 => v4,
    };
    ["100.64.0.0/10", "fd7a:115c:a1e0::/48"]
        .iter()
        .any(|n| n.parse::<IpNet>().is_ok_and(|n| n.contains(&ip)))
}

async fn http_get<S: AsyncRead + AsyncWrite + Unpin>(
    mut s: S,
    path: &str,
) -> Result<Value, String> {
    let req = format!(
        "GET {path} HTTP/1.0\r\nHost: local-tailscaled.sock\r\nSec-Tailscale: localapi\r\n\r\n"
    );
    s.write_all(req.as_bytes())
        .await
        .map_err(|e| e.to_string())?;
    let mut buf = Vec::new();
    s.read_to_end(&mut buf).await.map_err(|e| e.to_string())?;
    let text = String::from_utf8_lossy(&buf);
    let (head, body) = text
        .split_once("\r\n\r\n")
        .ok_or("respuesta de tailscaled inválida")?;
    let status = head.split_whitespace().nth(1).unwrap_or("");
    if status != "200" {
        return Err(format!("tailscaled respondió {status}: {}", body.trim()));
    }
    serde_json::from_str(body).map_err(|e| e.to_string())
}

async fn local_api(socket: &str, path: &str) -> Result<Value, String> {
    #[cfg(windows)]
    if socket.starts_with(r"\\.\pipe\") {
        let pipe = tokio::net::windows::named_pipe::ClientOptions::new()
            .open(socket)
            .map_err(|e| format!("no se pudo abrir {socket}: {e}"))?;
        return http_get(pipe, path).await;
    }
    #[cfg(unix)]
    {
        let s = tokio::net::UnixStream::connect(socket)
            .await
            .map_err(|e| format!("no se pudo abrir {socket}: {e}"))?;
        http_get(s, path).await
    }
    #[cfg(not(unix))]
    Err(format!("socket de tailscaled no soportado aquí: {socket}"))
}

/// The Tailscale login name ("alice@github") behind a tailnet peer address.
pub async fn whois(socket: &str, peer: SocketAddr) -> Result<String, String> {
    if !is_tailnet(peer.ip()) {
        return Err(
            "la conexión no llega por Tailscale (entra con la IP o el nombre de la tailnet)".into(),
        );
    }
    let v = tokio::time::timeout(
        Duration::from_secs(5),
        local_api(socket, &format!("/localapi/v0/whois?addr={peer}")),
    )
    .await
    .map_err(|_| "tailscaled no respondió".to_string())??;
    v["UserProfile"]["LoginName"]
        .as_str()
        .filter(|s| !s.is_empty())
        .map(str::to_lowercase)
        .ok_or_else(|| "tailscaled no devolvió el usuario".into())
}

#[cfg(test)]
mod tests {
    #[test]
    fn tailnet_ranges() {
        assert!(super::is_tailnet("100.108.134.121".parse().unwrap()));
        assert!(super::is_tailnet("fd7a:115c:a1e0::1".parse().unwrap()));
        assert!(!super::is_tailnet("192.168.1.10".parse().unwrap()));
        assert!(!super::is_tailnet("127.0.0.1".parse().unwrap()));
        assert!(!super::is_tailnet("100.63.255.255".parse().unwrap()));
    }
}
