//! Allowed destinations for AMT connections: the backend must not become a generic proxy.

use std::net::{IpAddr, SocketAddr};

use ipnet::IpNet;

#[derive(Debug, Clone)]
pub struct NetPolicy {
    pub cidrs: Vec<IpNet>,
    pub ports: Vec<u16>,
}

impl NetPolicy {
    pub fn ip_allowed(&self, ip: IpAddr) -> bool {
        let ip = match ip {
            IpAddr::V6(v6) => v6
                .to_ipv4_mapped()
                .map(IpAddr::V4)
                .unwrap_or(IpAddr::V6(v6)),
            v4 => v4,
        };
        self.cidrs.iter().any(|n| n.contains(&ip))
    }

    pub fn port_allowed(&self, port: u16) -> bool {
        self.ports.contains(&port)
    }

    /// Resolve `host` and return the first address that passes the policy.
    /// Every resolved address must be allowed, so a hostname cannot mix in outside targets.
    pub async fn resolve(&self, host: &str, port: u16) -> Result<SocketAddr, String> {
        if !self.port_allowed(port) {
            return Err(format!(
                "puerto {port} no permitido (permitidos: {:?})",
                self.ports
            ));
        }
        let addrs: Vec<SocketAddr> = match host.parse::<IpAddr>() {
            Ok(ip) => vec![SocketAddr::new(ip, port)],
            Err(_) => {
                if !valid_hostname(host) {
                    return Err("hostname inválido".into());
                }
                tokio::net::lookup_host((host, port))
                    .await
                    .map_err(|_| format!("no se pudo resolver {host}"))?
                    .collect()
            }
        };
        if addrs.is_empty() {
            return Err(format!("{host} no resuelve a ninguna IP"));
        }
        if let Some(bad) = addrs.iter().find(|a| !self.ip_allowed(a.ip())) {
            return Err(format!("{} fuera de las redes permitidas", bad.ip()));
        }
        Ok(addrs[0])
    }
}

pub fn valid_hostname(h: &str) -> bool {
    !h.is_empty()
        && h.len() <= 253
        && h.split('.').all(|l| {
            !l.is_empty()
                && l.len() <= 63
                && l.chars().all(|c| c.is_ascii_alphanumeric() || c == '-')
                && !l.starts_with('-')
        })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn p() -> NetPolicy {
        NetPolicy {
            cidrs: vec!["192.168.1.0/24".parse().unwrap()],
            ports: vec![16992, 16994],
        }
    }

    #[tokio::test]
    async fn enforces_cidr_and_port() {
        let p = p();
        assert!(p.resolve("192.168.1.105", 16992).await.is_ok());
        assert!(p.resolve("192.168.2.1", 16992).await.is_err());
        assert!(p.resolve("192.168.1.105", 22).await.is_err());
        assert!(p.resolve("::ffff:192.168.1.5", 16994).await.is_ok());
        assert!(p.resolve("localhost", 16992).await.is_err());
        assert!(p.resolve("bad host!", 16992).await.is_err());
    }
}
