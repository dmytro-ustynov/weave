//! Who may call the API: one full-access token (`--token`) and API keys
//! with scopes, for REST and MCP alike.
//!
//! Keys look like `wv_<id>_<secret>`. Only a SHA-256 of each key is stored,
//! in `api-keys.json`, so the file can't be used to call the API.

use std::collections::BTreeSet;
use std::path::{Path, PathBuf};
use std::sync::Mutex;

use axum::Json;
use axum::extract::{Request, State};
use axum::http::{Method, StatusCode, header};
use axum::middleware::Next;
use axum::response::{IntoResponse, Response};
use serde::{Deserialize, Serialize};
use serde_json::json;
use sha2::{Digest, Sha256};

/// What a key may do. `admin` includes the others.
#[derive(
    Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize, schemars::JsonSchema,
)]
#[serde(rename_all = "lowercase")]
pub enum Scope {
    /// Read scenarios, runs, profiles, schedules, files and the system state.
    Read,
    /// Start and steer runs, live sessions and the debugger; run schedules.
    Run,
    /// Save and delete scenarios, files, schedules and profiles; install browsers.
    Write,
    /// Manage protected sites, cookies and site storage retention.
    #[serde(rename = "profileAdmin")]
    ProfileAdmin,
    /// Secrets, API keys and machine settings.
    Admin,
}

impl Scope {
    pub const ALL: [Scope; 5] = [
        Scope::Read,
        Scope::Run,
        Scope::Write,
        Scope::ProfileAdmin,
        Scope::Admin,
    ];

    pub fn as_str(self) -> &'static str {
        match self {
            Scope::Read => "read",
            Scope::Run => "run",
            Scope::Write => "write",
            Scope::ProfileAdmin => "profileAdmin",
            Scope::Admin => "admin",
        }
    }

    pub fn parse(s: &str) -> Option<Scope> {
        Scope::ALL.into_iter().find(|x| x.as_str() == s.trim())
    }
}

/// What the caller of one request may do; put into request extensions.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Grant {
    pub scopes: BTreeSet<Scope>,
    /// The key's id, or `None` for the token or an open server.
    pub key: Option<String>,
}

impl Grant {
    pub fn full() -> Self {
        Grant {
            scopes: Scope::ALL.into_iter().collect(),
            key: None,
        }
    }

    pub fn allows(&self, s: Scope) -> bool {
        self.scopes.contains(&Scope::Admin) || self.scopes.contains(&s)
    }
}

/// One stored key, without its secret.
#[derive(Debug, Clone, Serialize, Deserialize, schemars::JsonSchema)]
#[serde(rename_all = "camelCase")]
pub struct KeyInfo {
    pub id: String,
    pub name: String,
    pub scopes: Vec<Scope>,
    /// Unix seconds.
    pub created: u64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub last_used: Option<u64>,
    /// SHA-256 of the whole key, hex.
    #[serde(default, skip_serializing)]
    pub hash: String,
}

#[derive(Default, Serialize, Deserialize)]
struct KeyFile {
    keys: Vec<StoredKey>,
}

#[derive(Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
struct StoredKey {
    id: String,
    name: String,
    scopes: Vec<Scope>,
    created: u64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    last_used: Option<u64>,
    hash: String,
}

impl From<&StoredKey> for KeyInfo {
    fn from(k: &StoredKey) -> Self {
        KeyInfo {
            id: k.id.clone(),
            name: k.name.clone(),
            scopes: k.scopes.clone(),
            created: k.created,
            last_used: k.last_used,
            hash: String::new(),
        }
    }
}

/// API keys kept in a JSON file. Reads the file on every check, so keys made
/// with the CLI work in a running server at once.
pub struct KeyStore {
    path: Option<PathBuf>,
    lock: Mutex<()>,
}

fn now() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0)
}

fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|b| format!("{b:02x}")).collect()
}

fn random_hex(n: usize) -> Result<String, String> {
    let mut buf = vec![0u8; n];
    getrandom::fill(&mut buf).map_err(|e| format!("no random numbers: {e}"))?;
    Ok(hex(&buf))
}

fn hash(key: &str) -> String {
    hex(&Sha256::digest(key.as_bytes()))
}

/// Compare without leaking how many leading characters match.
fn same(a: &str, b: &str) -> bool {
    a.len() == b.len()
        && a.bytes()
            .zip(b.bytes())
            .fold(0u8, |acc, (x, y)| acc | (x ^ y))
            == 0
}

impl KeyStore {
    /// Keys in `path`; `None` keeps no keys (every key is refused).
    pub fn new(path: Option<PathBuf>) -> Self {
        KeyStore {
            path,
            lock: Mutex::new(()),
        }
    }

    pub fn path(&self) -> Option<&Path> {
        self.path.as_deref()
    }

    fn load(&self) -> KeyFile {
        let Some(p) = &self.path else {
            return KeyFile::default();
        };
        match std::fs::read(p) {
            Ok(b) => serde_json::from_slice(&b).unwrap_or_else(|e| {
                tracing::error!("{}: {e}; no API key will work", p.display());
                KeyFile::default()
            }),
            Err(_) => KeyFile::default(),
        }
    }

    fn save(&self, f: &KeyFile) -> Result<(), String> {
        let p = self.path.as_ref().ok_or("no API key file configured")?;
        if let Some(dir) = p.parent() {
            weave_schema::private_fs::create_dir_all(dir).map_err(|e| e.to_string())?;
        }
        let tmp = p.with_extension("json.tmp");
        let text = serde_json::to_vec_pretty(f).map_err(|e| e.to_string())?;
        weave_schema::private_fs::write(&tmp, text).map_err(|e| e.to_string())?;
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let _ = std::fs::set_permissions(&tmp, std::fs::Permissions::from_mode(0o600));
        }
        std::fs::rename(&tmp, p).map_err(|e| e.to_string())
    }

    /// True when at least one key exists.
    pub fn any(&self) -> bool {
        !self.load().keys.is_empty()
    }

    pub fn list(&self) -> Vec<KeyInfo> {
        self.load().keys.iter().map(KeyInfo::from).collect()
    }

    /// Make a key; the returned string is the only time its secret is shown.
    pub fn create(&self, name: &str, scopes: &[Scope]) -> Result<(KeyInfo, String), String> {
        if scopes.is_empty() {
            return Err("give at least one scope: read, run, write, profileAdmin or admin".into());
        }
        let _g = self.lock.lock().unwrap();
        let mut f = self.load();
        let id = random_hex(4)?;
        let key = format!("wv_{id}_{}", random_hex(24)?);
        let mut scopes = scopes.to_vec();
        scopes.sort();
        scopes.dedup();
        let stored = StoredKey {
            id,
            name: name.trim().to_owned(),
            scopes,
            created: now(),
            last_used: None,
            hash: hash(&key),
        };
        let info = KeyInfo::from(&stored);
        f.keys.push(stored);
        self.save(&f)?;
        Ok((info, key))
    }

    /// Remove a key by id; false if there was none.
    pub fn revoke(&self, id: &str) -> Result<bool, String> {
        let _g = self.lock.lock().unwrap();
        let mut f = self.load();
        let before = f.keys.len();
        f.keys.retain(|k| k.id != id);
        if f.keys.len() == before {
            return Ok(false);
        }
        self.save(&f)?;
        Ok(true)
    }

    /// The key's grant, if `key` is a valid key. Notes when it was last used
    /// (at most once a minute, to spare the disk).
    pub fn check(&self, key: &str) -> Option<Grant> {
        let id = key.strip_prefix("wv_")?.split('_').next()?;
        let h = hash(key);
        let _g = self.lock.lock().unwrap();
        let mut f = self.load();
        let k = f
            .keys
            .iter_mut()
            .find(|k| k.id == id && same(&k.hash, &h))?;
        let grant = Grant {
            scopes: k.scopes.iter().copied().collect(),
            key: Some(k.id.clone()),
        };
        let t = now();
        if k.last_used.is_none_or(|u| t >= u + 60) {
            k.last_used = Some(t);
            let _ = self.save(&f);
        }
        Some(grant)
    }
}

/// The token and keys a server accepts.
#[derive(Clone)]
pub struct Auth {
    pub token: Option<String>,
    pub keys: std::sync::Arc<KeyStore>,
}

impl Auth {
    /// Auth is needed once a token is set or any key exists.
    pub fn required(&self) -> bool {
        self.token.is_some() || self.keys.any()
    }

    /// Who is calling, from `Authorization: Bearer ...` or `?key=...` (for
    /// MCP clients that only take a URL, and for the UI's live events and
    /// pictures, which can't send headers).
    pub fn grant_for(&self, req: &Request) -> Result<Grant, &'static str> {
        if !self.required() {
            return Ok(Grant::full());
        }
        let bearer = req
            .headers()
            .get(header::AUTHORIZATION)
            .and_then(|v| v.to_str().ok())
            .and_then(|v| v.strip_prefix("Bearer "))
            .map(str::trim);
        let from_query = || {
            req.uri()
                .query()?
                .split('&')
                .find_map(|kv| kv.strip_prefix("key="))
        };
        let Some(given) = bearer.or_else(from_query) else {
            return Err("missing bearer token or API key");
        };
        if let Some(t) = &self.token
            && same(t, given)
        {
            return Ok(Grant::full());
        }
        self.keys.check(given).ok_or("wrong token or API key")
    }
}

/// Scope a REST call needs, by method and path (under `/api/v1`).
pub fn rest_scope(method: &Method, path: &str) -> Scope {
    let p = path.strip_prefix("/api/v1").unwrap_or(path);
    let first = p.trim_start_matches('/').split('/').next().unwrap_or("");
    let read = method == Method::GET || method == Method::HEAD;
    match first {
        "keys" | "secrets" if !read || first == "keys" => Scope::Admin,
        "app" if p == "/app/settings" => Scope::Admin,
        "app" => {
            if read {
                Scope::Read
            } else {
                Scope::Admin
            }
        }
        "profiles"
            if method == Method::POST
                && (p.ends_with("/signin") || p.ends_with("/check-signin")) =>
        {
            Scope::Run
        }
        "profiles" if method == Method::PUT => Scope::Admin,
        "system" if !read => Scope::Admin,
        "validate" => Scope::Read,
        "runs" | "sessions" | "debug" if !read => Scope::Run,
        "schedules" if !read && p.ends_with("/run") => Scope::Run,
        _ if read => Scope::Read,
        _ => Scope::Write,
    }
}

/// Middleware: work out the caller's grant, refuse REST calls outside it,
/// and leave the grant in the request for MCP to check per tool.
/// True when the request's `Host` names this computer (or is missing).
fn loopback_host(req: &Request) -> bool {
    let Some(host) = req
        .headers()
        .get(header::HOST)
        .and_then(|v| v.to_str().ok())
        .or_else(|| req.uri().host())
    else {
        return true;
    };
    let name = if let Some(rest) = host.strip_prefix('[') {
        rest.split(']').next().unwrap_or("")
    } else {
        host.rsplit_once(':').map_or(host, |(h, _)| h)
    };
    matches!(name, "localhost" | "127.0.0.1" | "::1") || name.ends_with(".localhost")
}

pub async fn layer(State(auth): State<Auth>, mut req: Request, next: Next) -> Response {
    let path = req.uri().path().to_owned();
    let api = path.starts_with("/api/") || path.starts_with("/mcp");
    if !api {
        // The web UI's files; the UI itself calls the API.
        return next.run(req).await;
    }
    if !auth.required() && !loopback_host(&req) {
        // Open access is for this computer only: a web page that rebinds
        // its own host name to 127.0.0.1 must not reach the API.
        return (
            StatusCode::FORBIDDEN,
            Json(json!({ "error": "set a token or an API key to reach Weave from other hosts" })),
        )
            .into_response();
    }
    let grant = match auth.grant_for(&req) {
        Ok(g) => g,
        Err(msg) => {
            return (StatusCode::UNAUTHORIZED, Json(json!({ "error": msg }))).into_response();
        }
    };
    if path.starts_with("/api/") && path != "/api/v1/health" {
        let need = rest_scope(req.method(), &path);
        let retention_edit = req.method() == Method::PATCH
            && path
                .strip_prefix("/api/v1/profiles/")
                .is_some_and(|id| !id.is_empty() && !id.contains('/'))
            && grant.allows(Scope::ProfileAdmin);
        let profile_clean = req.method() == Method::POST
            && path
                .strip_prefix("/api/v1/profiles/")
                .and_then(|p| p.strip_suffix("/clean"))
                .is_some_and(|id| !id.is_empty() && !id.contains('/'))
            && grant.allows(Scope::ProfileAdmin);
        if !grant.allows(need) && !retention_edit && !profile_clean {
            return (
                StatusCode::FORBIDDEN,
                Json(json!({ "error": format!("this key lacks the '{}' scope", need.as_str()) })),
            )
                .into_response();
        }
    }
    req.extensions_mut().insert(grant);
    next.run(req).await
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn keys_are_checked_by_hash_and_scopes() {
        let tmp = tempfile::tempdir().unwrap();
        let store = KeyStore::new(Some(tmp.path().join("keys.json")));
        assert!(!store.any());
        let (info, key) = store.create("agent", &[Scope::Read, Scope::Run]).unwrap();
        assert!(key.starts_with(&format!("wv_{}_", info.id)));
        let text = std::fs::read_to_string(tmp.path().join("keys.json")).unwrap();
        assert!(!text.contains(&key), "the key itself must not be stored");
        let g = store.check(&key).unwrap();
        assert!(g.allows(Scope::Run) && !g.allows(Scope::Write));
        assert!(store.check(&format!("{key}x")).is_none());
        assert!(store.check("wv_nope_123").is_none());
        assert!(store.list()[0].last_used.is_some());
        assert!(store.revoke(&info.id).unwrap());
        assert!(store.check(&key).is_none());
    }

    #[test]
    fn rest_calls_map_to_scopes() {
        let s = |m: Method, p: &str| rest_scope(&m, p);
        assert_eq!(s(Method::GET, "/api/v1/runs"), Scope::Read);
        assert_eq!(s(Method::POST, "/api/v1/runs"), Scope::Run);
        assert_eq!(s(Method::PATCH, "/api/v1/runs/r1"), Scope::Run);
        assert_eq!(
            s(Method::PUT, "/api/v1/profiles/a/site-isolation"),
            Scope::Admin
        );
        assert_eq!(s(Method::POST, "/api/v1/profiles"), Scope::Write);
        assert_eq!(s(Method::PUT, "/api/v1/scenarios/a"), Scope::Write);
        assert_eq!(s(Method::POST, "/api/v1/schedules/a/run"), Scope::Run);
        assert_eq!(s(Method::PUT, "/api/v1/schedules/a"), Scope::Write);
        assert_eq!(s(Method::GET, "/api/v1/secrets"), Scope::Read);
        assert_eq!(s(Method::PUT, "/api/v1/secrets/x"), Scope::Admin);
        assert_eq!(s(Method::GET, "/api/v1/keys"), Scope::Admin);
        assert_eq!(s(Method::GET, "/api/v1/app/settings"), Scope::Admin);
        assert_eq!(s(Method::PUT, "/api/v1/app/settings"), Scope::Admin);
        assert_eq!(s(Method::PUT, "/api/v1/system"), Scope::Admin);
        assert_eq!(s(Method::POST, "/api/v1/validate"), Scope::Read);
        assert_eq!(s(Method::POST, "/api/v1/sessions"), Scope::Run);
    }
}
