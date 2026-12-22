//! Explicit, manual cleanup only. No scenario or automatic run hooks.
mod disk;
mod selective;
#[cfg(test)]
mod tests;

use Category::*;
use serde::Serialize;
use sha2::{Digest, Sha256};
use std::collections::BTreeSet;
use std::sync::Arc;
use weave_schema::{
    Secrets,
    profile::{CleanCategory as Category, CleanSpec},
};

use super::{Holder, LockContext, ProfileError, ProfileStore, Result, retention::normalize_hosts};

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct CleanReport {
    pub id: String,
    pub preview: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub preview_token: Option<String>,
    pub sites: Vec<String>,
    pub protected_sites: Vec<String>,
    pub override_keep_sites: bool,
    pub categories: BTreeSet<Category>,
    pub skipped: BTreeSet<Category>,
    pub applied: BTreeSet<Category>,
    pub warnings: Vec<String>,
}

fn within(host: &str, parent: &str) -> bool {
    host == parent
        || host
            .strip_suffix(parent)
            .is_some_and(|prefix| prefix.ends_with('.'))
}

impl CleanReport {
    fn plan(
        dir: &std::path::Path,
        id: &str,
        mut spec: CleanSpec,
        mut saved: Vec<String>,
    ) -> Result<Self> {
        if spec.categories.is_empty() {
            return Err(ProfileError::Edit(
                "Choose at least one cleanup category".into(),
            ));
        }
        if spec.confirm && spec.override_keep_sites && !spec.confirm_override {
            return Err(ProfileError::Edit(
                "Overriding keepSites also requires confirmOverride".into(),
            ));
        }
        if spec.confirm_override && !spec.override_keep_sites {
            return Err(ProfileError::Edit(
                "confirmOverride requires overrideKeepSites".into(),
            ));
        }
        normalize_hosts(&mut spec.sites)?;
        normalize_hosts(&mut spec.except_sites)?;
        normalize_hosts(&mut saved)?;
        // A stateless scope check across CLI processes, not an authorization
        // credential. Include saved protections even when overriding them.
        let scope = serde_json::to_vec(&(
            "cleanup-v1",
            dir.canonicalize()?.as_os_str().as_encoded_bytes(),
            id,
            &spec.categories,
            &spec.sites,
            &spec.except_sites,
            &saved,
            spec.override_keep_sites,
        ))
        .expect("cleanup scope serializes");
        let token = format!("{:x}", Sha256::digest(scope));
        if spec.confirm && spec.preview_token.as_deref() != Some(token.as_str()) {
            return Err(ProfileError::Edit(
                "Missing or stale previewToken. Preview cleanup again and confirm the reviewed scope.".into(),
            ));
        }
        if !spec.override_keep_sites {
            spec.except_sites.extend(saved);
        }
        normalize_hosts(&mut spec.except_sites)?;
        let mut plan = Self {
            id: id.to_owned(),
            preview: !spec.confirm,
            preview_token: (!spec.confirm).then_some(token),
            sites: spec.sites,
            protected_sites: spec.except_sites,
            override_keep_sites: spec.override_keep_sites,
            categories: spec.categories,
            skipped: BTreeSet::new(),
            applied: BTreeSet::new(),
            warnings: Vec::new(),
        };
        if !plan.sites.is_empty() && !plan.sites.iter().any(|host| plan.matches(host)) {
            plan.skipped.append(&mut plan.categories);
            plan.warnings
                .push("Every selected site is protected. Nothing will be cleared.".into());
            return Ok(plan);
        }
        if plan.filtered() {
            for key in [Cache, Logins, Autofill, Permissions] {
                if plan.categories.remove(&key) {
                    plan.skipped.insert(key);
                }
            }
            if !plan.skipped.is_empty() {
                plan.warnings.push("Shared categories were skipped because the request restricts or protects sites.".into());
            }
            if plan.categories.contains(&Storage) {
                plan.warnings.push("Only known HTTP(S) origins can be cleared. Unidentified and partitioned storage may remain.".into());
            }
            if plan.categories.contains(&History) {
                plan.warnings.push("Selective history cleanup removes matching URLs and visits. Shared history caches may retain entries.".into());
            }
        }
        Ok(plan)
    }

    fn filtered(&self) -> bool {
        !self.sites.is_empty() || !self.protected_sites.is_empty()
    }

    fn matches(&self, host: &str) -> bool {
        (self.sites.is_empty() || self.sites.iter().any(|s| within(host, s)))
            && !self.protected_sites.iter().any(|s| within(host, s))
    }

    fn cookie_matches(&self, domain: &str) -> bool {
        let host = domain.trim_start_matches('.');
        self.matches(host)
            && !(domain.starts_with('.') && self.protected_sites.iter().any(|s| within(s, host)))
    }

    fn record(&mut self, category: Category, ok: bool) {
        if ok {
            self.applied.insert(category);
        } else {
            self.skipped.insert(category);
            self.warnings.push(format!(
                "{category:?} cleanup did not complete. Some data may remain."
            ));
        }
    }
}

impl ProfileStore {
    pub async fn clean(
        &self,
        id: &str,
        spec: CleanSpec,
        context: LockContext,
        secrets: Arc<Secrets>,
    ) -> Result<CleanReport> {
        let dir = self.dir(id)?;
        disk::directory(&dir)?;
        let lock = self.lock_for(id, context, Holder::Clean, id, None)?;
        let profile = self.load(id)?;
        if profile.id != id {
            return Err(ProfileError::BadId(profile.id));
        }
        let mut plan = CleanReport::plan(&dir, id, spec, profile.data.keep_sites.clone())?;
        if plan.preview || plan.categories.is_empty() {
            return Ok(plan);
        }
        let root = dir.join(super::USER_DATA).join("Default");
        disk::directory(&dir.join(super::USER_DATA))?;
        disk::directory(&root)?;
        if !root.exists() {
            plan.skipped.append(&mut plan.categories);
            plan.warnings
                .push("This profile has no browser data yet.".into());
            return Ok(plan);
        }
        let store = self.clone();
        // A disconnected HTTP client must not release the lock while a
        // browser or file worker is still modifying the profile.
        tokio::spawn(async move {
            let _lock = lock;
            if plan.filtered() {
                if plan.categories.contains(&Cookies) || plan.categories.contains(&Storage) {
                    selective::browser(&store, &profile, &root, &secrets, &mut plan).await;
                }
                if plan.categories.contains(&History) {
                    let ok = disk::history(&root, &plan).await.is_ok();
                    plan.record(History, ok);
                }
            } else {
                if plan.categories.contains(&Autofill) {
                    let ok = disk::autofill(&root).await.is_ok();
                    plan.record(Autofill, ok);
                }
                plan = tokio::task::spawn_blocking(move || {
                    for category in plan.categories.clone() {
                        if category != Autofill {
                            plan.record(category, disk::clear(&root, category).is_ok());
                        }
                    }
                    plan
                })
                .await
                .map_err(std::io::Error::other)?;
            }
            if (plan.categories.contains(&Cookies) || plan.categories.contains(&Storage))
                && store
                    .invalidate_sign_in_results(&profile, |host| plan.matches(host))
                    .is_err()
            {
                plan.warnings
                    .push("Saved sign-in checks may be stale.".into());
            }
            Ok(plan)
        })
        .await
        .map_err(std::io::Error::other)?
    }
}
