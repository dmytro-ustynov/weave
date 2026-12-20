//! `data.sheets`: read and write Google Sheets with a service account.
//!
//! Share the spreadsheet with the service account's email, then give the
//! account's JSON key as `credentials` (a file path or a secret). Tokens are
//! cached until shortly before they expire.

use std::collections::HashMap;
use std::sync::{Mutex, OnceLock};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use serde::Deserialize;
use serde_json::{Map, Value, json};

use crate::text::url_encode;

const SCOPE: &str = "https://www.googleapis.com/auth/spreadsheets";
const API: &str = "https://sheets.googleapis.com";

#[derive(Deserialize)]
struct ServiceAccount {
    client_email: String,
    private_key: String,
    #[serde(default)]
    token_uri: Option<String>,
}

pub struct Request {
    /// read, append, update (write), clear
    pub op: String,
    pub spreadsheet: String,
    /// A1 range such as `Accounts!A:D`.
    pub range: String,
    pub values: Vec<Value>,
    /// Override the API address (tests, proxies).
    pub api_base: Option<String>,
    pub token_url: Option<String>,
    /// read: rows as objects keyed by the first row.
    pub header: bool,
}

/// The id from a spreadsheet URL, or the text itself.
pub fn spreadsheet_id(s: &str) -> String {
    match s.split_once("/spreadsheets/d/") {
        Some((_, rest)) => rest
            .split(['/', '?', '#'])
            .next()
            .unwrap_or(rest)
            .to_owned(),
        None => s.trim().to_owned(),
    }
}

fn tokens() -> &'static Mutex<HashMap<String, (String, SystemTime)>> {
    static T: OnceLock<Mutex<HashMap<String, (String, SystemTime)>>> = OnceLock::new();
    T.get_or_init(Default::default)
}

fn client() -> Result<reqwest::Client, String> {
    reqwest::Client::builder()
        .timeout(Duration::from_secs(60))
        .build()
        .map_err(|e| e.to_string())
}

async fn token(sa: &ServiceAccount, token_url: Option<&str>) -> Result<String, String> {
    let url = token_url
        .map(str::to_owned)
        .or_else(|| sa.token_uri.clone())
        .unwrap_or_else(|| "https://oauth2.googleapis.com/token".into());
    let key = format!("{}|{url}", sa.client_email);
    if let Some((t, until)) = tokens().lock().expect("tokens").get(&key)
        && *until > SystemTime::now()
    {
        return Ok(t.clone());
    }
    let now = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_err(|e| e.to_string())?
        .as_secs();
    let claims = json!({
        "iss": sa.client_email,
        "scope": SCOPE,
        "aud": url,
        "iat": now,
        "exp": now + 3600,
    });
    let key_pem = jsonwebtoken::EncodingKey::from_rsa_pem(sa.private_key.as_bytes())
        .map_err(|e| format!("bad private_key in credentials: {e}"))?;
    let jwt = jsonwebtoken::encode(
        &jsonwebtoken::Header::new(jsonwebtoken::Algorithm::RS256),
        &claims,
        &key_pem,
    )
    .map_err(|e| e.to_string())?;
    let body = format!(
        "grant_type={}&assertion={}",
        url_encode("urn:ietf:params:oauth:grant-type:jwt-bearer"),
        url_encode(&jwt)
    );
    let res = client()?
        .post(&url)
        .header("content-type", "application/x-www-form-urlencoded")
        .body(body)
        .send()
        .await
        .map_err(|e| format!("Google sign-in: {e}"))?;
    let status = res.status();
    let v: Value = res
        .json()
        .await
        .map_err(|e| format!("Google sign-in: {e}"))?;
    let Some(t) = v["access_token"].as_str() else {
        return Err(format!("Google sign-in failed ({status}): {v}"));
    };
    let ttl = v["expires_in"].as_u64().unwrap_or(3600).saturating_sub(120);
    tokens().lock().expect("tokens").insert(
        key,
        (t.to_owned(), SystemTime::now() + Duration::from_secs(ttl)),
    );
    Ok(t.to_owned())
}

fn cells(v: &Value) -> Value {
    match v {
        Value::Null => json!(""),
        Value::String(_) | Value::Number(_) | Value::Bool(_) => v.clone(),
        other => json!(other.to_string()),
    }
}

/// Rows for the API: lists as they are, objects in `header` order.
fn to_rows(values: &[Value], header: &[String]) -> Vec<Value> {
    values
        .iter()
        .map(|r| match r {
            Value::Array(a) => Value::Array(a.iter().map(cells).collect()),
            Value::Object(m) => {
                let mut row: Vec<Value> = header
                    .iter()
                    .map(|h| m.get(h).map(cells).unwrap_or(json!("")))
                    .collect();
                row.extend(
                    m.iter()
                        .filter(|(k, _)| !header.contains(k))
                        .map(|(_, v)| cells(v)),
                );
                Value::Array(row)
            }
            other => Value::Array(vec![cells(other)]),
        })
        .collect()
}

async fn api(
    method: reqwest::Method,
    url: String,
    token: &str,
    body: Option<Value>,
) -> Result<Value, String> {
    let mut req = client()?.request(method, &url).bearer_auth(token);
    if let Some(b) = body {
        req = req.json(&b);
    }
    let res = req
        .send()
        .await
        .map_err(|e| format!("Google Sheets: {e}"))?;
    let status = res.status();
    let v: Value = res.json().await.unwrap_or(Value::Null);
    if !status.is_success() {
        let msg = v["error"]["message"]
            .as_str()
            .map(str::to_owned)
            .unwrap_or_else(|| v.to_string());
        return Err(format!("Google Sheets ({status}): {msg}"));
    }
    Ok(v)
}

pub async fn call(credentials: &str, req: Request) -> Result<Value, String> {
    let sa: ServiceAccount = serde_json::from_str(credentials)
        .map_err(|e| format!("credentials are not a service-account key: {e}"))?;
    let token = token(&sa, req.token_url.as_deref()).await?;
    let base = req.api_base.as_deref().unwrap_or(API).trim_end_matches('/');
    let values_url = |suffix: &str| {
        format!(
            "{base}/v4/spreadsheets/{}/values/{}{suffix}",
            req.spreadsheet,
            url_encode(&req.range)
        )
    };
    match req.op.as_str() {
        "read" => {
            let v = api(reqwest::Method::GET, values_url(""), &token, None).await?;
            let rows = v["values"].as_array().cloned().unwrap_or_default();
            if !req.header {
                return Ok(Value::Array(rows));
            }
            let mut it = rows.into_iter();
            let keys: Vec<String> = it
                .next()
                .and_then(|r| r.as_array().cloned())
                .unwrap_or_default()
                .iter()
                .map(|k| {
                    k.as_str()
                        .map(str::to_owned)
                        .unwrap_or_else(|| k.to_string())
                })
                .collect();
            Ok(Value::Array(
                it.map(|r| {
                    let r = r.as_array().cloned().unwrap_or_default();
                    let mut m = Map::new();
                    for (i, k) in keys.iter().enumerate() {
                        m.insert(k.clone(), r.get(i).cloned().unwrap_or(json!("")));
                    }
                    Value::Object(m)
                })
                .collect(),
            ))
        }
        "append" | "update" | "write" => {
            // Objects follow the sheet's first row.
            let header: Vec<String> = if req.values.iter().any(Value::is_object) {
                let sheet = req.range.split('!').next().unwrap_or(&req.range);
                let url = format!(
                    "{base}/v4/spreadsheets/{}/values/{}",
                    req.spreadsheet,
                    url_encode(&format!("{sheet}!1:1"))
                );
                let v = api(reqwest::Method::GET, url, &token, None).await?;
                v["values"][0]
                    .as_array()
                    .map(|a| {
                        a.iter()
                            .filter_map(|x| x.as_str().map(str::to_owned))
                            .collect()
                    })
                    .unwrap_or_default()
            } else {
                Vec::new()
            };
            let body = json!({ "values": to_rows(&req.values, &header) });
            let v = if req.op == "append" {
                api(
                    reqwest::Method::POST,
                    values_url(
                        ":append?valueInputOption=USER_ENTERED&insertDataOption=INSERT_ROWS",
                    ),
                    &token,
                    Some(body),
                )
                .await?
            } else {
                api(
                    reqwest::Method::PUT,
                    values_url("?valueInputOption=USER_ENTERED"),
                    &token,
                    Some(body),
                )
                .await?
            };
            let updates = if v.get("updates").is_some() {
                &v["updates"]
            } else {
                &v
            };
            Ok(json!({
                "updatedRange": updates["updatedRange"],
                "updatedRows": updates["updatedRows"],
            }))
        }
        "clear" => {
            api(
                reqwest::Method::POST,
                values_url(":clear"),
                &token,
                Some(json!({})),
            )
            .await?;
            Ok(json!({ "cleared": req.range }))
        }
        other => Err(format!(
            "unknown sheets op '{other}' (read, append, update, clear)"
        )),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::Arc;
    use tokio::io::{AsyncReadExt, AsyncWriteExt};

    #[test]
    fn ids_from_urls() {
        assert_eq!(
            spreadsheet_id("https://docs.google.com/spreadsheets/d/1AbC_x-9/edit#gid=0"),
            "1AbC_x-9"
        );
        assert_eq!(spreadsheet_id(" 1AbC "), "1AbC");
    }

    #[test]
    fn objects_follow_the_header() {
        let rows = to_rows(
            &[json!({"b": 2, "a": "x", "c": true}), json!(["p", null])],
            &["a".into(), "b".into()],
        );
        assert_eq!(rows, vec![json!(["x", 2, true]), json!(["p", ""])]);
    }

    /// A fake Google: a token endpoint and the values API.
    async fn fake_google(seen: Arc<Mutex<Vec<String>>>) -> String {
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        tokio::spawn(async move {
            loop {
                let (mut sock, _) = listener.accept().await.unwrap();
                let seen = seen.clone();
                tokio::spawn(async move {
                    let mut buf = vec![0u8; 65536];
                    let mut n = 0;
                    // Read headers and the body announced by content-length.
                    loop {
                        let k = sock.read(&mut buf[n..]).await.unwrap();
                        n += k;
                        let text = String::from_utf8_lossy(&buf[..n]).to_string();
                        if let Some(end) = text.find("\r\n\r\n") {
                            let len = text
                                .lines()
                                .find_map(|l| {
                                    l.to_ascii_lowercase()
                                        .strip_prefix("content-length:")
                                        .map(|v| v.trim().parse::<usize>().unwrap())
                                })
                                .unwrap_or(0);
                            if n >= end + 4 + len || k == 0 {
                                break;
                            }
                        }
                    }
                    let text = String::from_utf8_lossy(&buf[..n]).to_string();
                    let line = text.lines().next().unwrap().to_owned();
                    seen.lock().unwrap().push(text.clone());
                    let body = if line.contains("/token") {
                        assert!(text.contains("assertion=ey"));
                        json!({"access_token": "tok-1", "expires_in": 3600})
                    } else {
                        assert!(text.to_lowercase().contains("authorization: bearer tok-1"));
                        if line.starts_with("GET") && line.contains("1%3A1") {
                            json!({"values": [["login", "pass"]]})
                        } else if line.starts_with("GET") {
                            json!({"values": [["login", "pass"], ["anna", "p1"], ["bob"]]})
                        } else {
                            json!({"updates": {"updatedRange": "A!A2:B2", "updatedRows": 1}})
                        }
                    };
                    let body = body.to_string();
                    let resp = format!(
                        "HTTP/1.1 200 OK\r\ncontent-type: application/json\r\ncontent-length: {}\r\nconnection: close\r\n\r\n{body}",
                        body.len()
                    );
                    sock.write_all(resp.as_bytes()).await.unwrap();
                });
            }
        });
        format!("http://{addr}")
    }

    #[tokio::test]
    async fn reads_and_appends_through_the_api() {
        let seen = Arc::new(Mutex::new(Vec::new()));
        let base = fake_google(seen.clone()).await;
        let creds = json!({
            "client_email": "bot@test.iam.gserviceaccount.com",
            "private_key": TEST_KEY,
            "token_uri": format!("{base}/token"),
        })
        .to_string();
        let req = |op: &str, values: Vec<Value>, header: bool| Request {
            op: op.into(),
            spreadsheet: "sheet1".into(),
            range: "A!A:B".into(),
            values,
            api_base: Some(base.clone()),
            token_url: None,
            header,
        };
        let rows = call(&creds, req("read", vec![], true)).await.unwrap();
        assert_eq!(
            rows,
            json!([{"login": "anna", "pass": "p1"}, {"login": "bob", "pass": ""}])
        );
        let out = call(
            &creds,
            req(
                "append",
                vec![json!({"pass": "p2", "login": "carl"})],
                false,
            ),
        )
        .await
        .unwrap();
        assert_eq!(out["updatedRows"], 1);
        let all = seen.lock().unwrap().join("\n---\n");
        assert!(all.contains(r#"{"values":[["carl","p2"]]}"#), "{all}");
        // One sign-in, then the cached token.
        assert_eq!(all.matches("POST /token").count(), 1);
    }

    /// Throwaway 2048-bit RSA key made for this test only.
    const TEST_KEY: &str = include_str!("../tests/data/test-service-account.pem");
}
