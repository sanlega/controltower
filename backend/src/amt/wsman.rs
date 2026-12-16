//! WS-Management client (SOAP 1.2 + WS-Addressing + WS-Enumeration) with HTTP Digest.

use std::net::SocketAddr;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::Duration;

use tokio::sync::Mutex;

use super::AmtError;
use super::digest::{self, Challenge};
use super::xml::{self, Element};

pub const NS_ADDR: &str = "http://schemas.xmlsoap.org/ws/2004/08/addressing";
pub const NS_WSMAN: &str = "http://schemas.dmtf.org/wbem/wsman/1/wsman.xsd";
pub const NS_ENUM: &str = "http://schemas.xmlsoap.org/ws/2004/09/enumeration";
pub const ANONYMOUS: &str = "http://schemas.xmlsoap.org/ws/2004/08/addressing/role/anonymous";
const ACT_GET: &str = "http://schemas.xmlsoap.org/ws/2004/09/transfer/Get";
const ACT_PUT: &str = "http://schemas.xmlsoap.org/ws/2004/09/transfer/Put";
const ACT_ENUM: &str = "http://schemas.xmlsoap.org/ws/2004/09/enumeration/Enumerate";
const ACT_PULL: &str = "http://schemas.xmlsoap.org/ws/2004/09/enumeration/Pull";

/// Full resource URI for a CIM/AMT/IPS class name.
pub fn resource_uri(class: &str) -> String {
    let base = if class.starts_with("CIM_") {
        "http://schemas.dmtf.org/wbem/wscim/1/cim-schema/2/"
    } else if class.starts_with("IPS_") {
        "http://intel.com/wbem/wscim/1/ips-schema/1/"
    } else {
        "http://intel.com/wbem/wscim/1/amt-schema/1/"
    };
    format!("{base}{class}")
}

pub type Selectors<'a> = &'a [(&'a str, &'a str)];

/// Endpoint reference (EPR) to a CIM instance, as used in method parameters.
pub fn epr(class: &str, selectors: Selectors) -> String {
    let mut s = format!(
        "<Address xmlns=\"{NS_ADDR}\">{ANONYMOUS}</Address><ReferenceParameters xmlns=\"{NS_ADDR}\"><ResourceURI xmlns=\"{NS_WSMAN}\">{}</ResourceURI><SelectorSet xmlns=\"{NS_WSMAN}\">",
        resource_uri(class)
    );
    for (k, v) in selectors {
        s.push_str(&format!(
            "<Selector Name=\"{}\">{}</Selector>",
            xml::escape(k),
            xml::escape(v)
        ));
    }
    s.push_str("</SelectorSet></ReferenceParameters>");
    s
}

pub struct WsmanClient {
    http: reqwest::Client,
    url: String,
    user: String,
    pass: String,
    challenge: Mutex<Option<(Challenge, u32)>>,
    msg_id: AtomicU64,
}

impl std::fmt::Debug for WsmanClient {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("WsmanClient")
            .field("url", &self.url)
            .field("user", &self.user)
            .finish_non_exhaustive()
    }
}

impl WsmanClient {
    /// `addr` must already be resolved and checked against the network policy.
    pub fn new(
        addr: SocketAddr,
        tls: bool,
        user: &str,
        pass: &str,
        timeout: Duration,
    ) -> Result<Self, AmtError> {
        let scheme = if tls { "https" } else { "http" };
        let http = reqwest::Client::builder()
            .no_proxy()
            .connect_timeout(Duration::from_secs(5).min(timeout))
            .timeout(timeout)
            // AMT ships self-signed certificates; certificate pinning is a documented future item.
            .tls_danger_accept_invalid_certs(tls)
            .build()
            .map_err(|e| AmtError::Protocol(format!("cliente HTTP: {e}")))?;
        Ok(WsmanClient {
            http,
            url: format!("{scheme}://{addr}/wsman"),
            user: user.into(),
            pass: pass.into(),
            challenge: Mutex::new(None),
            msg_id: AtomicU64::new(1),
        })
    }

    async fn post(&self, body: &str) -> Result<String, AmtError> {
        // Reuse the last challenge (nc++); on 401 take the fresh challenge and retry once.
        for attempt in 0..2 {
            let auth = {
                let mut g = self.challenge.lock().await;
                g.as_mut().map(|(ch, nc)| {
                    *nc += 1;
                    digest::authorization(
                        ch,
                        &self.user,
                        &self.pass,
                        "POST",
                        "/wsman",
                        *nc,
                        &digest::random_hex(16),
                    )
                })
            };
            let mut req = self
                .http
                .post(&self.url)
                .header("Content-Type", "application/soap+xml;charset=UTF-8")
                .body(body.to_string());
            if let Some(a) = auth {
                req = req.header("Authorization", a);
            }
            let resp = req.send().await.map_err(map_reqwest)?;
            let status = resp.status();
            if status.as_u16() == 401 {
                let ch = resp
                    .headers()
                    .get_all("www-authenticate")
                    .iter()
                    .filter_map(|v| v.to_str().ok())
                    .find_map(digest::parse_challenge);
                match ch {
                    Some(ch) => *self.challenge.lock().await = Some((ch, 0)),
                    None => return Err(AmtError::Protocol("401 sin desafío Digest".into())),
                }
                // First 401: no/stale nonce. A 401 with a fresh nonce means bad credentials.
                if attempt == 1 {
                    return Err(AmtError::Auth);
                }
                continue;
            }
            let text = resp.text().await.map_err(map_reqwest)?;
            // AMT returns faults with HTTP 400/500 and a SOAP body; parse those instead of failing on status.
            if !status.is_success() && !text.contains("Envelope") {
                return Err(AmtError::Protocol(format!("HTTP {status}")));
            }
            return Ok(text);
        }
        Err(AmtError::Auth)
    }

    fn envelope(
        &self,
        action: &str,
        resource: &str,
        selectors: Selectors<'_>,
        body: &str,
    ) -> String {
        let id = self.msg_id.fetch_add(1, Ordering::Relaxed);
        let mut sel = String::new();
        if !selectors.is_empty() {
            sel.push_str("<w:SelectorSet>");
            for (k, v) in selectors {
                sel.push_str(&format!(
                    "<w:Selector Name=\"{}\">{}</w:Selector>",
                    xml::escape(k),
                    xml::escape(v)
                ));
            }
            sel.push_str("</w:SelectorSet>");
        }
        format!(
            "<?xml version=\"1.0\" encoding=\"utf-8\"?><Envelope xmlns=\"http://www.w3.org/2003/05/soap-envelope\" xmlns:a=\"{NS_ADDR}\" xmlns:w=\"{NS_WSMAN}\"><Header><a:Action>{action}</a:Action><a:To>/wsman</a:To><w:ResourceURI>{resource}</w:ResourceURI><a:MessageID>{id}</a:MessageID><a:ReplyTo><a:Address>{ANONYMOUS}</a:Address></a:ReplyTo><w:OperationTimeout>PT60S</w:OperationTimeout>{sel}</Header><Body>{body}</Body></Envelope>"
        )
    }

    /// Send and return the SOAP Body element, converting SOAP faults into errors.
    async fn call(
        &self,
        action: &str,
        resource: &str,
        selectors: Selectors<'_>,
        body: &str,
    ) -> Result<Element, AmtError> {
        let env = self.envelope(action, resource, selectors, body);
        let class = resource.rsplit('/').next().unwrap_or(resource);
        tracing::debug!(target: "wsman", action = action.rsplit('/').next().unwrap_or(action), class, "request");
        let text = self.post(&env).await?;
        let root = xml::parse(&text).map_err(AmtError::Protocol)?;
        let body = root
            .child("Body")
            .cloned()
            .ok_or_else(|| AmtError::Protocol("respuesta SOAP sin Body".into()))?;
        if let Some(f) = body.child("Fault") {
            let sub = f
                .find("Subcode")
                .and_then(|s| s.child("Value"))
                .map(|v| v.text.trim().to_string());
            let code = sub
                .or_else(|| f.find("Value").map(|v| v.text.trim().to_string()))
                .unwrap_or_default();
            let reason = f
                .find("Text")
                .map(|t| t.text.trim().to_string())
                .unwrap_or_default();
            tracing::debug!(target: "wsman", class, code, "fault");
            return Err(AmtError::Fault {
                class: class.into(),
                code: strip_prefix(&code),
                reason,
            });
        }
        Ok(body)
    }

    /// Get a single instance (the class element).
    pub async fn get(&self, class: &str, selectors: Selectors<'_>) -> Result<Element, AmtError> {
        let body = self
            .call(ACT_GET, &resource_uri(class), selectors, "")
            .await?;
        body.children
            .into_iter()
            .next()
            .ok_or_else(|| AmtError::Protocol(format!("{class}: respuesta vacía")))
    }

    /// Enumerate + Pull all instances of a class.
    pub async fn enumerate(&self, class: &str) -> Result<Vec<Element>, AmtError> {
        let uri = resource_uri(class);
        let body = self
            .call(
                ACT_ENUM,
                &uri,
                &[],
                &format!("<Enumerate xmlns=\"{NS_ENUM}\"/>"),
            )
            .await?;
        let mut ctx = body
            .find("EnumerationContext")
            .map(|e| e.text.trim().to_string())
            .ok_or_else(|| AmtError::Protocol(format!("{class}: sin EnumerationContext")))?;
        let mut items = Vec::new();
        for _ in 0..64 {
            let pull = format!(
                "<Pull xmlns=\"{NS_ENUM}\"><EnumerationContext>{}</EnumerationContext><MaxElements>999</MaxElements><MaxCharacters>99999</MaxCharacters></Pull>",
                xml::escape(&ctx)
            );
            let body = self.call(ACT_PULL, &uri, &[], &pull).await?;
            if let Some(i) = body.find("Items") {
                items.extend(i.children.iter().cloned());
            }
            if body.find("EndOfSequence").is_some() {
                return Ok(items);
            }
            match body.find("EnumerationContext") {
                Some(c) => ctx = c.text.trim().to_string(),
                None => return Ok(items),
            }
        }
        Ok(items)
    }

    /// Put an instance (as returned by `get`, possibly modified).
    pub async fn put(
        &self,
        class: &str,
        selectors: Selectors<'_>,
        instance: &Element,
    ) -> Result<Element, AmtError> {
        let body = self
            .call(ACT_PUT, &resource_uri(class), selectors, &instance.to_xml())
            .await?;
        body.children
            .into_iter()
            .next()
            .ok_or_else(|| AmtError::Protocol(format!("{class}: Put sin respuesta")))
    }

    /// Invoke a method; `params` is the inner XML of `<Method_INPUT>` using the `h:` prefix.
    /// Returns the output element. A non-zero ReturnValue is an error.
    pub async fn invoke(
        &self,
        class: &str,
        method: &str,
        selectors: Selectors<'_>,
        params: &str,
    ) -> Result<Element, AmtError> {
        let uri = resource_uri(class);
        let body = format!("<h:{method}_INPUT xmlns:h=\"{uri}\">{params}</h:{method}_INPUT>");
        let out = self
            .call(&format!("{uri}/{method}"), &uri, selectors, &body)
            .await?;
        let out = out
            .children
            .into_iter()
            .next()
            .ok_or_else(|| AmtError::Protocol(format!("{class}.{method}: sin salida")))?;
        match out.u32_of("ReturnValue") {
            Some(0) => Ok(out),
            Some(code) => Err(AmtError::ReturnValue {
                method: format!("{class}.{method}"),
                code,
            }),
            // HTTP 200 without ReturnValue is not proof of success.
            None => Err(AmtError::Protocol(format!(
                "{class}.{method}: respuesta sin ReturnValue"
            ))),
        }
    }
}

fn strip_prefix(s: &str) -> String {
    s.rsplit(':').next().unwrap_or(s).to_string()
}

fn map_reqwest(e: reqwest::Error) -> AmtError {
    if e.is_timeout() {
        AmtError::Timeout
    } else if e.is_connect() {
        AmtError::Offline
    } else {
        AmtError::Protocol(format!("HTTP: {}", without_url(&e)))
    }
}

fn without_url(e: &reqwest::Error) -> String {
    // reqwest error strings may embed the URL; ours never carries credentials, but keep it short.
    let s = e.to_string();
    s.split(" for url").next().unwrap_or(&s).to_string()
}
