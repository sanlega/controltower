//! Cryptography, network policy and secret handling.

pub mod netpolicy;

use aes_gcm::aead::{Aead, KeyInit, Payload};
use aes_gcm::{Aes256Gcm, Key};
use argon2::Argon2;
use argon2::password_hash::{PasswordHasher, PasswordVerifier, phc::PasswordHash};
use sha2::{Digest, Sha256};

/// Fill a buffer from the OS CSPRNG.
pub fn fill_random(buf: &mut [u8]) {
    rand::fill(buf);
}

/// 256-bit random token, hex encoded.
pub fn random_token() -> String {
    let mut b = [0u8; 32];
    fill_random(&mut b);
    hex::encode(b)
}

pub fn sha256_hex(s: &str) -> String {
    hex::encode(Sha256::digest(s.as_bytes()))
}

/// Constant-time string comparison for tokens.
pub fn ct_eq(a: &str, b: &str) -> bool {
    a.len() == b.len()
        && a.bytes()
            .zip(b.bytes())
            .fold(0u8, |acc, (x, y)| acc | (x ^ y))
            == 0
}

pub fn hash_password(pw: &str) -> Result<String, String> {
    Argon2::default()
        .hash_password(pw.as_bytes())
        .map(|h| h.to_string())
        .map_err(|e| e.to_string())
}

pub fn verify_password(pw: &str, hash: &str) -> bool {
    PasswordHash::new(hash)
        .map(|h| Argon2::default().verify_password(pw.as_bytes(), &h).is_ok())
        .unwrap_or(false)
}

/// AES-256-GCM for AMT credentials. The key comes from ENCRYPTION_KEY and never touches the DB.
/// Stored format: 12-byte nonce || ciphertext+tag. The AAD binds a ciphertext to its owner row.
#[derive(Clone)]
pub struct Crypto {
    cipher: Aes256Gcm,
}

impl std::fmt::Debug for Crypto {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("Crypto(..)")
    }
}

impl Crypto {
    pub fn new(key: &[u8; 32]) -> Self {
        let key: &Key<Aes256Gcm> = key.into();
        Crypto {
            cipher: Aes256Gcm::new(key),
        }
    }

    pub fn encrypt(&self, plaintext: &str, aad: &str) -> Vec<u8> {
        let mut nonce = [0u8; 12];
        fill_random(&mut nonce);
        let ct = self
            .cipher
            .encrypt(
                (&nonce).into(),
                Payload {
                    msg: plaintext.as_bytes(),
                    aad: aad.as_bytes(),
                },
            )
            .expect("AES-GCM encrypt cannot fail for in-memory buffers");
        let mut out = nonce.to_vec();
        out.extend_from_slice(&ct);
        out
    }

    pub fn decrypt(&self, data: &[u8], aad: &str) -> Result<String, String> {
        if data.len() < 12 + 16 {
            return Err("credencial cifrada corrupta".into());
        }
        let nonce: [u8; 12] = data[..12].try_into().expect("len checked");
        let pt = self
            .cipher
            .decrypt(
                (&nonce).into(),
                Payload {
                    msg: &data[12..],
                    aad: aad.as_bytes(),
                },
            )
            .map_err(|_| {
                "no se pudo descifrar la credencial (¿ENCRYPTION_KEY distinta?)".to_string()
            })?;
        String::from_utf8(pt).map_err(|_| "credencial no UTF-8".into())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn crypto_roundtrip_and_aad_binding() {
        let c = Crypto::new(&[7u8; 32]);
        let e = c.encrypt("s3cret", "dev-1");
        assert_eq!(c.decrypt(&e, "dev-1").unwrap(), "s3cret");
        assert!(c.decrypt(&e, "dev-2").is_err());
        assert_ne!(c.encrypt("s3cret", "dev-1"), e, "nonce must be random");
    }

    #[test]
    fn password_hash_roundtrip() {
        let h = hash_password("hunter2").unwrap();
        assert!(h.starts_with("$argon2id$"));
        assert!(verify_password("hunter2", &h));
        assert!(!verify_password("nope", &h));
    }
}
