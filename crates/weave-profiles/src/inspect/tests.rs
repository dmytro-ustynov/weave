use std::fs;
use std::path::Path;

use serde_json::json;
use sqlx::{Connection, Executor, SqliteConnection, sqlite::SqliteConnectOptions};

use super::*;
use crate::ProfileError;

fn sample(dir: &Path) -> ProfileStore {
    let store = ProfileStore::new(dir);
    store.save(&serde_json::from_value(json!({
        "id":"shop",
        "signInChecks":{"account":{"url":"https://auth.example.co.uk/private","target":"#secret-target"}}
    })).unwrap()).unwrap();
    store
}

async fn database(path: &Path, sql: &str) {
    let mut db = SqliteConnection::connect_with(
        &SqliteConnectOptions::new()
            .filename(path)
            .create_if_missing(true),
    )
    .await
    .unwrap();
    db.execute(sql).await.unwrap();
    db.close().await.unwrap();
}

#[tokio::test]
async fn reports_only_metadata_and_groups_sites() {
    let dir = tempfile::tempdir().unwrap();
    let store = sample(dir.path());
    let root = dir.path().join("shop/user-data/Default");
    fs::create_dir_all(root.join("Network")).unwrap();
    let cookies = root.join("Network/Cookies");
    database(&cookies, "CREATE TABLE cookies(host_key TEXT, name TEXT, expires_utc INTEGER, is_secure INTEGER, is_httponly INTEGER, encrypted_value BLOB);
        INSERT INTO cookies VALUES ('.shop.example.co.uk','cart',11644473602000000,1,1,'hidden-token'), ('example.co.uk','test',11644473601000000,0,0,'hidden-token'), ('login.example.co.uk','session',0,1,0,'hidden-token');").await;
    let before = fs::read(&cookies).unwrap();
    database(&root.join("History"), "CREATE TABLE urls(url TEXT, visit_count INTEGER, last_visit_time INTEGER, title TEXT);
        INSERT INTO urls VALUES ('https://user:pass@shop.example.co.uk/private?auth=hidden',2,11644473601000000,'hidden title'), ('https://news.example.co.uk/',3,11644473603000000,'hidden title'),('file:///private',7,0,'hidden title');").await;
    database(
        &root.join("Login Data"),
        "CREATE TABLE logins(password_value TEXT); INSERT INTO logins VALUES ('hidden-password');",
    )
    .await;
    database(
        &root.join("Web Data"),
        "CREATE TABLE autofill(value TEXT); INSERT INTO autofill VALUES ('hidden-address');",
    )
    .await;
    for (file, size) in [
        ("IndexedDB/https_app.example.co.uk_0.indexeddb.leveldb/a", 7),
        ("Service Worker/Database/a", 13),
        ("Local Storage/leveldb/LOG", 17),
        ("Code Cache/js/a", 31),
        ("Preferences", 23),
    ] {
        let path = root.join(file);
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(path, vec![0; size]).unwrap();
    }
    let report = store.inspect("shop", LockContext::default()).await.unwrap();
    assert!(report.warnings.is_empty(), "{:?}", report.warnings);
    assert_eq!(report.sites.len(), 1);
    let site = &report.sites["example.co.uk"];
    assert_eq!(report.cookie_count, 3);
    assert_eq!(site.cookies.len(), 3);
    assert_eq!(site.cookie_count, 3);
    assert!(
        site.cookies
            .iter()
            .any(|c| c.name == "cart" && c.secure && c.http_only)
    );
    assert_eq!(site.earliest_expiry.unwrap().timestamp(), 1);
    assert_eq!(site.latest_expiry.unwrap().timestamp(), 2);
    assert_eq!(site.visits, 5);
    assert_eq!(site.last_visit.unwrap().timestamp(), 3);
    assert_eq!(site.storage_bytes, 7);
    assert!(site.checks["account"].is_none());
    assert_eq!(report.category_bytes["storage"], 37);
    assert_eq!(report.category_bytes["cache"], 31);
    assert_eq!(report.category_bytes["settings"], 23);
    assert_eq!(report.saved_logins, Some(1));
    assert_eq!(report.autofill, Some(1));
    assert_eq!(fs::read(cookies).unwrap(), before);
    let text = serde_json::to_string(&report).unwrap();
    for forbidden in [
        "hidden",
        "password",
        "pass@",
        "secret-target",
        "private",
        "https://",
        "title",
        "encrypted_value",
    ] {
        assert!(!text.contains(forbidden), "{forbidden}");
    }
    assert_eq!(domain("127.0.0.1").unwrap(), "127.0.0.1");
    assert_eq!(domain("localhost").unwrap(), "localhost");
}

#[tokio::test]
async fn idle_only_and_partial_results() {
    let dir = tempfile::tempdir().unwrap();
    let store = sample(dir.path());
    let lock = store.lock("shop").unwrap();
    assert!(matches!(
        store.inspect("shop", LockContext::default()).await,
        Err(ProfileError::Locked(..))
    ));
    drop(lock);
    let blank = store.inspect("shop", LockContext::default()).await.unwrap();
    assert_eq!(blank.total_bytes, 0);
    assert!(blank.warnings.is_empty());
    let root = dir.path().join("shop/user-data/Default");
    fs::create_dir_all(root.join("Cache")).unwrap();
    fs::write(root.join("Login Data"), "hidden").unwrap();
    fs::write(root.join("Cache/entry"), "abc").unwrap();
    #[cfg(unix)]
    std::os::unix::fs::symlink(dir.path(), root.join("Cache/loop")).unwrap();
    let report = store.inspect("shop", LockContext::default()).await.unwrap();
    assert_eq!(report.saved_logins, None);
    assert_eq!(report.category_bytes["cache"], 3);
    assert!(!report.warnings.is_empty());
    assert!(!report.warnings.join(" ").contains("hidden"));
}
