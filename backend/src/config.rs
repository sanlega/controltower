//! Configuration from environment variables, validated at startup.

use std::net::SocketAddr;
use std::path::PathBuf;
use std::time::Duration;

use base64::Engine;

use crate::security::netpolicy::NetPolicy;

#[derive(Clone)]
pub struct Config {
    pub bind: SocketAddr,
    pub base_url: String,
    pub database_url: String,
    pub static_dir: PathBuf,
    pub admin_username: String,
    pub admin_password: Option<String>,
    pub encryption_key: [u8; 32],
    pub default_device: Option<DefaultDevice>,
    pub policy: NetPolicy,
    pub poll_interval: Duration,
    pub max_concurrent_polls: usize,
    pub wsman_timeout: Duration,
    pub power_transition_timeout: Duration,
    pub kvm_max_sessions: usize,
    pub kvm_connect_timeout: Duration,
    pub kvm_idle_timeout: Duration,
    pub media_path: PathBuf,
    pub media_max_bytes: u64,
    pub session_ttl: Duration,
    pub secure_cookies: bool,
    /// tailscaled LocalAPI socket (Unix socket or Windows named pipe); enables Tailscale login.
    pub tailscale_socket: Option<String>,
    /// APP_MODE=pxe: run only the PXE listeners (second container on the host network).
    pub pxe_only: bool,
    /// Bind PXE listeners (UDP 67/4011/69 + HTTP). PXE_LISTEN=false turns them off.
    pub pxe_listen: bool,
    /// PXE HTTP listener (iPXE scripts and ISO contents); PXE_HTTP_BIND=off disables it.
    pub pxe_http_bind: Option<SocketAddr>,
    /// Folder with undionly.kpxe, ipxe.efi, snponly.efi, wimboot.
    pub pxe_ipxe_dir: PathBuf,
}

#[derive(Clone)]
pub struct DefaultDevice {
    pub host: String,
    pub name: String,
    pub username: String,
    pub password: String,
    pub tls: bool,
}

impl std::fmt::Debug for Config {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        // Never print secrets.
        f.debug_struct("Config")
            .field("bind", &self.bind)
            .field("base_url", &self.base_url)
            .field("database_url", &self.database_url)
            .field("static_dir", &self.static_dir)
            .field("policy", &self.policy)
            .field("poll_interval", &self.poll_interval)
            .field("kvm_max_sessions", &self.kvm_max_sessions)
            .field("media_path", &self.media_path)
            .finish_non_exhaustive()
    }
}

fn var(k: &str) -> Option<String> {
    std::env::var(k)
        .ok()
        .map(|v| v.trim().to_string())
        .filter(|v| !v.is_empty())
}

fn num<T: std::str::FromStr>(k: &str, default: T, errors: &mut Vec<String>) -> T {
    match var(k) {
        None => default,
        Some(v) => v.parse().unwrap_or_else(|_| {
            errors.push(format!("{k}: valor numérico inválido"));
            default
        }),
    }
}

impl Config {
    pub fn from_env() -> Result<Config, Vec<String>> {
        let mut errors = Vec::new();

        let bind = var("APP_BIND")
            .unwrap_or_else(|| "0.0.0.0:8080".into())
            .parse()
            .unwrap_or_else(|_| {
                errors.push("APP_BIND: dirección inválida (ej. 0.0.0.0:8080)".into());
                "0.0.0.0:8080".parse().unwrap()
            });
        let base_url = var("APP_BASE_URL").unwrap_or_else(|| "http://localhost:8080".into());

        let encryption_key = match var("ENCRYPTION_KEY") {
            None => {
                errors.push("ENCRYPTION_KEY es obligatoria: 32 bytes en base64 (genera una con `openssl rand -base64 32`)".into());
                [0u8; 32]
            }
            Some(k) if k == "BASE64_32_BYTE_KEY" => {
                errors.push("ENCRYPTION_KEY sigue con el valor de ejemplo; genera una con `openssl rand -base64 32`".into());
                [0u8; 32]
            }
            Some(k) => match base64::engine::general_purpose::STANDARD
                .decode(&k)
                .ok()
                .and_then(|b| <[u8; 32]>::try_from(b).ok())
            {
                Some(key) => key,
                None => {
                    errors.push(
                        "ENCRYPTION_KEY debe decodificar a exactamente 32 bytes (base64)".into(),
                    );
                    [0u8; 32]
                }
            },
        };

        let admin_password = var("ADMIN_PASSWORD");
        if admin_password.as_deref() == Some("CHANGE_ME") {
            errors.push("ADMIN_PASSWORD sigue con el valor de ejemplo CHANGE_ME".into());
        }
        if let Some(p) = &admin_password
            && p.len() < 10
        {
            errors.push("ADMIN_PASSWORD debe tener al menos 10 caracteres".into());
        }

        let cidrs = var("AMT_ALLOWED_CIDRS").unwrap_or_else(|| "192.168.1.0/24".into());
        let cidrs = cidrs
            .split(',')
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .filter_map(|c| match c.parse() {
                Ok(n) => Some(n),
                Err(_) => {
                    errors.push(format!("AMT_ALLOWED_CIDRS: red inválida «{c}»"));
                    None
                }
            })
            .collect::<Vec<_>>();
        let ports =
            var("AMT_ALLOWED_PORTS").unwrap_or_else(|| "16992,16993,16994,16995,5900".into());
        let ports = ports
            .split(',')
            .filter_map(|p| p.trim().parse().ok())
            .collect();

        let default_device = match (var("AMT_DEFAULT_HOST"), var("AMT_PASSWORD")) {
            (Some(host), Some(password)) if password != "CHANGE_ME" => Some(DefaultDevice {
                host,
                name: var("AMT_DEFAULT_NAME").unwrap_or_else(|| "Intel AMT".into()),
                username: var("AMT_DEFAULT_USERNAME").unwrap_or_else(|| "admin".into()),
                password,
                tls: var("AMT_DEFAULT_TLS").is_some_and(|v| v == "true" || v == "1"),
            }),
            _ => None,
        };

        let media_gb: u64 = num("MEDIA_MAX_STORAGE_GB", 30, &mut errors);
        let cfg = Config {
            bind,
            secure_cookies: base_url.starts_with("https://"),
            base_url,
            database_url: var("DATABASE_URL").unwrap_or_else(|| "sqlite:///data/amt.db".into()),
            static_dir: var("STATIC_DIR")
                .map(PathBuf::from)
                .unwrap_or_else(|| PathBuf::from("./static")),
            admin_username: var("ADMIN_USERNAME").unwrap_or_else(|| "admin".into()),
            admin_password,
            encryption_key,
            default_device,
            policy: NetPolicy { cidrs, ports },
            poll_interval: Duration::from_secs(
                num("AMT_POLL_INTERVAL_SECONDS", 30u64, &mut errors).max(5),
            ),
            max_concurrent_polls: num("AMT_MAX_CONCURRENT_POLLS", 8usize, &mut errors).max(1),
            wsman_timeout: Duration::from_secs(num(
                "AMT_WSMAN_TIMEOUT_SECONDS",
                15u64,
                &mut errors,
            )),
            power_transition_timeout: Duration::from_secs(num(
                "POWER_TRANSITION_TIMEOUT_SECONDS",
                45u64,
                &mut errors,
            )),
            kvm_max_sessions: num("KVM_MAX_SESSIONS", 12usize, &mut errors),
            kvm_connect_timeout: Duration::from_secs(num(
                "KVM_CONNECT_TIMEOUT_SECONDS",
                15u64,
                &mut errors,
            )),
            kvm_idle_timeout: Duration::from_secs(num(
                "KVM_IDLE_TIMEOUT_SECONDS",
                900u64,
                &mut errors,
            )),
            media_path: var("MEDIA_STORAGE_PATH")
                .map(PathBuf::from)
                .unwrap_or_else(|| PathBuf::from("/data/images")),
            media_max_bytes: media_gb * 1024 * 1024 * 1024,
            session_ttl: Duration::from_secs(num("SESSION_TTL_HOURS", 12u64, &mut errors) * 3600),
            tailscale_socket: var("TAILSCALE_SOCKET"),
            pxe_only: var("APP_MODE").is_some_and(|v| v == "pxe"),
            pxe_listen: var("PXE_LISTEN").is_none_or(|v| v != "false" && v != "0"),
            pxe_http_bind: match var("PXE_HTTP_BIND").as_deref() {
                Some("off") => None,
                v => match v.unwrap_or("0.0.0.0:8081").parse() {
                    Ok(a) => Some(a),
                    Err(_) => {
                        errors.push(
                            "PXE_HTTP_BIND: dirección inválida (ej. 0.0.0.0:8081) u off".into(),
                        );
                        None
                    }
                },
            },
            pxe_ipxe_dir: var("PXE_IPXE_DIR")
                .map(PathBuf::from)
                .unwrap_or_else(|| PathBuf::from("./ipxe")),
        };
        if cfg.policy.cidrs.is_empty() {
            errors.push("AMT_ALLOWED_CIDRS no contiene ninguna red válida".into());
        }
        if errors.is_empty() {
            Ok(cfg)
        } else {
            Err(errors)
        }
    }
}
