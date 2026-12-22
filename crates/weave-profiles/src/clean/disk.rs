use super::{Category, CleanReport};
use serde_json::Value;
use sqlx::{Connection, Row, SqliteConnection, sqlite::SqliteConnectOptions};
use std::{fs, io, path::Path};
use url::Url;

pub(super) fn directory(path: &Path) -> io::Result<()> {
    match path.symlink_metadata() {
        Ok(m) if m.is_dir() => Ok(()),
        Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(()),
        _ => Err(io::Error::other(
            "Cleanup requires an unlinked profile directory",
        )),
    }
}

pub(super) fn regular(path: &Path) -> io::Result<bool> {
    match path.symlink_metadata() {
        Ok(m) if m.is_file() => {
            #[cfg(unix)]
            {
                use std::os::unix::fs::MetadataExt;
                if m.nlink() != 1 {
                    return Err(io::Error::other("linked data file"));
                }
            }
            Ok(true)
        }
        Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(false),
        _ => Err(io::Error::other("Expected an unlinked regular data file")),
    }
}

fn remove(path: &Path) -> io::Result<()> {
    if regular(path)? {
        fs::remove_file(path)?;
    }
    Ok(())
}

fn remove_db(root: &Path, name: &str) -> io::Result<()> {
    for suffix in ["", "-journal", "-wal", "-shm"] {
        remove(&root.join(format!("{name}{suffix}")))?;
    }
    Ok(())
}

pub(super) fn clear(root: &Path, category: Category) -> io::Result<()> {
    use Category::*;
    let group = match category {
        Cookies => {
            directory(&root.join("Network"))?;
            remove_db(root, "Cookies")?;
            return remove_db(&root.join("Network"), "Cookies");
        }
        Logins => return remove_db(root, "Login Data"),
        Permissions => return permissions(root),
        Autofill => unreachable!("handled by SQLite"),
        History => {
            remove_db(root, "History")?;
            "history"
        }
        Cache => "cache",
        Storage => "storage",
    };
    // Reuse inspection's fixed category paths. No paths come from the request.
    for &(_, names) in crate::inspect::files::FOLDERS
        .iter()
        .filter(|(k, _)| *k == group)
    {
        for name in names {
            let path = root.join(name);
            match path.symlink_metadata() {
                Ok(m) if m.is_dir() => fs::remove_dir_all(path)?,
                Ok(_) if category == History => remove_db(root, name)?,
                Err(e) if e.kind() == io::ErrorKind::NotFound => (),
                _ => return Err(io::Error::other("Unsafe browser data path")),
            }
        }
    }
    Ok(())
}

fn permissions(root: &Path) -> io::Result<()> {
    let path = root.join("Preferences");
    if !regular(&path)? {
        return Ok(());
    }
    let mut prefs: Value = serde_json::from_slice(&fs::read(&path)?)?;
    let Some(exceptions) = prefs.pointer_mut("/profile/content_settings/exceptions") else {
        return Ok(());
    };
    let Some(groups) = exceptions.as_object_mut() else {
        return Err(io::Error::other("Unexpected settings format"));
    };
    // Keep global defaults, browser internals, extension settings and the
    // rest of Preferences intact.
    // Chromium also stores engagement scores and other non-permission
    // records in exceptions. Leave unknown groups alone.
    for (key, value) in groups {
        if !matches!(
            key.as_str(),
            "notifications"
                | "geolocation"
                | "media_stream_camera"
                | "media_stream_mic"
                | "midi_sysex"
                | "clipboard"
                | "automatic_downloads"
                | "background_sync"
                | "sensors"
                | "sound"
                | "popups"
                | "javascript"
                | "images"
                | "cookies"
                | "automatic_picture_in_picture"
                | "window_placement"
                | "local_fonts"
                | "idle_detection"
                | "display_capture"
                | "ar"
                | "vr"
                | "camera_pan_tilt_zoom"
                | "file_system_read_guard"
                | "file_system_write_guard"
                | "usb_guard"
                | "serial_guard"
                | "bluetooth_guard"
                | "hid_guard"
                | "insecure_content"
                | "storage_access"
                | "top_level_storage_access"
                | "local_network_access"
        ) {
            continue;
        }
        let Some(group) = value.as_object_mut() else {
            continue;
        };
        group.retain(|pattern, _| {
            let (host, _) = pattern.split_once(',').unwrap_or((pattern, ""));
            !(host.starts_with("https://")
                || host.starts_with("http://")
                || host.starts_with("[*.]")
                || host.starts_with("*://"))
        });
    }
    let mut temp = tempfile::NamedTempFile::new_in(root)?;
    serde_json::to_writer(&mut temp, &prefs)?;
    #[cfg(unix)]
    temp.as_file()
        .set_permissions(weave_schema::private_fs::replacement_permissions(&path)?)?;
    temp.persist(path).map_err(|e| e.error)?;
    Ok(())
}

async fn open(root: &Path, name: &str) -> sqlx::Result<Option<SqliteConnection>> {
    let path = root.join(name);
    if !regular(&path)? {
        return Ok(None);
    }
    for suffix in ["-wal", "-shm", "-journal"] {
        regular(&root.join(format!("{name}{suffix}")))?;
    }
    let opts = SqliteConnectOptions::new()
        .filename(path)
        .pragma("trusted_schema", "OFF")
        .pragma("temp_store", "MEMORY");
    let mut db = SqliteConnection::connect_with(&opts).await?;
    if sqlx::query("SELECT 1 FROM sqlite_master WHERE type='trigger'")
        .fetch_optional(&mut db)
        .await?
        .is_some()
    {
        return Err(sqlx::Error::Protocol("Unexpected triggers".into()));
    }
    Ok(Some(db))
}

pub(super) async fn autofill(root: &Path) -> sqlx::Result<()> {
    let Some(mut db) = open(root, "Web Data").await? else {
        return Ok(());
    };
    let mut tx = db.begin().await?;
    let tables: Vec<String> =
        sqlx::query_scalar("SELECT name FROM sqlite_master WHERE type='table'")
            .fetch_all(&mut *tx)
            .await?;
    let has = |name: &str| tables.iter().any(|t| t == name);
    if has("autofill") {
        sqlx::query("DELETE FROM autofill")
            .execute(&mut *tx)
            .await?;
    }
    if has("autocomplete") {
        sqlx::query("DELETE FROM autocomplete")
            .execute(&mut *tx)
            .await?;
    }
    if has("addresses") {
        // Chromium AutofillProfile::RecordType::kLocalOrSyncable = 0.
        if has("address_type_tokens") {
            sqlx::query("DELETE FROM address_type_tokens WHERE guid IN (SELECT guid FROM addresses WHERE record_type=0)").execute(&mut *tx).await?;
        }
        sqlx::query("DELETE FROM addresses WHERE record_type=0")
            .execute(&mut *tx)
            .await?;
    }
    tx.commit().await?;
    db.close().await
}

pub(super) async fn history(root: &Path, plan: &CleanReport) -> sqlx::Result<()> {
    let Some(mut db) = open(root, "History").await? else {
        return Ok(());
    };
    let mut tx = db.begin().await?;
    sqlx::query("CREATE TEMP TABLE clean_ids(id INTEGER PRIMARY KEY)")
        .execute(&mut *tx)
        .await?;
    let mut last = i64::MIN;
    loop {
        let rows = sqlx::query("SELECT id,url FROM urls WHERE id>? ORDER BY id LIMIT 512")
            .bind(last)
            .fetch_all(&mut *tx)
            .await?;
        if rows.is_empty() {
            break;
        }
        for row in rows {
            last = row.try_get("id")?;
            if let Ok(url) = Url::parse(row.try_get("url")?)
                && matches!(url.scheme(), "http" | "https")
                && url.host_str().is_some_and(|host| plan.matches(host))
            {
                sqlx::query("INSERT INTO temp.clean_ids VALUES (?)")
                    .bind(last)
                    .execute(&mut *tx)
                    .await?;
            }
        }
    }
    sqlx::query("DELETE FROM visits WHERE url IN (SELECT id FROM temp.clean_ids)")
        .execute(&mut *tx)
        .await?;
    sqlx::query("DELETE FROM urls WHERE id IN (SELECT id FROM temp.clean_ids)")
        .execute(&mut *tx)
        .await?;
    tx.commit().await?;
    db.close().await
}
