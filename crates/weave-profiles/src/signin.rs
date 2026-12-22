//! Headless sign-in probes. Never persist page contents, URLs or driver errors.
use std::collections::BTreeMap;
use std::time::Duration;

use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use weave_browser::{BrowserDriver, ChromeDriver, DriverError, Target};
use weave_schema::{Profile, Secrets, profile::SignInCheck};

use super::{ProfileError, ProfileLock, ProfileStore, Result, apply_secrets};

const FILE: &str = "sign-in-results.json";

#[derive(Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CheckResult {
    /// None on navigation, driver or selector failure.
    pub signed_in: Option<bool>,
    pub checked_at: DateTime<Utc>,
}

pub type CheckResults = BTreeMap<String, CheckResult>;
type Stored = BTreeMap<String, (String, CheckResult)>;

fn digest(check: &SignInCheck) -> String {
    format!("{:x}", Sha256::digest(serde_json::to_vec(check).unwrap()))
}

pub(super) fn validate(profile: &Profile) -> Result<()> {
    for (name, check) in &profile.sign_in_checks {
        if name.trim().is_empty()
            || !url::Url::parse(&check.url).is_ok_and(|url| {
                matches!(url.scheme(), "http" | "https")
                    && url.has_host()
                    && url.username().is_empty()
                    && url.password().is_none()
            })
        {
            return Err(ProfileError::Edit(
                "Use a nonempty check name and an HTTP(S) URL without embedded credentials".into(),
            ));
        }
        Target::from_json(&check.target).map_err(|_| {
            ProfileError::Edit(format!("Invalid target for sign-in check '{name}'"))
        })?;
    }
    Ok(())
}

impl ProfileStore {
    fn stored_checks(&self, profile: &Profile) -> Result<Stored> {
        let path = self.dir(&profile.id)?.join(FILE);
        let mut stored: Stored = match std::fs::read(path) {
            Ok(bytes) => serde_json::from_slice(&bytes).map_err(std::io::Error::other)?,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(Stored::new()),
            Err(e) => return Err(e.into()),
        };
        stored.retain(|name, (hash, _)| {
            profile
                .sign_in_checks
                .get(name)
                .is_some_and(|c| digest(c) == *hash)
        });
        Ok(stored)
    }

    fn save_checks(&self, id: &str, stored: &Stored) -> Result<()> {
        let dir = self.dir(id)?;
        let path = dir.join(FILE);
        let mut tmp = tempfile::NamedTempFile::new_in(dir)?;
        serde_json::to_writer_pretty(&mut tmp, stored).map_err(std::io::Error::other)?;
        #[cfg(unix)]
        tmp.as_file()
            .set_permissions(weave_schema::private_fs::replacement_permissions(&path)?)?;
        tmp.persist(path).map_err(|e| e.error)?;
        Ok(())
    }

    pub(super) fn invalidate_sign_in_results(
        &self,
        profile: &Profile,
        affected: impl Fn(&str) -> bool,
    ) -> Result<()> {
        let mut stored = self.stored_checks(profile)?;
        let old_len = stored.len();
        stored.retain(|key, _| {
            !url::Url::parse(&profile.sign_in_checks[key].url)
                .ok()
                .is_some_and(|url| url.host_str().is_some_and(&affected))
        });
        if stored.len() != old_len {
            self.save_checks(&profile.id, &stored)?;
        }
        Ok(())
    }

    pub(super) fn retain_sign_in_results(&self, profile: &Profile) -> Result<()> {
        if self.dir(&profile.id)?.join(FILE).exists() {
            self.save_checks(&profile.id, &self.stored_checks(profile)?)?;
        }
        Ok(())
    }

    pub fn sign_in_results(&self, id: &str) -> Result<CheckResults> {
        let profile = self.load(id)?;
        Ok(self
            .stored_checks(&profile)?
            .into_iter()
            .map(|(k, (_, v))| (k, v))
            .collect())
    }

    /// Keep the same exclusive lock across manual sign-in and the headless relaunch.
    pub async fn check_sign_in(
        &self,
        id: &str,
        name: Option<&str>,
        secrets: &Secrets,
        lock: &ProfileLock,
    ) -> Result<CheckResults> {
        if !lock.owns(&self.dir(id)?) {
            return Err(ProfileError::Edit(
                "Sign-in check requires the profile lock".into(),
            ));
        }
        let profile = self.load(id)?;
        validate(&profile)?;
        if name.is_some_and(|n| !profile.sign_in_checks.contains_key(n)) {
            return Err(ProfileError::Edit("Unknown sign-in check".into()));
        }
        let mut results = CheckResults::new();
        if profile.sign_in_checks.is_empty() {
            return Ok(results);
        }
        let mut stored = self.stored_checks(&profile)?;
        let mut launch = self.launch_options(&profile)?;
        launch.headless = true;
        apply_secrets(&mut launch, secrets)?;
        let mut driver = ChromeDriver::launch(launch).await.map_err(|_| {
            ProfileError::Browser(id.into(), "Could not start headless sign-in checks".into())
        })?;
        for (key, check) in &profile.sign_in_checks {
            if name.is_some_and(|n| n != key) {
                continue;
            }
            let signed_in =
                tokio::time::timeout(Duration::from_secs(35), probe(&mut driver, check))
                    .await
                    .unwrap_or(None);
            let result = CheckResult {
                signed_in,
                checked_at: Utc::now(),
            };
            stored.insert(key.clone(), (digest(check), result.clone()));
            results.insert(key.clone(), result);
        }
        let _ = driver.close().await;
        self.save_checks(id, &stored)?;
        Ok(results)
    }
}

async fn probe(driver: &mut ChromeDriver, check: &SignInCheck) -> Option<bool> {
    let target = Target::from_json(&check.target).ok()?;
    driver.navigate(&check.url).await.ok()?;
    match driver.wait_for(&target, 5000).await {
        Ok(()) => Some(true),
        Err(DriverError::NotFound(_)) => Some(false),
        Err(_) => None,
    }
}
