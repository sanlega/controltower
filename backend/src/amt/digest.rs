//! HTTP Digest authentication (RFC 2617, MD5, qop=auth) as used by Intel AMT.
//! Implemented in-house: reqwest has no Digest support and AMT only needs MD5/auth.

use md5::{Digest, Md5};

#[derive(Debug, Clone, PartialEq)]
pub struct Challenge {
    pub realm: String,
    pub nonce: String,
    pub qop: Option<String>,
    pub opaque: Option<String>,
}

pub fn md5_hex(s: &str) -> String {
    hex::encode(Md5::digest(s.as_bytes()))
}

/// Parse a `WWW-Authenticate: Digest ...` header value.
pub fn parse_challenge(header: &str) -> Option<Challenge> {
    let rest = header.trim().strip_prefix("Digest")?.trim();
    let mut realm = None;
    let mut nonce = None;
    let mut qop = None;
    let mut opaque = None;
    for (k, v) in split_params(rest) {
        match k.to_ascii_lowercase().as_str() {
            "realm" => realm = Some(v),
            "nonce" => nonce = Some(v),
            "qop" => qop = Some(v),
            "opaque" => opaque = Some(v),
            _ => {}
        }
    }
    // AMT may offer "auth,auth-int"; we only implement "auth".
    let qop = qop.and_then(|q| {
        q.split(',')
            .map(str::trim)
            .find(|q| *q == "auth")
            .map(String::from)
    });
    Some(Challenge {
        realm: realm?,
        nonce: nonce?,
        qop,
        opaque,
    })
}

fn split_params(s: &str) -> Vec<(String, String)> {
    let mut out = Vec::new();
    let mut chars = s.chars().peekable();
    loop {
        while matches!(chars.peek(), Some(c) if *c == ',' || c.is_whitespace()) {
            chars.next();
        }
        let key: String = chars.by_ref().take_while(|c| *c != '=').collect();
        if key.is_empty() {
            break;
        }
        let mut val = String::new();
        if chars.peek() == Some(&'"') {
            chars.next();
            while let Some(c) = chars.next() {
                match c {
                    '\\' => {
                        if let Some(n) = chars.next() {
                            val.push(n)
                        }
                    }
                    '"' => break,
                    c => val.push(c),
                }
            }
        } else {
            while let Some(c) = chars.peek() {
                if *c == ',' {
                    break;
                }
                val.push(*c);
                chars.next();
            }
        }
        out.push((key.trim().to_string(), val.trim().to_string()));
    }
    out
}

/// Build the `Authorization` header value.
pub fn authorization(
    ch: &Challenge,
    user: &str,
    pass: &str,
    method: &str,
    uri: &str,
    nc: u32,
    cnonce: &str,
) -> String {
    let ha1 = md5_hex(&format!("{user}:{}:{pass}", ch.realm));
    let ha2 = md5_hex(&format!("{method}:{uri}"));
    let nc_s = format!("{nc:08x}");
    let mut h = match &ch.qop {
        Some(q) => {
            let resp = md5_hex(&format!("{ha1}:{}:{nc_s}:{cnonce}:{q}:{ha2}", ch.nonce));
            format!(
                "Digest username=\"{user}\", realm=\"{}\", nonce=\"{}\", uri=\"{uri}\", qop={q}, nc={nc_s}, cnonce=\"{cnonce}\", response=\"{resp}\"",
                ch.realm, ch.nonce
            )
        }
        None => {
            let resp = md5_hex(&format!("{ha1}:{}:{ha2}", ch.nonce));
            format!(
                "Digest username=\"{user}\", realm=\"{}\", nonce=\"{}\", uri=\"{uri}\", response=\"{resp}\"",
                ch.realm, ch.nonce
            )
        }
    };
    if let Some(o) = &ch.opaque {
        h.push_str(&format!(", opaque=\"{o}\""));
    }
    h
}

pub fn random_hex(bytes: usize) -> String {
    let mut buf = vec![0u8; bytes];
    crate::security::fill_random(&mut buf);
    hex::encode(buf)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_amt_challenge() {
        let c = parse_challenge(
            r#"Digest realm="Digest:DF67", nonce="abc==", stale="false",qop="auth""#,
        )
        .unwrap();
        assert_eq!(c.realm, "Digest:DF67");
        assert_eq!(c.nonce, "abc==");
        assert_eq!(c.qop.as_deref(), Some("auth"));
    }

    #[test]
    fn rfc2617_example() {
        // RFC 2617 section 3.5 example.
        let c = Challenge {
            realm: "testrealm@host.com".into(),
            nonce: "dcd98b7102dd2f0e8b11d0f600bfb0c093".into(),
            qop: Some("auth".into()),
            opaque: Some("5ccc069c403ebaf9f0171e9517f40e41".into()),
        };
        let h = authorization(
            &c,
            "Mufasa",
            "Circle Of Life",
            "GET",
            "/dir/index.html",
            1,
            "0a4f113b",
        );
        assert!(
            h.contains("response=\"6629fae49393a05397450978507c4ef1\""),
            "{h}"
        );
    }
}
