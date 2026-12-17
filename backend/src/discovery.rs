//! Network discovery: find Intel AMT endpoints inside the allowed networks.
//!
//! Only TCP connects to the allowed AMT ports and one unauthenticated `GET /`, whose `Server`
//! header carries the AMT version. No credentials are sent.

use std::net::{IpAddr, SocketAddr};
use std::sync::Arc;
use std::time::Duration;

use axum::Json;
use axum::extract::State;
use ipnet::IpNet;
use serde::Deserialize;
use serde_json::{Value, json};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::TcpStream;

use crate::app::AppState;
use crate::audit;
use crate::auth::AuthUser;
use crate::error::{ApiError, ApiResult};

const MAX_HOSTS: usize = 4096;
const CONNECT_TIMEOUT: Duration = Duration::from_millis(800);
const PARALLEL: usize = 128;

#[derive(Deserialize, Default)]
pub struct ScanReq {
    /// Network to scan; must lie inside an allowed CIDR. Empty = every allowed CIDR.
    #[serde(default)]
    cidr: Option<String>,
}

/// Networks to scan: the requested one (if inside the policy) or all allowed ones.
fn targets(allowed: &[IpNet], cidr: Option<&str>) -> Result<Vec<IpAddr>, String> {
    let nets: Vec<IpNet> = match cidr.map(str::trim).filter(|s| !s.is_empty()) {
        Some(c) => {
            let net: IpNet = c
                .parse()
                .or_else(|_| c.parse::<IpAddr>().map(IpNet::from))
                .map_err(|_| format!("red inválida: {c}"))?;
            if !allowed.iter().any(|a| a.contains(&net)) {
                return Err(format!("{net} no está dentro de las redes permitidas"));
            }
            vec![net]
        }
        None => allowed.to_vec(),
    };
    let mut ips = Vec::new();
    for n in nets {
        if n.addr().is_ipv6() && n.prefix_len() < 116 {
            return Err(format!("{n}: red IPv6 demasiado grande para escanear"));
        }
        // A single address (/32) has no "hosts()" beyond itself.
        if n.prefix_len() == n.max_prefix_len() {
            ips.push(n.addr());
        } else {
            ips.extend(n.hosts());
        }
        if ips.len() > MAX_HOSTS {
            return Err(format!(
                "demasiadas direcciones (máximo {MAX_HOSTS}); escanea una red más pequeña"
            ));
        }
    }
    Ok(ips)
}

/// Pull the `Server:` header value out of a raw HTTP response head.
fn server_header(head: &str) -> Option<String> {
    head.lines().take_while(|l| !l.is_empty()).find_map(|l| {
        let (k, v) = l.split_once(':')?;
        k.eq_ignore_ascii_case("server")
            .then(|| v.trim().to_string())
    })
}

/// "Intel(R) Active Management Technology 11.8.50.3399" -> Some("11.8.50.3399")
fn amt_version(server: &str) -> Option<String> {
    let rest = server.split("Active Management Technology").nth(1)?;
    let v = rest.trim();
    (!v.is_empty()).then(|| v.to_string())
}

async fn open(addr: SocketAddr) -> Option<TcpStream> {
    tokio::time::timeout(CONNECT_TIMEOUT, TcpStream::connect(addr))
        .await
        .ok()?
        .ok()
}

async fn probe_http(mut s: TcpStream, ip: IpAddr) -> Option<String> {
    let req = format!("GET / HTTP/1.0\r\nHost: {ip}\r\n\r\n");
    let mut buf = vec![0u8; 2048];
    let n = tokio::time::timeout(Duration::from_secs(2), async {
        s.write_all(req.as_bytes()).await.ok()?;
        let mut n = 0;
        while n < buf.len() {
            match s.read(&mut buf[n..]).await {
                Ok(0) | Err(_) => break,
                Ok(k) => n += k,
            }
            if buf[..n].windows(4).any(|w| w == b"\r\n\r\n") {
                break;
            }
        }
        Some(n)
    })
    .await
    .ok()??;
    server_header(&String::from_utf8_lossy(&buf[..n]))
}

async fn probe(ip: IpAddr, http: bool, https: bool) -> Option<Value> {
    let (plain, tls) = tokio::join!(
        async {
            if http {
                open(SocketAddr::new(ip, 16992)).await
            } else {
                None
            }
        },
        async {
            if https {
                open(SocketAddr::new(ip, 16993)).await.is_some()
            } else {
                false
            }
        },
    );
    if plain.is_none() && !tls {
        return None;
    }
    let server = match plain {
        Some(s) => probe_http(s, ip).await,
        None => None,
    };
    let version = server.as_deref().and_then(amt_version);
    // An open 16992 that does not say "AMT" is some other service: skip it.
    if server.is_some() && version.is_none() && !tls {
        return None;
    }
    Some(json!({
        "ip": ip.to_string(),
        "http": server.is_some(),
        "tls": tls,
        "amt_version": version,
    }))
}

/// POST /discovery/scan — scan the allowed networks for AMT.
pub async fn scan(
    State(st): State<AppState>,
    u: AuthUser,
    body: Option<Json<ScanReq>>,
) -> ApiResult<Json<Value>> {
    let req = body.map(|b| b.0).unwrap_or_default();
    let policy = &st.cfg.policy;
    let (http, https) = (policy.port_allowed(16992), policy.port_allowed(16993));
    if !http && !https {
        return Err(ApiError::forbidden(
            "los puertos 16992/16993 no están permitidos",
        ));
    }
    let ips = targets(&policy.cidrs, req.cidr.as_deref()).map_err(ApiError::bad_request)?;
    let scanned = ips.len();
    let started = std::time::Instant::now();

    let sem = Arc::new(tokio::sync::Semaphore::new(PARALLEL));
    let mut set = tokio::task::JoinSet::new();
    for ip in ips {
        let sem = sem.clone();
        set.spawn(async move {
            let _p = sem.acquire_owned().await.ok()?;
            probe(ip, http, https).await
        });
    }
    let mut found = Vec::new();
    while let Some(r) = set.join_next().await {
        if let Ok(Some(v)) = r {
            found.push(v);
        }
    }

    let known: Vec<(String, String, String)> = sqlx::query_as("SELECT id, name, host FROM devices")
        .fetch_all(&st.db)
        .await?;
    for f in &mut found {
        let ip = f["ip"].as_str().unwrap_or_default().to_string();
        if let Some((id, name, _)) = known.iter().find(|(_, _, h)| *h == ip) {
            f["device"] = json!({ "id": id, "name": name });
        }
    }
    found.sort_by_key(|f| f["ip"].as_str().and_then(|s| s.parse::<IpAddr>().ok()));

    audit::record(
        &st.db,
        Some(&u.username),
        None,
        "discovery.scan",
        "ok",
        None,
        &uuid::Uuid::new_v4().to_string(),
        Some(json!({ "cidr": req.cidr, "scanned": scanned, "found": found.len() })),
    )
    .await;
    Ok(Json(json!({
        "scanned": scanned,
        "elapsed_ms": started.elapsed().as_millis() as u64,
        "found": found,
    })))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn targets_respect_policy_and_size() {
        let allowed: Vec<IpNet> = vec!["192.168.1.0/24".parse().unwrap()];
        assert_eq!(targets(&allowed, None).unwrap().len(), 254);
        assert_eq!(targets(&allowed, Some("192.168.1.0/30")).unwrap().len(), 2);
        assert_eq!(targets(&allowed, Some("192.168.1.105")).unwrap().len(), 1);
        assert!(targets(&allowed, Some("10.0.0.0/24")).is_err());
        assert!(targets(&allowed, Some("192.168.0.0/16")).is_err());
        assert!(targets(&allowed, Some("nope")).is_err());
        let big: Vec<IpNet> = vec!["10.0.0.0/16".parse().unwrap()];
        assert!(targets(&big, None).is_err());
    }

    #[test]
    fn parses_amt_server_header() {
        let head = "HTTP/1.1 303 See Other\r\nLocation: /logon.htm\r\nServer: Intel(R) Active Management Technology 11.8.50.3399\r\n\r\n";
        let s = server_header(head).unwrap();
        assert_eq!(amt_version(&s).as_deref(), Some("11.8.50.3399"));
        assert_eq!(amt_version("nginx/1.25"), None);
    }
}
