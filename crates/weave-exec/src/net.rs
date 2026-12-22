//! HTTP for `net.httpRequest` and `net.download`: requests leave through the
//! browser's proxy with its user agent and cookies, so the site sees the same
//! visitor as in the browser.

use std::path::Path;
use std::time::Duration;

use futures::StreamExt;
use serde_json::{Map, Value, json};
use tokio::io::AsyncWriteExt;
use weave_browser::BrowserDriver;

use crate::StepError;

fn net_err(e: impl std::fmt::Display) -> StepError {
    StepError::Net(e.to_string())
}

/// What to send.
pub struct Request {
    pub url: String,
    pub method: String,
    pub headers: Vec<(String, String)>,
    pub body: Option<Body>,
    /// Send the browser's cookies, user agent and proxy (default true).
    pub as_browser: bool,
    pub timeout: Duration,
}

pub enum Body {
    Text(String),
    Json(Value),
}

async fn client<D: BrowserDriver>(
    driver: &mut D,
    req: &Request,
) -> Result<reqwest::RequestBuilder, StepError> {
    let mut b = reqwest::Client::builder()
        .timeout(req.timeout)
        .redirect(reqwest::redirect::Policy::limited(10));
    let mut headers = Vec::new();
    if req.as_browser {
        if let Some(proxy) = driver.proxy() {
            b = b.proxy(reqwest::Proxy::all(&proxy).map_err(net_err)?);
        }
        let ua = driver.user_agent().await?;
        if !ua.is_empty() {
            b = b.user_agent(ua);
        }
        let cookies = driver.cookie_header(&req.url).await?;
        if !cookies.is_empty() {
            headers.push(("cookie".to_owned(), cookies));
        }
    }
    let method = reqwest::Method::from_bytes(req.method.to_uppercase().as_bytes())
        .map_err(|_| StepError::Params(format!("bad method '{}'", req.method)))?;
    let mut rb = b.build().map_err(net_err)?.request(method, &req.url);
    for (k, v) in headers.iter().chain(&req.headers) {
        rb = rb.header(k, v);
    }
    rb = match &req.body {
        Some(Body::Json(v)) => rb.json(v),
        Some(Body::Text(t)) => rb.body(t.clone()),
        None => rb,
    };
    Ok(rb)
}

/// Run a request and describe the response as a variable value:
/// `{status, url, headers, body}`; `body` is parsed when it is JSON.
pub async fn http<D: BrowserDriver>(driver: &mut D, req: Request) -> Result<Value, StepError> {
    let res = client(driver, &req).await?.send().await.map_err(net_err)?;
    let status = res.status().as_u16();
    let url = res.url().to_string();
    let mut headers = Map::new();
    for (k, v) in res.headers() {
        headers.insert(k.to_string(), json!(v.to_str().unwrap_or_default()));
    }
    let is_json = headers
        .get("content-type")
        .and_then(Value::as_str)
        .is_some_and(|c| c.contains("json"));
    let text = res.text().await.map_err(net_err)?;
    let body = if is_json {
        serde_json::from_str(&text).unwrap_or(Value::String(text))
    } else {
        Value::String(text)
    };
    Ok(json!({ "status": status, "url": url, "headers": headers, "body": body }))
}

/// Stream a URL to a file. Returns `{path, status, bytes}`.
pub async fn download<D: BrowserDriver>(
    driver: &mut D,
    req: Request,
    path: &Path,
) -> Result<Value, StepError> {
    let res = client(driver, &req).await?.send().await.map_err(net_err)?;
    let status = res.status();
    if !status.is_success() {
        return Err(StepError::Net(format!("{} answered {status}", req.url)));
    }
    if let Some(dir) = path.parent().filter(|d| !d.as_os_str().is_empty()) {
        weave_schema::private_fs::create_dir_all(dir).map_err(net_err)?;
    }
    let mut file =
        tokio::fs::File::from_std(weave_schema::private_fs::create(path).map_err(net_err)?);
    let mut bytes = 0u64;
    let mut stream = res.bytes_stream();
    while let Some(chunk) = stream.next().await {
        let chunk = chunk.map_err(net_err)?;
        bytes += chunk.len() as u64;
        file.write_all(&chunk).await.map_err(net_err)?;
    }
    file.flush().await.map_err(net_err)?;
    Ok(json!({ "path": path, "status": status.as_u16(), "bytes": bytes }))
}
