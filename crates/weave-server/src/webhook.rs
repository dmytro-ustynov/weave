//! Webhooks: when a run ends, POST its result to a URL.

use std::collections::BTreeMap;
use std::time::Duration;

use hmac::{Hmac, Mac};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use weave_schema::Secrets;

/// A URL, or the URL with options.
#[derive(Debug, Clone, Deserialize, Serialize, schemars::JsonSchema)]
#[serde(untagged)]
pub enum WebhookSpec {
    Url(String),
    Full(Webhook),
}

#[derive(Debug, Clone, Deserialize, Serialize, schemars::JsonSchema)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct Webhook {
    /// Where to POST; `{{secret:name}}` works here and in headers.
    pub url: String,
    /// Call only when at least one job failed.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub only_failed: bool,
    /// Extra request headers, e.g. `Authorization`.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub headers: BTreeMap<String, String>,
    /// Signs the body: `X-Weave-Signature: sha256=<hex HMAC>` with this key.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub signing_secret: Option<String>,
}

impl WebhookSpec {
    pub fn full(&self) -> Webhook {
        match self {
            Self::Url(url) => Webhook {
                url: url.clone(),
                only_failed: false,
                headers: BTreeMap::new(),
                signing_secret: None,
            },
            Self::Full(w) => w.clone(),
        }
    }
}

/// Send `payload`, retrying twice. Failures are logged, never fatal.
pub async fn send(spec: &WebhookSpec, secrets: &Secrets, failed: bool, payload: &Value) {
    let hook = spec.full();
    if hook.only_failed && !failed {
        return;
    }
    if let Err(e) = try_send(&hook, secrets, payload).await {
        tracing::warn!("webhook: {}", secrets.mask(&e));
    }
}

async fn try_send(hook: &Webhook, secrets: &Secrets, payload: &Value) -> Result<(), String> {
    let url = secrets.resolve(&hook.url).map_err(|e| e.to_string())?;
    let body = serde_json::to_vec(payload).map_err(|e| e.to_string())?;
    let client = reqwest::Client::builder()
        .timeout(Duration::from_secs(20))
        .build()
        .map_err(|e| e.to_string())?;
    let mut last = String::new();
    for (attempt, wait) in [0u64, 2, 10].into_iter().enumerate() {
        tokio::time::sleep(Duration::from_secs(wait)).await;
        let mut req = client
            .post(&url)
            .header("content-type", "application/json")
            .header("user-agent", concat!("Weave/", env!("CARGO_PKG_VERSION")));
        for (k, v) in &hook.headers {
            req = req.header(k, secrets.resolve(v).map_err(|e| e.to_string())?);
        }
        if let Some(key) = &hook.signing_secret {
            let key = secrets.resolve(key).map_err(|e| e.to_string())?;
            let mut mac =
                Hmac::<sha2::Sha256>::new_from_slice(key.as_bytes()).expect("any key size");
            mac.update(&body);
            let hex: String = mac
                .finalize()
                .into_bytes()
                .iter()
                .map(|b| format!("{b:02x}"))
                .collect();
            req = req.header("x-weave-signature", format!("sha256={hex}"));
        }
        match req.body(body.clone()).send().await {
            Ok(r) if r.status().is_success() => return Ok(()),
            Ok(r) => last = format!("{} answered {}", hook_host(&url), r.status()),
            Err(e) => last = format!("{}: {e}", hook_host(&url)),
        }
        tracing::debug!(attempt, "webhook attempt failed: {last}");
    }
    Err(last)
}

/// Host only, so logs never carry tokens from the URL's path or query.
fn hook_host(url: &str) -> String {
    reqwest::Url::parse(url)
        .ok()
        .and_then(|u| u.host_str().map(str::to_owned))
        .unwrap_or_else(|| "webhook".into())
}
