//! Offline, metadata-only inspection of the Chromium Default profile.
pub(crate) mod files;
mod sqlite;

use std::collections::BTreeMap;

use chrono::{DateTime, Utc};
use serde::Serialize;
use url::{Host, Url};

use super::{CheckResult, Holder, LockContext, ProfileStore, Result};

#[derive(Default, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ProfileReport {
    pub id: String,
    pub category_bytes: BTreeMap<&'static str, u64>,
    pub total_bytes: u64,
    pub cookie_count: u64,
    pub visits: u64,
    pub saved_logins: Option<i64>,
    pub autofill: Option<i64>,
    pub sites: BTreeMap<String, Site>,
    pub warnings: Vec<String>,
}

#[derive(Default, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Site {
    pub cookie_count: usize,
    pub cookies: Vec<Cookie>,
    pub earliest_expiry: Option<DateTime<Utc>>,
    pub latest_expiry: Option<DateTime<Utc>>,
    pub storage_bytes: u64,
    pub visits: u64,
    pub last_visit: Option<DateTime<Utc>>,
    pub checks: BTreeMap<String, Option<CheckResult>>,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Cookie {
    pub name: String,
    pub secure: bool,
    pub http_only: bool,
    pub expires_at: Option<DateTime<Utc>>,
}

fn domain(host: &str) -> Option<String> {
    match Host::parse(host.trim_matches('.')).ok()? {
        Host::Domain(name) => Some(psl::domain_str(&name).unwrap_or(&name).to_owned()),
        ip => Some(ip.to_string()),
    }
}

fn web_domain(address: &str) -> Option<String> {
    let url = Url::parse(address).ok()?;
    match url.scheme() {
        "http" | "https" => domain(url.host_str()?),
        _ => None,
    }
}

impl ProfileStore {
    pub async fn inspect(&self, id: &str, context: LockContext) -> Result<ProfileReport> {
        let store = self.clone();
        let id = id.to_owned();
        // Disk walks and database copies can be large. Keep the lock with the
        // worker while it runs, even if the requesting client disconnects.
        let (_lock, mut report, snapshot) = tokio::task::spawn_blocking(move || {
            let lock = store.lock_for(&id, context, Holder::Inspect, &id, None)?;
            let profile = store.load(&id)?;
            let mut report = ProfileReport {
                id: id.clone(),
                saved_logins: Some(0),
                autofill: Some(0),
                ..Default::default()
            };
            let mut results = store.sign_in_results(&id).unwrap_or_else(|_| {
                report
                    .warnings
                    .push("Could not read saved sign-in results.".into());
                Default::default()
            });
            for (name, check) in profile.sign_in_checks {
                if let Some(key) = web_domain(&check.url) {
                    let status = results.remove(&name);
                    report
                        .sites
                        .entry(key)
                        .or_default()
                        .checks
                        .insert(name, status);
                }
            }
            let snapshot = files::snapshot(&store.dir(&id)?, &mut report)?;
            Ok::<_, super::ProfileError>((lock, report, snapshot))
        })
        .await
        .map_err(std::io::Error::other)??;
        sqlite::read(&snapshot, &mut report).await;
        Ok(report)
    }
}

#[cfg(test)]
mod tests;
