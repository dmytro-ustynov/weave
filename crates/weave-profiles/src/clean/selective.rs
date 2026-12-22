use super::{
    Category::{Cookies, Storage},
    CleanReport, ProfileStore, disk,
};
use futures_util::TryStreamExt;
use sqlx::{Connection, sqlite::SqliteConnectOptions};
use std::{collections::BTreeSet, path::Path};
use url::Url;
use weave_browser::{BrowserDriver, ChromeDriver};
use weave_schema::{Profile, Secrets};

fn origin(set: &mut BTreeSet<String>, address: &str, plan: &CleanReport) {
    if let Ok(url) = Url::parse(address)
        && matches!(url.scheme(), "http" | "https")
        && url.host_str().is_some_and(|host| plan.matches(host))
    {
        set.insert(url.origin().ascii_serialization());
    }
}

async fn origins(
    root: &Path,
    profile: &Profile,
    plan: &CleanReport,
) -> sqlx::Result<BTreeSet<String>> {
    let mut set = BTreeSet::new();
    for host in &plan.sites {
        for scheme in ["https", "http"] {
            origin(&mut set, &format!("{scheme}://{host}"), plan);
        }
    }
    for check in profile.sign_in_checks.values() {
        origin(&mut set, &check.url, plan);
    }
    for folder in ["IndexedDB", "Service Worker"] {
        let path = root.join(folder);
        disk::directory(&path)?;
        if !path.exists() {
            continue;
        }
        for entry in std::fs::read_dir(path)? {
            let name = entry?.file_name();
            let Some(name) = name.to_str() else {
                continue;
            };
            let name = name
                .strip_suffix(".indexeddb.leveldb")
                .or_else(|| name.strip_suffix(".indexeddb.blob"))
                .unwrap_or(name);
            let Some((scheme, rest)) = name.split_once('_') else {
                continue;
            };
            let Some((host, port)) = rest.rsplit_once('_') else {
                continue;
            };
            let Ok(port) = port.parse::<u16>() else {
                continue;
            };
            if !matches!(scheme, "http" | "https") || url::Host::parse(host).is_err() {
                continue;
            }
            let suffix = if port == 0 {
                String::new()
            } else {
                format!(":{port}")
            };
            origin(&mut set, &format!("{scheme}://{host}{suffix}"), plan);
        }
    }
    let path = root.join("History");
    if disk::regular(&path)? {
        let opts = SqliteConnectOptions::new()
            .filename(path)
            .read_only(true)
            .immutable(true)
            .pragma("trusted_schema", "OFF");
        let Ok(mut db) = sqlx::SqliteConnection::connect_with(&opts).await else {
            return Ok(set);
        };
        let mut urls = sqlx::query_scalar::<_, String>("SELECT url FROM urls").fetch(&mut db);
        while let Some(address) = urls.try_next().await? {
            origin(&mut set, &address, plan);
        }
        drop(urls);
        db.close().await?;
    }
    Ok(set)
}

pub(super) async fn browser(
    store: &ProfileStore,
    profile: &Profile,
    root: &Path,
    secrets: &Secrets,
    plan: &mut CleanReport,
) {
    let storage = plan.categories.contains(&Storage);
    let cookies = plan.categories.contains(&Cookies);
    let targets = if storage {
        origins(root, profile, plan).await.ok()
    } else {
        None
    };
    if storage && targets.as_ref().is_none_or(BTreeSet::is_empty) {
        plan.record(Storage, false);
        if !cookies {
            return;
        }
    }
    let launch = async {
        let mut opts = store.launch_options(profile).ok()?;
        opts.headless = true;
        crate::apply_secrets(&mut opts, secrets).ok()?;
        ChromeDriver::launch(opts).await.ok()
    };
    let Some(mut driver) = launch.await else {
        if cookies {
            plan.record(Cookies, false);
        }
        if storage && !plan.skipped.contains(&Storage) {
            plan.record(Storage, false);
        }
        return;
    };
    if cookies {
        let result = driver
            .clear_matching_cookies(|d| plan.cookie_matches(d))
            .await;
        if matches!(result, Ok(false)) {
            plan.warnings
                .push("Partitioned cookies were left intact.".into());
        }
        plan.record(Cookies, result.is_ok());
    }
    if let Some(targets) = targets
        && !targets.is_empty()
    {
        let mut ok = true;
        for target in targets {
            // Never request cookies here: shared parent-domain cookies need
            // the separate exact-domain and protected-descendant checks.
            ok &= driver
                .clear_site_data(
                    &target,
                    "file_systems,local_storage,indexeddb,cache_storage,service_workers",
                )
                .await
                .is_ok();
        }
        plan.record(Storage, ok);
    }
    let _ = driver.close().await;
}
