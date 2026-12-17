//! Intel AMT Redirection protocol handshake (TCP 16994, or TLS on 16995).
//!
//! StartRedirectionSession(0x10) -> Reply(0x11) -> AuthenticateSession query(0x13/type 0)
//! -> Digest challenge(0x14/type 4) -> Digest response(0x13/type 4) -> success(0x14/status 0)
//! then a protocol-specific channel open (KVM: 0x40/0x41, SOL: 0x20/0x21/0x27, IDER: none).
//! Byte layout verified against MeshCentral's amt-redir-ws (Apache-2.0).

use std::net::SocketAddr;
use std::time::Duration;

use std::sync::Arc;

use tokio::io::{AsyncRead, AsyncReadExt, AsyncWrite, AsyncWriteExt};
use tokio::net::TcpStream;
use tokio::time::timeout;

use crate::amt::digest::{md5_hex, random_hex};

pub const AUTH_URI: &str = "/RedirectionService";

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RedirProtocol {
    Sol,
    Kvm,
    Ider,
}

/// Status 2 seen on AMT 11.8 while another client held the SOL session; gone once it closed.
fn rejected_msg(status: u8) -> String {
    if status == 2 {
        "AMT rechazó la sesión: ya hay otra abierta de este tipo en el equipo (otra pestaña, otro servidor o MeshCommander). Ciérrala o espera unos minutos a que caduque".into()
    } else {
        format!(
            "AMT rechazó la sesión de redirección (estado {status}); puede que el servicio esté deshabilitado u ocupado"
        )
    }
}

#[derive(Debug, thiserror::Error)]
pub enum RedirError {
    #[error("no se pudo conectar al puerto de redirección (¿listener desactivado?)")]
    Connect,
    #[error("tiempo agotado durante la negociación de redirección")]
    Timeout,
    #[error("{}", rejected_msg(*.0))]
    Rejected(u8),
    #[error("credenciales AMT incorrectas en la redirección")]
    Auth,
    #[error("AMT no ofrece autenticación Digest en redirección")]
    NoDigest,
    #[error("protocolo de redirección inesperado: {0}")]
    Protocol(String),
    #[error("conexión cerrada por AMT")]
    Closed,
}

impl RedirError {
    pub fn code(&self) -> &'static str {
        match self {
            RedirError::Connect => "offline",
            RedirError::Timeout => "timeout",
            RedirError::Rejected(_) => "redirection_rejected",
            RedirError::Auth => "auth_failed",
            RedirError::NoDigest | RedirError::Protocol(_) => "protocol_error",
            RedirError::Closed => "closed",
        }
    }
}

/// Plain TCP or TLS: the redirection protocol is the same on both.
pub trait Io: AsyncRead + AsyncWrite + Unpin + Send {}
impl<T: AsyncRead + AsyncWrite + Unpin + Send> Io for T {}
pub type Stream = Box<dyn Io>;
pub type ReadHalf = tokio::io::ReadHalf<Stream>;
pub type WriteHalf = tokio::io::WriteHalf<Stream>;

/// AMT ships self-signed certificates and has no hostname to check against an IP, so the
/// certificate is not validated (same as WS-Man over TLS); the handshake signature still is.
/// shortcut: no certificate pinning; pin the AMT certificate fingerprint per device when needed.
#[derive(Debug)]
struct AnyCert(Arc<rustls::crypto::CryptoProvider>);

impl rustls::client::danger::ServerCertVerifier for AnyCert {
    fn verify_server_cert(
        &self,
        _: &rustls::pki_types::CertificateDer<'_>,
        _: &[rustls::pki_types::CertificateDer<'_>],
        _: &rustls::pki_types::ServerName<'_>,
        _: &[u8],
        _: rustls::pki_types::UnixTime,
    ) -> Result<rustls::client::danger::ServerCertVerified, rustls::Error> {
        Ok(rustls::client::danger::ServerCertVerified::assertion())
    }
    fn verify_tls12_signature(
        &self,
        m: &[u8],
        c: &rustls::pki_types::CertificateDer<'_>,
        d: &rustls::DigitallySignedStruct,
    ) -> Result<rustls::client::danger::HandshakeSignatureValid, rustls::Error> {
        rustls::crypto::verify_tls12_signature(m, c, d, &self.0.signature_verification_algorithms)
    }
    fn verify_tls13_signature(
        &self,
        m: &[u8],
        c: &rustls::pki_types::CertificateDer<'_>,
        d: &rustls::DigitallySignedStruct,
    ) -> Result<rustls::client::danger::HandshakeSignatureValid, rustls::Error> {
        rustls::crypto::verify_tls13_signature(m, c, d, &self.0.signature_verification_algorithms)
    }
    fn supported_verify_schemes(&self) -> Vec<rustls::SignatureScheme> {
        self.0.signature_verification_algorithms.supported_schemes()
    }
}

async fn tls_wrap(tcp: TcpStream, addr: SocketAddr) -> Result<Stream, RedirError> {
    let provider = Arc::new(rustls::crypto::aws_lc_rs::default_provider());
    let cfg = rustls::ClientConfig::builder_with_provider(provider.clone())
        .with_safe_default_protocol_versions()
        .map_err(|e| RedirError::Protocol(format!("TLS: {e}")))?
        .dangerous()
        .with_custom_certificate_verifier(Arc::new(AnyCert(provider)))
        .with_no_client_auth();
    let name = rustls::pki_types::ServerName::IpAddress(addr.ip().into());
    let s = tokio_rustls::TlsConnector::from(Arc::new(cfg))
        .connect(name, tcp)
        .await
        .map_err(|e| RedirError::Protocol(format!("TLS con AMT falló: {e}")))?;
    Ok(Box::new(s))
}

/// A redirection stream with a read-ahead buffer.
pub struct Conn {
    pub stream: Stream,
    pub buf: Vec<u8>,
    pub io_timeout: Duration,
}

impl Conn {
    pub async fn need(&mut self, n: usize) -> Result<(), RedirError> {
        let mut tmp = [0u8; 8192];
        while self.buf.len() < n {
            let r = timeout(self.io_timeout, self.stream.read(&mut tmp))
                .await
                .map_err(|_| RedirError::Timeout)?;
            match r {
                Ok(0) | Err(_) => return Err(RedirError::Closed),
                Ok(k) => self.buf.extend_from_slice(&tmp[..k]),
            }
        }
        Ok(())
    }

    pub fn consume(&mut self, n: usize) -> Vec<u8> {
        self.buf.drain(..n).collect()
    }

    pub async fn send(&mut self, data: &[u8]) -> Result<(), RedirError> {
        timeout(self.io_timeout, self.stream.write_all(data))
            .await
            .map_err(|_| RedirError::Timeout)?
            .map_err(|_| RedirError::Closed)
    }
}

fn le32(v: usize) -> [u8; 4] {
    (v as u32).to_le_bytes()
}

fn push_str8(out: &mut Vec<u8>, s: &str) {
    out.push(s.len() as u8);
    out.extend_from_slice(s.as_bytes());
}

/// Connect and authenticate. On return the connection is ready for protocol-specific setup.
pub async fn connect(
    addr: SocketAddr,
    tls: bool,
    user: &str,
    pass: &str,
    proto: RedirProtocol,
    connect_timeout: Duration,
) -> Result<Conn, RedirError> {
    if user.len() > 255 || pass.len() > 255 {
        return Err(RedirError::Protocol(
            "usuario/contraseña demasiado largos".into(),
        ));
    }
    let stream = timeout(connect_timeout, TcpStream::connect(addr))
        .await
        .map_err(|_| RedirError::Timeout)?
        .map_err(|_| RedirError::Connect)?;
    stream.set_nodelay(true).ok();
    let stream: Stream = if tls {
        timeout(connect_timeout, tls_wrap(stream, addr))
            .await
            .map_err(|_| RedirError::Timeout)??
    } else {
        Box::new(stream)
    };
    let mut c = Conn {
        stream,
        buf: Vec::new(),
        io_timeout: connect_timeout,
    };

    let start: &[u8] = match proto {
        RedirProtocol::Sol => &[0x10, 0x00, 0x00, 0x00, b'S', b'O', b'L', b' '],
        RedirProtocol::Kvm => &[0x10, 0x01, 0x00, 0x00, b'K', b'V', b'M', b'R'],
        RedirProtocol::Ider => &[0x10, 0x00, 0x00, 0x00, b'I', b'D', b'E', b'R'],
    };
    c.send(start).await?;

    // StartRedirectionSessionReply
    c.need(4).await?;
    if c.buf[0] != 0x11 {
        return Err(RedirError::Protocol(format!(
            "esperaba 0x11, recibido {:#04x}",
            c.buf[0]
        )));
    }
    if c.buf[1] != 0 {
        return Err(RedirError::Rejected(c.buf[1]));
    }
    c.need(13).await?;
    let oem = c.buf[12] as usize;
    c.need(13 + oem).await?;
    c.consume(13 + oem);

    // Query supported authentication methods.
    c.send(&[0x13, 0, 0, 0, 0, 0, 0, 0, 0]).await?;
    let (_, _, methods) = read_auth_reply(&mut c).await?;
    if !methods.contains(&4) {
        return Err(RedirError::NoDigest);
    }

    // Digest (type 4, with cnonce/qop): initial request carries user + URI only.
    let mut m = vec![0x13, 0, 0, 0, 4];
    m.extend_from_slice(&le32(user.len() + AUTH_URI.len() + 8));
    push_str8(&mut m, user);
    m.extend_from_slice(&[0, 0]);
    push_str8(&mut m, AUTH_URI);
    m.extend_from_slice(&[0, 0, 0, 0]);
    c.send(&m).await?;

    let (status, atype, data) = read_auth_reply(&mut c).await?;
    if atype != 4 || status != 1 {
        return Err(if status == 0 {
            RedirError::Protocol("autenticado sin desafío".into())
        } else {
            RedirError::Auth
        });
    }
    let mut p = 0usize;
    let mut field = |d: &[u8]| -> Result<String, RedirError> {
        let l = *d
            .get(p)
            .ok_or_else(|| RedirError::Protocol("desafío truncado".into()))?
            as usize;
        let s = d
            .get(p + 1..p + 1 + l)
            .ok_or_else(|| RedirError::Protocol("desafío truncado".into()))?;
        p += 1 + l;
        Ok(String::from_utf8_lossy(s).into_owned())
    };
    let realm = field(&data)?;
    let nonce = field(&data)?;
    let qop = field(&data)?;
    let cnonce = random_hex(16);
    let nc = "00000002";
    let ha1 = md5_hex(&format!("{user}:{realm}:{pass}"));
    let ha2 = md5_hex(&format!("POST:{AUTH_URI}"));
    let digest = md5_hex(&format!("{ha1}:{nonce}:{nc}:{cnonce}:{qop}:{ha2}"));

    let total = user.len()
        + realm.len()
        + nonce.len()
        + AUTH_URI.len()
        + cnonce.len()
        + nc.len()
        + digest.len()
        + 7
        + qop.len()
        + 1;
    let mut m = vec![0x13, 0, 0, 0, 4];
    m.extend_from_slice(&le32(total));
    for s in [user, &realm, &nonce, AUTH_URI, &cnonce, nc, &digest, &qop] {
        push_str8(&mut m, s);
    }
    c.send(&m).await?;

    let (status, _, _) = read_auth_reply(&mut c).await?;
    if status != 0 {
        return Err(RedirError::Auth);
    }
    Ok(c)
}

/// Returns (status, auth type, auth data).
async fn read_auth_reply(c: &mut Conn) -> Result<(u8, u8, Vec<u8>), RedirError> {
    c.need(9).await?;
    if c.buf[0] != 0x14 {
        return Err(RedirError::Protocol(format!(
            "esperaba 0x14, recibido {:#04x}",
            c.buf[0]
        )));
    }
    let len = u32::from_le_bytes([c.buf[5], c.buf[6], c.buf[7], c.buf[8]]) as usize;
    if len > 4096 {
        return Err(RedirError::Protocol(
            "respuesta de autenticación demasiado grande".into(),
        ));
    }
    c.need(9 + len).await?;
    let msg = c.consume(9 + len);
    Ok((msg[1], msg[4], msg[9..].to_vec()))
}

/// Open the KVM channel. Afterwards the stream carries raw RFB (version "RFB 004.000").
pub async fn open_kvm(c: &mut Conn) -> Result<(), RedirError> {
    c.send(&[0x40, 0, 0, 0, 0, 0, 0, 0]).await?;
    c.need(8).await?;
    if c.buf[0] != 0x41 {
        return Err(RedirError::Protocol(format!(
            "esperaba 0x41, recibido {:#04x}",
            c.buf[0]
        )));
    }
    c.consume(8);
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The redirection handshake runs over TLS against a self-signed certificate (as AMT's).
    #[tokio::test]
    async fn handshake_over_tls_with_self_signed_cert() {
        let cert = rcgen::generate_simple_self_signed(vec!["amt.local".into()]).unwrap();
        let key =
            rustls::pki_types::PrivateKeyDer::try_from(cert.signing_key.serialize_der()).unwrap();
        let provider = Arc::new(rustls::crypto::aws_lc_rs::default_provider());
        let srv = rustls::ServerConfig::builder_with_provider(provider)
            .with_safe_default_protocol_versions()
            .unwrap()
            .with_no_client_auth()
            .with_single_cert(vec![cert.cert.der().clone()], key)
            .unwrap();
        let acceptor = tokio_rustls::TlsAcceptor::from(Arc::new(srv));
        let l = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = l.local_addr().unwrap();
        let server = tokio::spawn(async move {
            let (tcp, _) = l.accept().await.unwrap();
            let mut s = acceptor.accept(tcp).await.unwrap();
            let mut start = [0u8; 8];
            s.read_exact(&mut start).await.unwrap();
            // Reply "rejected, status 2" to end the handshake right after the first message.
            s.write_all(&[0x11, 0x02, 0, 0]).await.unwrap();
            s.flush().await.unwrap();
            start
        });
        let r = connect(
            addr,
            true,
            "admin",
            "x",
            RedirProtocol::Sol,
            Duration::from_secs(5),
        )
        .await;
        assert!(matches!(r, Err(RedirError::Rejected(2))), "{:?}", r.err());
        assert_eq!(&server.await.unwrap()[4..], b"SOL ");
    }
}
