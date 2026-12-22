//! Saved preferences only. Nothing in this module touches browser files.
use serde_json::{Value, json};
use url::Host;
use weave_schema::profile::{AfterRun, ProfileData};

use super::{ProfileError, Result};

pub(super) fn protected_changed(old: &ProfileData, next: &ProfileData) -> bool {
    old.keep_sites != next.keep_sites
        || old.after_run.cookies != next.after_run.cookies
        || old.after_run.storage != next.after_run.storage
}

// Merge the two levels independently. A cache-only patch must preserve other
// rules, including fields the calling key is not allowed to change.
pub(super) fn merge(old: &ProfileData, patch: Value) -> Result<Value> {
    if patch.is_null() {
        return Ok(json!(ProfileData::default()));
    }
    let Value::Object(fields) = patch else {
        return Err(ProfileError::Edit("data must be an object".into()));
    };
    let mut next = json!(old);
    for (key, value) in fields {
        match (key.as_str(), value) {
            ("afterRun", Value::Object(rules)) => {
                for (category, rule) in rules {
                    next["afterRun"][category] = rule;
                }
            }
            ("afterRun", Value::Null) => next["afterRun"] = json!(AfterRun::default()),
            ("keepSites", Value::Null) => next["keepSites"] = json!([]),
            (_, v) => next[key] = v,
        }
    }
    Ok(next)
}

pub(super) fn normalize(data: &mut ProfileData) -> Result<()> {
    normalize_hosts(&mut data.keep_sites)
}

pub(super) fn normalize_hosts(sites: &mut Vec<String>) -> Result<()> {
    for entry in sites.iter_mut() {
        let host = entry.trim();
        let host = host.strip_suffix('.').unwrap_or(host);
        let invalid = || {
            ProfileError::Edit(
                "keepSites expects hostnames without schemes, ports, paths or wildcards".into(),
            )
        };
        if host.contains(['%', '*']) || host.chars().any(char::is_whitespace) {
            return Err(invalid());
        }
        let parsed = Host::parse(host).map_err(|_| invalid())?;
        if let Host::Domain(name) = &parsed
            && (name.len() > 253
                || name.split('.').any(|label| {
                    label.is_empty()
                        || label.len() > 63
                        || label.starts_with('-')
                        || label.ends_with('-')
                        || !label
                            .bytes()
                            .all(|c| c.is_ascii_alphanumeric() || c == b'-')
                }))
        {
            return Err(invalid());
        }
        *entry = parsed.to_string();
    }
    sites.sort();
    sites.dedup();
    Ok(())
}
