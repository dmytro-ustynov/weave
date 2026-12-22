use super::*;
use serde_json::{Value, json};
use sqlx::{Connection, Executor, SqliteConnection, sqlite::SqliteConnectOptions};
use std::{
    fs,
    path::{Path, PathBuf},
};

fn fixture(dir: &Path, keep: &[&str]) -> (ProfileStore, PathBuf) {
    let store = ProfileStore::new(dir);
    store
        .save(&serde_json::from_value(json!({"id":"sample","data":{"keepSites":keep}})).unwrap())
        .unwrap();
    let root = dir.join("sample/user-data/Default");
    fs::create_dir_all(root.join("Cache")).unwrap();
    fs::write(root.join("Cache/test"), "cached").unwrap();
    (store, root)
}

async fn clean(store: &ProfileStore, spec: Value) -> Result<CleanReport> {
    store
        .clean(
            "sample",
            serde_json::from_value(spec).unwrap(),
            LockContext::default(),
            Arc::default(),
        )
        .await
}

async fn reviewed(store: &ProfileStore, mut spec: Value) -> Result<CleanReport> {
    let preview = clean(store, spec.clone()).await?;
    spec["previewToken"] = json!(preview.preview_token.unwrap());
    spec["confirm"] = json!(true);
    clean(store, spec).await
}

#[tokio::test]
async fn confirmation_rejects_missing_changed_and_stale_previews() {
    let tmp = tempfile::tempdir().unwrap();
    let (store, root) = fixture(tmp.path(), &["example.org"]);
    let mut spec = json!({"categories":["cache"]});
    let preview = clean(&store, spec.clone()).await.unwrap();
    assert!(preview.skipped.contains(&Cache));
    spec["confirm"] = json!(true);
    assert!(clean(&store, spec.clone()).await.is_err());
    spec["previewToken"] = json!(preview.preview_token.unwrap());
    for patch in [
        json!({"categories":["history"]}),
        json!({"sites":["example.org"]}),
        json!({"exceptSites":["example.net"]}),
        json!({"overrideKeepSites":true,"confirmOverride":true}),
    ] {
        let mut changed = spec.clone();
        changed
            .as_object_mut()
            .unwrap()
            .extend(patch.as_object().unwrap().clone());
        assert!(clean(&store, changed).await.is_err());
    }
    let mut profile = store.load("sample").unwrap();
    profile.data.keep_sites.clear();
    store.save(&profile).unwrap();
    assert!(clean(&store, spec).await.is_err());
    assert!(root.join("Cache/test").exists());
    reviewed(&store, json!({"categories":["cache"]}))
        .await
        .unwrap();
    assert!(!root.join("Cache/test").exists());
}

async fn database(path: &Path) -> SqliteConnection {
    SqliteConnection::connect_with(
        &SqliteConnectOptions::new()
            .filename(path)
            .create_if_missing(true),
    )
    .await
    .unwrap()
}

#[tokio::test]
async fn previews_and_overrides_do_not_bypass_protections() {
    let tmp = tempfile::tempdir().unwrap();
    let (store, root) = fixture(tmp.path(), &["login.example.org"]);
    let path = root.join("Cache/test");
    let mut spec = json!({"categories":["cache"],"overrideKeepSites":true});
    let preview = clean(&store, spec.clone()).await.unwrap();
    assert!(preview.preview && preview.categories.contains(&Cache) && path.exists());
    spec["previewToken"] = json!(preview.preview_token.unwrap());
    spec["confirm"] = json!(true);
    assert!(clean(&store, spec.clone()).await.is_err());
    assert!(path.exists());
    spec["confirmOverride"] = json!(true);
    let result = reviewed(
        &store,
        json!({
            "categories":["cache"], "overrideKeepSites":true,
            "confirmOverride":true, "exceptSites":["other.org"]
        }),
    )
    .await
    .unwrap();
    assert!(result.skipped.contains(&Cache) && path.exists());
    let lock = store.lock("sample").unwrap();
    assert!(matches!(
        clean(&store, spec.clone()).await,
        Err(ProfileError::Locked(..))
    ));
    drop(lock);
    let result = clean(&store, spec).await.unwrap();
    assert!(result.applied.contains(&Cache) && !path.exists());
    assert_eq!(
        store.load("sample").unwrap().data.keep_sites,
        ["login.example.org"]
    );
}

#[tokio::test]
async fn selective_history_and_shared_cookie_boundaries() {
    let tmp = tempfile::tempdir().unwrap();
    let (store, root) = fixture(tmp.path(), &["login.example.org"]);
    let path = root.join("History");
    let mut db = database(&path).await;
    db.execute("CREATE TABLE urls(id INTEGER PRIMARY KEY,url TEXT); CREATE TABLE visits(id INTEGER PRIMARY KEY,url INTEGER);
        INSERT INTO urls VALUES (1,'https://shop.example.org/a'),(2,'https://id.login.example.org/a'),(3,'https://notexample.org/'),(4,'https://extra.example.org/');
        INSERT INTO visits VALUES (1,1),(2,2),(3,3),(4,4);").await.unwrap();
    db.close().await.unwrap();
    let report = reviewed(
        &store,
        json!({
            "categories":["history","logins","autofill","permissions","cache"],
            "sites":["example.org"], "exceptSites":["extra.example.org"]
        }),
    )
    .await
    .unwrap();
    assert_eq!(
        report.skipped,
        BTreeSet::from([Cache, Logins, Autofill, Permissions])
    );
    assert!(report.applied.contains(&History));
    assert!(!report.cookie_matches(".example.org"));
    assert!(!report.cookie_matches(".login.example.org"));
    assert!(report.cookie_matches("shop.example.org"));
    assert!(!report.cookie_matches("notexample.org"));
    let mut db = database(&path).await;
    for table in ["urls", "visits"] {
        let ids: Vec<i64> = sqlx::query_scalar(&format!("SELECT id FROM {table} ORDER BY id"))
            .fetch_all(&mut db)
            .await
            .unwrap();
        assert_eq!(ids, [2, 3, 4]);
    }
}

#[tokio::test]
async fn clearing_forms_and_permissions_preserves_other_settings_and_payments() {
    let tmp = tempfile::tempdir().unwrap();
    let (store, root) = fixture(tmp.path(), &[]);
    let path = root.join("Web Data");
    let mut db = database(&path).await;
    db.execute("CREATE TABLE autofill(value TEXT); INSERT INTO autofill VALUES('one');
        CREATE TABLE autocomplete(value TEXT); INSERT INTO autocomplete VALUES('two');
        CREATE TABLE addresses(guid TEXT,record_type INTEGER); INSERT INTO addresses VALUES ('local',0),('account',1);
        CREATE TABLE address_type_tokens(guid TEXT); INSERT INTO address_type_tokens VALUES ('local'),('account');
        CREATE TABLE credit_cards(id INTEGER); INSERT INTO credit_cards VALUES (1);
        CREATE TABLE keywords(id INTEGER); INSERT INTO keywords VALUES(2);").await.unwrap();
    db.close().await.unwrap();
    let pref = root.join("Preferences");
    let options = json!({"profile":{"content_settings":{"exceptions":{
        "notifications":{"https://site.org:443,*":{},"chrome-extension://internal,*":{}},
        "site_engagement":{"https://site.org:443,*":{}}
    }}},"theme":true});
    fs::write(&pref, options.to_string()).unwrap();
    fs::write(root.join("Login Data"), "saved").unwrap();
    let result = reviewed(&store, json!({"categories":["autofill","permissions"]}))
        .await
        .unwrap();
    assert_eq!(result.applied, BTreeSet::from([Autofill, Permissions]));
    let prefs: Value = serde_json::from_slice(&fs::read(pref).unwrap()).unwrap();
    assert_eq!(prefs["theme"], true);
    let groups = &prefs["profile"]["content_settings"]["exceptions"];
    assert_eq!(
        groups["notifications"],
        json!({"chrome-extension://internal,*":{}})
    );
    assert_eq!(
        groups["site_engagement"],
        json!({"https://site.org:443,*":{}})
    );
    assert!(root.join("Login Data").exists());
    let mut db = database(&path).await;
    for (table, expected) in [
        ("credit_cards", 1),
        ("keywords", 1),
        ("autofill", 0),
        ("autocomplete", 0),
    ] {
        let count: i64 = sqlx::query_scalar(&format!("SELECT count(*) FROM {table}"))
            .fetch_one(&mut db)
            .await
            .unwrap();
        assert_eq!(count, expected);
    }
    for table in ["addresses", "address_type_tokens"] {
        let guids: Vec<String> = sqlx::query_scalar(&format!("SELECT guid FROM {table}"))
            .fetch_all(&mut db)
            .await
            .unwrap();
        assert_eq!(guids, ["account"]);
    }
    reviewed(&store, json!({"categories":["logins"]}))
        .await
        .unwrap();
    assert!(!root.join("Login Data").exists() && path.exists());
}

#[cfg(unix)]
#[tokio::test]
async fn cleanup_never_follows_linked_data_paths() {
    let tmp = tempfile::tempdir().unwrap();
    let (store, root) = fixture(tmp.path(), &[]);
    let outside = tmp.path().join("outside");
    fs::create_dir(&outside).unwrap();
    fs::write(outside.join("Cookies"), "untouched").unwrap();
    std::os::unix::fs::symlink(&outside, root.join("Network")).unwrap();
    std::os::unix::fs::symlink(&outside, root.join("Cache/link")).unwrap();
    let result = reviewed(&store, json!({"categories":["cache","cookies"]}))
        .await
        .unwrap();
    assert!(result.skipped.contains(&Cookies));
    assert_eq!(
        fs::read_to_string(outside.join("Cookies")).unwrap(),
        "untouched"
    );
}
