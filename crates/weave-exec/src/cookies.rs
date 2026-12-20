//! Cookie files for `browser.importCookies` / `exportCookies`.
//!
//! Reads JSON from DevTools, Playwright (`storageState`), Cookie-Editor and
//! EditThisCookie, and Netscape `cookies.txt` (curl, wget, yt-dlp, most
//! anti-detect browsers). Writes JSON or Netscape.

use serde_json::{Map, Value, json};

use crate::StepError;

#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Format {
    Json,
    Netscape,
}

impl Format {
    pub fn parse(s: Option<&str>, path: Option<&std::path::Path>) -> Result<Self, StepError> {
        match s {
            Some("json") => Ok(Self::Json),
            Some("netscape") | Some("txt") => Ok(Self::Netscape),
            Some(other) => Err(StepError::Params(format!(
                "format must be json or netscape, not '{other}'"
            ))),
            None => Ok(
                match path.and_then(|p| p.extension()).and_then(|e| e.to_str()) {
                    Some("txt") => Self::Netscape,
                    _ => Self::Json,
                },
            ),
        }
    }
}

/// Does a cookie domain belong to `filter` (the site itself or a subdomain)?
pub fn domain_matches(cookie_domain: &str, filter: &str) -> bool {
    let d = cookie_domain.trim_start_matches('.').to_ascii_lowercase();
    let f = filter.trim_start_matches('.').to_ascii_lowercase();
    d == f || d.ends_with(&format!(".{f}"))
}

/// Parse a cookie file of any supported kind into DevTools `CookieParam`s.
pub fn parse(text: &str) -> Result<Vec<Value>, StepError> {
    let t = text.trim_start_matches('\u{feff}').trim();
    if t.starts_with('[') || t.starts_with('{') {
        let v: Value =
            serde_json::from_str(t).map_err(|e| StepError::Params(format!("cookie JSON: {e}")))?;
        from_json(&v)
    } else {
        Ok(from_netscape(t))
    }
}

/// From a JSON value: an array of cookies, or an object with `cookies`.
pub fn from_json(v: &Value) -> Result<Vec<Value>, StepError> {
    let list = match v {
        Value::Array(a) => a,
        Value::Object(o) => o.get("cookies").and_then(Value::as_array).ok_or_else(|| {
            StepError::Params("cookie JSON must be a list or have a 'cookies' list".into())
        })?,
        _ => return Err(StepError::Params("cookie JSON must be a list".into())),
    };
    list.iter().map(to_param).collect()
}

fn to_param(c: &Value) -> Result<Value, StepError> {
    let s = |k: &str| c.get(k).and_then(Value::as_str);
    let b = |k: &str| c.get(k).and_then(Value::as_bool);
    let name = s("name").ok_or_else(|| StepError::Params(format!("cookie without name: {c}")))?;
    let domain = s("domain").unwrap_or_default();
    let path = s("path").unwrap_or("/");
    let secure = b("secure").unwrap_or(false);
    let mut p = Map::new();
    p.insert("name".into(), json!(name));
    p.insert("value".into(), json!(s("value").unwrap_or_default()));
    p.insert("path".into(), json!(path));
    p.insert("secure".into(), json!(secure));
    p.insert("httpOnly".into(), json!(b("httpOnly").unwrap_or(false)));
    let host_only = b("hostOnly").unwrap_or(!domain.starts_with('.'));
    if domain.is_empty() {
        if let Some(url) = s("url") {
            p.insert("url".into(), json!(url));
        } else {
            return Err(StepError::Params(format!("cookie '{name}' has no domain")));
        }
    } else if host_only {
        // A domain without a dot in front means "this host only"; DevTools
        // would widen it to subdomains, so set it through a URL instead.
        let scheme = if secure { "https" } else { "http" };
        p.insert(
            "url".into(),
            json!(format!(
                "{scheme}://{}{path}",
                domain.trim_start_matches('.')
            )),
        );
    } else {
        p.insert("domain".into(), json!(domain));
    }
    let same_site = match s("sameSite").map(str::to_ascii_lowercase).as_deref() {
        Some("lax") => Some("Lax"),
        Some("strict") => Some("Strict"),
        Some("none") | Some("no_restriction") => Some("None"),
        _ => None,
    };
    if let Some(ss) = same_site {
        p.insert("sameSite".into(), json!(ss));
    }
    let session = b("session").unwrap_or(false);
    let expires = c
        .get("expires")
        .or_else(|| c.get("expirationDate"))
        .and_then(Value::as_f64)
        .filter(|e| *e > 0.0);
    if let (false, Some(e)) = (session, expires) {
        // Some exporters write milliseconds.
        let secs = if e > 1e11 { e / 1000.0 } else { e };
        p.insert("expires".into(), json!(secs));
    }
    Ok(Value::Object(p))
}

fn from_netscape(text: &str) -> Vec<Value> {
    let mut out = Vec::new();
    for line in text.lines() {
        let (line, http_only) = match line.strip_prefix("#HttpOnly_") {
            Some(rest) => (rest, true),
            None => (line, false),
        };
        if line.trim().is_empty() || line.starts_with('#') {
            continue;
        }
        let f: Vec<&str> = line.split('\t').collect();
        if f.len() < 7 {
            continue;
        }
        let sub = f[1].eq_ignore_ascii_case("TRUE");
        let domain = if sub && !f[0].starts_with('.') {
            format!(".{}", f[0])
        } else {
            f[0].to_owned()
        };
        let expires: f64 = f[4].parse().unwrap_or(0.0);
        let c = json!({
            "name": f[5], "value": f[6..].join("\t"), "domain": domain, "path": f[2],
            "secure": f[3].eq_ignore_ascii_case("TRUE"), "httpOnly": http_only,
            "hostOnly": !domain.starts_with('.'), "expires": expires,
        });
        if let Ok(p) = to_param(&c) {
            out.push(p);
        }
    }
    out
}

/// Turn DevTools cookies into a tidy list for files and variables.
pub fn export_list(cookies: &[Value]) -> Vec<Value> {
    cookies
        .iter()
        .map(|c| {
            let session = c["session"].as_bool().unwrap_or(false);
            let mut o = json!({
                "name": c["name"], "value": c["value"], "domain": c["domain"],
                "path": c["path"], "secure": c["secure"], "httpOnly": c["httpOnly"],
                "session": session,
                "expires": if session { json!(-1) } else { c["expires"].clone() },
            });
            if let Some(ss) = c["sameSite"].as_str() {
                o["sameSite"] = json!(ss);
            }
            o
        })
        .collect()
}

pub fn to_netscape(cookies: &[Value]) -> String {
    let mut out = String::from("# Netscape HTTP Cookie File\n# Exported by Weave\n\n");
    for c in cookies {
        let domain = c["domain"].as_str().unwrap_or_default();
        let flag = |b: bool| if b { "TRUE" } else { "FALSE" };
        let expires = c["expires"].as_f64().filter(|e| *e > 0.0).unwrap_or(0.0) as i64;
        if c["httpOnly"].as_bool().unwrap_or(false) {
            out.push_str("#HttpOnly_");
        }
        out.push_str(&format!(
            "{domain}\t{}\t{}\t{}\t{expires}\t{}\t{}\n",
            flag(domain.starts_with('.')),
            c["path"].as_str().unwrap_or("/"),
            flag(c["secure"].as_bool().unwrap_or(false)),
            c["name"].as_str().unwrap_or_default(),
            c["value"].as_str().unwrap_or_default(),
        ));
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_cookie_editor_json() {
        let j = r#"[{"domain":".shop.test","expirationDate":1893456000,"hostOnly":false,"httpOnly":true,
            "name":"sid","path":"/","sameSite":"no_restriction","secure":true,"session":false,"value":"abc"},
            {"domain":"www.shop.test","hostOnly":true,"name":"pref","path":"/","session":true,"value":"1"}]"#;
        let c = parse(j).unwrap();
        assert_eq!(c[0]["domain"], ".shop.test");
        assert_eq!(c[0]["sameSite"], "None");
        assert_eq!(c[0]["expires"], 1893456000.0);
        assert_eq!(c[1]["url"], "http://www.shop.test/");
        assert!(c[1].get("expires").is_none());
    }

    #[test]
    fn reads_playwright_state_and_netscape() {
        let c = parse(r#"{"cookies":[{"name":"a","value":"1","domain":".x.test","path":"/","expires":-1,"httpOnly":false,"secure":false,"sameSite":"Lax"}],"origins":[]}"#).unwrap();
        assert_eq!(c.len(), 1);
        assert!(c[0].get("expires").is_none());
        let n = "# Netscape HTTP Cookie File\n.x.test\tTRUE\t/\tFALSE\t1893456000\tsid\tv1\n#HttpOnly_x.test\tFALSE\t/a\tTRUE\t0\th\tv2\n";
        let c = parse(n).unwrap();
        assert_eq!(c[0]["domain"], ".x.test");
        assert_eq!(c[1]["url"], "https://x.test/a");
        assert_eq!(c[1]["httpOnly"], true);
    }

    #[test]
    fn netscape_round_trip() {
        let list = vec![
            json!({"name":"sid","value":"v","domain":".x.test","path":"/","secure":true,
            "httpOnly":true,"expires":1893456000.0,"session":false}),
        ];
        let text = to_netscape(&list);
        assert!(text.contains("#HttpOnly_.x.test\tTRUE\t/\tTRUE\t1893456000\tsid\tv"));
        assert_eq!(parse(&text).unwrap()[0]["domain"], ".x.test");
        assert!(domain_matches(".x.test", "x.test"));
        assert!(domain_matches("www.x.test", "x.test"));
        assert!(!domain_matches("notx.test", "x.test"));
    }
}
