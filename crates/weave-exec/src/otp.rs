//! One-time codes: `otp.totp` (authenticator apps), `otp.email` (codes or
//! links sent by mail, read over IMAP) and `otp.smsNumber` / `otp.sms`
//! (phone numbers rented from an SMS service).

use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use chrono::{DateTime, Local, Utc};
use futures::TryStreamExt;
use hmac::{Hmac, Mac};
use serde_json::{Value, json};
use tokio::io::{AsyncRead, AsyncWrite};

use crate::StepError;

fn params(msg: impl Into<String>) -> StepError {
    StepError::Params(msg.into())
}

// ---- TOTP ------------------------------------------------------------------

macro_rules! hmac_of {
    ($d:ty, $key:expr, $msg:expr) => {{
        let mut m = Hmac::<$d>::new_from_slice($key).expect("any key size");
        m.update($msg);
        m.finalize().into_bytes().to_vec()
    }};
}

/// TOTP settings. `secret` may be the base32 seed or a whole
/// `otpauth://totp/...` URI from a QR code, which also sets the rest.
#[derive(Debug, Clone, PartialEq)]
pub struct Totp {
    pub key: Vec<u8>,
    pub digits: u32,
    pub period: u64,
    pub algorithm: String,
}

impl Totp {
    pub fn parse(secret: &str) -> Result<Self, StepError> {
        let mut t = Totp {
            key: Vec::new(),
            digits: 6,
            period: 30,
            algorithm: "SHA1".into(),
        };
        let mut seed = secret.trim().to_owned();
        if let Some(rest) = secret.trim().strip_prefix("otpauth://") {
            let query = rest.split_once('?').map(|(_, q)| q).unwrap_or("");
            seed = String::new();
            for pair in query.split('&') {
                let (k, v) = pair.split_once('=').unwrap_or((pair, ""));
                match k.to_ascii_lowercase().as_str() {
                    "secret" => seed = v.to_owned(),
                    "digits" => t.digits = v.parse().map_err(|_| params("bad digits"))?,
                    "period" => t.period = v.parse().map_err(|_| params("bad period"))?,
                    "algorithm" => t.algorithm = v.to_ascii_uppercase(),
                    _ => {}
                }
            }
        }
        t.key = base32(&seed).ok_or_else(|| params("TOTP secret is not valid base32"))?;
        if t.key.is_empty() {
            return Err(params("TOTP secret is empty"));
        }
        Ok(t)
    }

    /// The code for a Unix time, in seconds.
    pub fn code_at(&self, unix: u64) -> Result<String, StepError> {
        if !(4..=10).contains(&self.digits) || self.period == 0 {
            return Err(params("digits must be 4 to 10 and period above 0"));
        }
        let counter = (unix / self.period).to_be_bytes();
        let hash = match self.algorithm.as_str() {
            "SHA1" => hmac_of!(sha1::Sha1, &self.key, &counter),
            "SHA256" => hmac_of!(sha2::Sha256, &self.key, &counter),
            "SHA512" => hmac_of!(sha2::Sha512, &self.key, &counter),
            other => return Err(params(format!("unknown TOTP algorithm '{other}'"))),
        };
        let off = (hash[hash.len() - 1] & 0x0f) as usize;
        let bin = u32::from_be_bytes([hash[off], hash[off + 1], hash[off + 2], hash[off + 3]])
            & 0x7fff_ffff;
        let code = u64::from(bin) % 10u64.pow(self.digits);
        Ok(format!("{code:0width$}", width = self.digits as usize))
    }
}

/// RFC 4648 base32, ignoring case, spaces, dashes and padding.
fn base32(s: &str) -> Option<Vec<u8>> {
    let mut out = Vec::new();
    let (mut buf, mut bits) = (0u64, 0u32);
    for c in s.chars().filter(|c| !matches!(c, ' ' | '-' | '=')) {
        let v = match c.to_ascii_uppercase() {
            c @ 'A'..='Z' => c as u64 - 'A' as u64,
            c @ '2'..='7' => c as u64 - '2' as u64 + 26,
            _ => return None,
        };
        buf = (buf << 5) | v;
        bits += 5;
        if bits >= 8 {
            bits -= 8;
            out.push((buf >> bits) as u8);
            buf &= (1 << bits) - 1;
        }
    }
    Some(out)
}

/// The current code. When it has fewer than `min_valid` seconds left, wait
/// for the next one so it is not stale by the time the form is sent.
pub async fn totp_now(t: &Totp, min_valid: u64) -> Result<(String, u64), StepError> {
    let now = unix_now();
    let left = t.period - now % t.period;
    if left < min_valid.min(t.period - 1) {
        tokio::time::sleep(Duration::from_secs(left)).await;
        let now = unix_now();
        return Ok((t.code_at(now)?, t.period - now % t.period));
    }
    Ok((t.code_at(now)?, left))
}

fn unix_now() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0)
}

// ---- e-mail over IMAP ------------------------------------------------------

pub struct MailQuery {
    pub host: String,
    pub port: u16,
    pub tls: bool,
    pub user: String,
    pub password: String,
    pub folder: String,
    pub from: Option<String>,
    pub subject: Option<String>,
    pub pattern: regex::Regex,
    pub look_back: Duration,
    pub poll: Duration,
    pub timeout: Duration,
}

/// What was found: the match and the mail it came from.
pub struct MailHit {
    pub value: String,
    pub from: String,
    pub subject: String,
    pub date: String,
}

fn mail_err(e: impl std::fmt::Display) -> StepError {
    StepError::Net(format!("mailbox: {e}"))
}

/// Wait for a mail that arrived after the step started (or up to
/// `look_back` before) and matches; return the first `pattern` match.
pub async fn wait_for_mail(q: &MailQuery) -> Result<MailHit, StepError> {
    let tcp = tokio::time::timeout(
        Duration::from_secs(20),
        tokio::net::TcpStream::connect((q.host.as_str(), q.port)),
    )
    .await
    .map_err(|_| mail_err("connection timed out"))?
    .map_err(mail_err)?;
    if !q.tls {
        return poll_mailbox(tcp, q).await;
    }
    use rustls_platform_verifier::ConfigVerifierExt;
    let config = tokio_rustls::rustls::ClientConfig::with_platform_verifier().map_err(mail_err)?;
    let name =
        tokio_rustls::rustls::pki_types::ServerName::try_from(q.host.clone()).map_err(mail_err)?;
    let tls = tokio_rustls::TlsConnector::from(std::sync::Arc::new(config))
        .connect(name, tcp)
        .await
        .map_err(mail_err)?;
    poll_mailbox(tls, q).await
}

async fn poll_mailbox<T>(stream: T, q: &MailQuery) -> Result<MailHit, StepError>
where
    T: AsyncRead + AsyncWrite + Unpin + Send + std::fmt::Debug,
{
    let started = Utc::now();
    let not_before = started - chrono::Duration::from_std(q.look_back).unwrap_or_default();
    let deadline = Instant::now() + q.timeout;

    let mut client = async_imap::Client::new(stream);
    client
        .read_response()
        .await
        .map_err(mail_err)?
        .ok_or_else(|| mail_err("server closed the connection"))?;
    let mut session = client
        .login(&q.user, &q.password)
        .await
        .map_err(|(e, _)| mail_err(format!("login failed: {e}")))?;

    let mut criteria = format!(
        "SINCE {}",
        not_before.with_timezone(&Local).format("%d-%b-%Y")
    );
    if let Some(f) = &q.from {
        criteria.push_str(&format!(" FROM {}", imap_quote(f)));
    }
    if let Some(s) = &q.subject {
        criteria.push_str(&format!(" SUBJECT {}", imap_quote(s)));
    }

    let mut seen = std::collections::HashSet::new();
    loop {
        // Re-selecting makes the server report mail that came in meanwhile.
        session.examine(&q.folder).await.map_err(mail_err)?;
        let mut uids: Vec<u32> = session
            .uid_search(&criteria)
            .await
            .map_err(mail_err)?
            .into_iter()
            .filter(|u| !seen.contains(u))
            .collect();
        uids.sort_unstable_by(|a, b| b.cmp(a));
        if !uids.is_empty() {
            let set = uids
                .iter()
                .map(u32::to_string)
                .collect::<Vec<_>>()
                .join(",");
            let fetched: Vec<_> = session
                .uid_fetch(&set, "(UID INTERNALDATE BODY.PEEK[])")
                .await
                .map_err(mail_err)?
                .try_collect()
                .await
                .map_err(mail_err)?;
            let mut hits = Vec::new();
            for f in &fetched {
                let Some(uid) = f.uid else { continue };
                seen.insert(uid);
                let date = f.internal_date().map(|d| d.with_timezone(&Utc));
                if date.is_some_and(|d| d < not_before) {
                    continue;
                }
                let Some(raw) = f.body() else { continue };
                if let Some(hit) = match_mail(raw, &q.pattern, date) {
                    hits.push((date, uid, hit));
                }
            }
            // Newest mail wins: a resent code replaces the old one.
            hits.sort_by_key(|h| std::cmp::Reverse((h.0, h.1)));
            if let Some((_, _, hit)) = hits.into_iter().next() {
                let _ = session.logout().await;
                return Ok(hit);
            }
        }
        if Instant::now() + q.poll > deadline {
            let _ = session.logout().await;
            return Err(mail_err(format!(
                "no matching mail in '{}' within {}s",
                q.folder,
                q.timeout.as_secs()
            )));
        }
        tokio::time::sleep(q.poll).await;
    }
}

fn imap_quote(s: &str) -> String {
    format!("\"{}\"", s.replace('\\', "\\\\").replace('"', "\\\""))
}

/// Look for `pattern` in the subject, then the text body, then the HTML
/// (so links in `href`s are found too).
fn match_mail(raw: &[u8], pattern: &regex::Regex, date: Option<DateTime<Utc>>) -> Option<MailHit> {
    let msg = mail_parser::MessageParser::default().parse(raw)?;
    let subject = msg.subject().unwrap_or_default().to_owned();
    let text = msg.body_text(0).map(|t| t.into_owned()).unwrap_or_default();
    let html = msg.body_html(0).map(|t| t.into_owned()).unwrap_or_default();
    let group = if pattern.captures_len() > 1 { 1 } else { 0 };
    let value = [&subject, &text, &html].into_iter().find_map(|part| {
        pattern
            .captures(part)
            .and_then(|c| c.get(group))
            .map(|m| m.as_str().replace("&amp;", "&"))
    })?;
    let from = msg
        .from()
        .and_then(|a| a.first())
        .and_then(|a| a.address())
        .unwrap_or_default()
        .to_owned();
    Some(MailHit {
        value,
        from,
        subject,
        date: date.map(|d| d.to_rfc3339()).unwrap_or_default(),
    })
}

// ---- SMS number services ---------------------------------------------------

/// Which API a service speaks. `5sim` has its own REST API; most other
/// services (Grizzly SMS, SMSHub, HeroSMS, ...) copy the old SMS-Activate
/// `handler_api.php` protocol, so any such URL works.
pub enum SmsApi {
    FiveSim { base: String },
    Handler { url: String },
}

impl SmsApi {
    pub fn from(service: &str) -> Result<Self, StepError> {
        match service {
            "5sim" => Ok(Self::FiveSim {
                base: "https://5sim.net/v1".into(),
            }),
            s if s.starts_with("5sim+") => Ok(Self::FiveSim {
                base: s["5sim+".len()..].trim_end_matches('/').into(),
            }),
            s if s.starts_with("http://") || s.starts_with("https://") => {
                Ok(Self::Handler { url: s.into() })
            }
            other => Err(params(format!(
                "unknown SMS service '{other}': use \"5sim\" or the URL of a handler_api.php compatible service"
            ))),
        }
    }
}

/// A rented number.
pub struct SmsOrder {
    pub id: String,
    pub phone: String,
}

fn sms_err(e: impl std::fmt::Display) -> StepError {
    StepError::Net(format!("SMS service: {e}"))
}

fn http() -> Result<reqwest::Client, StepError> {
    reqwest::Client::builder()
        .timeout(Duration::from_secs(30))
        .build()
        .map_err(sms_err)
}

async fn five_sim(key: &str, url: String) -> Result<Value, StepError> {
    let res = http()?
        .get(url)
        .bearer_auth(key)
        .header("accept", "application/json")
        .send()
        .await
        .map_err(sms_err)?;
    let status = res.status();
    let body = res.text().await.map_err(sms_err)?;
    if !status.is_success() {
        return Err(sms_err(format!("{status}: {}", body.trim())));
    }
    serde_json::from_str(&body).map_err(|_| sms_err(body.trim().to_owned()))
}

async fn handler(url: &str, key: &str, query: &[(&str, &str)]) -> Result<String, StepError> {
    let mut q = vec![("api_key", key)];
    q.extend_from_slice(query);
    let url = reqwest::Url::parse_with_params(url, &q).map_err(sms_err)?;
    let res = http()?.get(url).send().await.map_err(sms_err)?;
    Ok(res.text().await.map_err(sms_err)?.trim().to_owned())
}

pub async fn rent_number(
    api: &SmsApi,
    key: &str,
    product: &str,
    country: &str,
    operator: &str,
) -> Result<SmsOrder, StepError> {
    match api {
        SmsApi::FiveSim { base } => {
            let v = five_sim(
                key,
                format!("{base}/user/buy/activation/{country}/{operator}/{product}"),
            )
            .await?;
            let id = v["id"].as_i64().map(|i| i.to_string());
            let phone = v["phone"].as_str().map(str::to_owned);
            match (id, phone) {
                (Some(id), Some(phone)) => Ok(SmsOrder { id, phone }),
                _ => Err(sms_err(v)),
            }
        }
        SmsApi::Handler { url } => {
            let mut q = vec![("action", "getNumber"), ("service", product)];
            if !country.is_empty() && country != "any" {
                q.push(("country", country));
            }
            if !operator.is_empty() && operator != "any" {
                q.push(("operator", operator));
            }
            let text = handler(url, key, &q).await?;
            // ACCESS_NUMBER:<id>:<phone>
            let mut parts = text.splitn(3, ':');
            match (parts.next(), parts.next(), parts.next()) {
                (Some("ACCESS_NUMBER"), Some(id), Some(phone)) => Ok(SmsOrder {
                    id: id.into(),
                    phone: phone.into(),
                }),
                _ => Err(sms_err(text)),
            }
        }
    }
}

/// Poll until the number gets a message; return the code (or the `pattern`
/// match in the full text). On timeout the order is cancelled when asked,
/// so services refund it.
pub async fn wait_for_sms(
    api: &SmsApi,
    key: &str,
    id: &str,
    pattern: Option<&regex::Regex>,
    poll: Duration,
    timeout: Duration,
    cancel_on_timeout: bool,
) -> Result<(String, String), StepError> {
    let deadline = Instant::now() + timeout;
    loop {
        if let Some(found) = check_sms(api, key, id, pattern).await? {
            return Ok(found);
        }
        if Instant::now() + poll > deadline {
            if cancel_on_timeout {
                let _ = set_done(api, key, id, false).await;
            }
            return Err(sms_err(format!(
                "no SMS for order {id} within {}s{}",
                timeout.as_secs(),
                if cancel_on_timeout {
                    "; the order was cancelled"
                } else {
                    ""
                }
            )));
        }
        tokio::time::sleep(poll).await;
    }
}

async fn check_sms(
    api: &SmsApi,
    key: &str,
    id: &str,
    pattern: Option<&regex::Regex>,
) -> Result<Option<(String, String)>, StepError> {
    let pick = |code: &str, text: &str| -> Option<(String, String)> {
        match pattern {
            Some(re) => {
                let g = if re.captures_len() > 1 { 1 } else { 0 };
                re.captures(text)
                    .and_then(|c| c.get(g))
                    .map(|m| (m.as_str().to_owned(), text.to_owned()))
            }
            None if !code.is_empty() => Some((code.to_owned(), text.to_owned())),
            None => {
                let re = regex::Regex::new(r"\b(\d{4,8})\b").expect("valid");
                re.captures(text)
                    .and_then(|c| c.get(1))
                    .map(|m| (m.as_str().to_owned(), text.to_owned()))
            }
        }
    };
    match api {
        SmsApi::FiveSim { base } => {
            let v = five_sim(key, format!("{base}/user/check/{id}")).await?;
            let status = v["status"].as_str().unwrap_or_default();
            // Newest message last.
            if let Some(sms) = v["sms"].as_array().and_then(|a| a.last()) {
                let code = sms["code"].as_str().unwrap_or_default();
                let text = sms["text"].as_str().unwrap_or_default();
                if let Some(found) = pick(code, text) {
                    return Ok(Some(found));
                }
            }
            if matches!(status, "CANCELED" | "TIMEOUT" | "BANNED") {
                return Err(sms_err(format!("order {id} is {status}")));
            }
            Ok(None)
        }
        SmsApi::Handler { url } => {
            let text = handler(url, key, &[("action", "getStatus"), ("id", id)]).await?;
            if let Some(code) = text.strip_prefix("STATUS_OK:") {
                return Ok(pick(code, code));
            }
            if text.starts_with("STATUS_WAIT") {
                return Ok(None);
            }
            Err(sms_err(text))
        }
    }
}

/// Tell the service the number is finished (`ok`) or not needed any more.
pub async fn set_done(api: &SmsApi, key: &str, id: &str, ok: bool) -> Result<(), StepError> {
    match api {
        SmsApi::FiveSim { base } => {
            let verb = if ok { "finish" } else { "cancel" };
            five_sim(key, format!("{base}/user/{verb}/{id}")).await?;
        }
        SmsApi::Handler { url } => {
            let status = if ok { "6" } else { "8" };
            handler(
                url,
                key,
                &[("action", "setStatus"), ("id", id), ("status", status)],
            )
            .await?;
        }
    }
    Ok(())
}

pub fn order_json(service: &str, o: &SmsOrder) -> Value {
    json!({ "id": o.id, "phone": o.phone, "service": service })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rfc6238_vectors() {
        // RFC 6238 appendix B, 8 digits.
        let sha1 = Totp {
            key: b"12345678901234567890".to_vec(),
            digits: 8,
            period: 30,
            algorithm: "SHA1".into(),
        };
        assert_eq!(sha1.code_at(59).unwrap(), "94287082");
        assert_eq!(sha1.code_at(1111111109).unwrap(), "07081804");
        assert_eq!(sha1.code_at(20000000000).unwrap(), "65353130");
        let sha256 = Totp {
            key: b"12345678901234567890123456789012".to_vec(),
            algorithm: "SHA256".into(),
            ..sha1.clone()
        };
        assert_eq!(sha256.code_at(59).unwrap(), "46119246");
        let sha512 = Totp {
            key: b"1234567890123456789012345678901234567890123456789012345678901234".to_vec(),
            algorithm: "SHA512".into(),
            ..sha1
        };
        assert_eq!(sha512.code_at(59).unwrap(), "90693936");
        assert_eq!(sha512.code_at(1111111111).unwrap(), "99943326");
    }

    #[test]
    fn base32_and_uri() {
        assert_eq!(base32("MZXW6YTBOI======").unwrap(), b"foobar");
        assert_eq!(base32("mzxw 6ytb oi").unwrap(), b"foobar");
        assert!(base32("not base32!").is_none());
        let t = Totp::parse(
            "otpauth://totp/Shop:me?secret=GEZDGNBVGY3TQOJQGEZDGNBVGY3TQOJQ&issuer=Shop&digits=8",
        )
        .unwrap();
        assert_eq!(t.digits, 8);
        assert_eq!(t.key, b"12345678901234567890");
        assert_eq!(t.code_at(59).unwrap(), "94287082");
    }

    #[test]
    fn finds_code_and_link_in_mail() {
        let raw = b"From: Shop <no-reply@shop.test>\r\nSubject: Your code\r\nContent-Type: text/html\r\n\r\n<p>Code: <b>482913</b></p><a href=\"https://shop.test/verify?t=abc&amp;u=1\">Verify</a>";
        let re = regex::Regex::new(r"\b(\d{6})\b").unwrap();
        let hit = match_mail(raw, &re, None).unwrap();
        assert_eq!(hit.value, "482913");
        assert_eq!(hit.from, "no-reply@shop.test");
        let link = regex::Regex::new(r#"https://shop\.test/verify[^"'\s<]+"#).unwrap();
        assert_eq!(
            match_mail(raw, &link, None).unwrap().value,
            "https://shop.test/verify?t=abc&u=1"
        );
    }
}
