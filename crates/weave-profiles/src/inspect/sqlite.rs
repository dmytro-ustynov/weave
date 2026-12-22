use chrono::{DateTime, Utc};
use futures_util::TryStreamExt;
use sqlx::{Connection, Row, SqliteConnection, sqlite::SqliteConnectOptions};

use super::{Cookie, ProfileReport, domain, files::Snapshot, web_domain};

// Chromium stores microseconds since 1601. Zero denotes a session cookie
// or absent time, not a date to display.
fn timestamp(value: i64) -> Option<DateTime<Utc>> {
    if value <= 0 {
        return None;
    }
    DateTime::from_timestamp_micros(value - 11_644_473_600_000_000)
}

impl ProfileReport {
    pub(super) fn database_warning(&mut self, name: &str) {
        match name {
            "Login Data" => self.saved_logins = None,
            "Web Data" => self.autofill = None,
            _ => (),
        }
        self.warnings.push(format!(
            "Could not fully inspect {name}. Results may be incomplete."
        ));
    }
}

pub(super) async fn read(snapshot: &Snapshot, report: &mut ProfileReport) {
    for (name, path) in &snapshot.databases {
        let options = SqliteConnectOptions::new()
            .filename(path)
            .pragma("trusted_schema", "OFF")
            .pragma("query_only", "ON")
            .pragma("temp_store", "MEMORY");
        let Ok(mut db) = SqliteConnection::connect_with(&options).await else {
            report.database_warning(name);
            continue;
        };
        if query(&mut db, name, report).await.is_err() {
            // Driver errors may contain sensitive text. Return a fixed warning.
            report.database_warning(name);
        }
        let _ = db.close().await;
    }
}

async fn query(
    db: &mut SqliteConnection,
    name: &str,
    report: &mut ProfileReport,
) -> sqlx::Result<()> {
    let table = match name {
        "Login Data" => "logins",
        "Web Data" => "autofill",
        "History" => "urls",
        _ => "cookies",
    };
    // Only inspect ordinary tables, never a substituted view.
    sqlx::query("SELECT 1 FROM pragma_table_list WHERE schema='main' AND name=? AND type='table'")
        .bind(table)
        .fetch_one(&mut *db)
        .await?;
    match table {
        "logins" => {
            report.saved_logins = Some(
                sqlx::query_scalar("SELECT count(*) FROM logins")
                    .fetch_one(db)
                    .await?,
            )
        }
        "autofill" => {
            report.autofill = Some(
                sqlx::query_scalar("SELECT count(*) FROM autofill")
                    .fetch_one(db)
                    .await?,
            )
        }
        "urls" => {
            let mut rows = sqlx::query(
                "SELECT url, visit_count, last_visit_time FROM urls WHERE visit_count > 0",
            )
            .fetch(db);
            while let Some(row) = rows.try_next().await? {
                let Some(key) = web_domain(row.try_get("url")?) else {
                    continue;
                };
                let visits = row.try_get::<i64, _>("visit_count")? as u64;
                let last = timestamp(row.try_get("last_visit_time")?);
                let site = report.sites.entry(key).or_default();
                site.visits = site.visits.saturating_add(visits);
                report.visits = report.visits.saturating_add(visits);
                site.last_visit = site.last_visit.max(last);
            }
        }
        _ => {
            let mut rows = sqlx::query(
                "SELECT host_key, name, expires_utc, is_secure, is_httponly FROM cookies",
            )
            .fetch(db);
            while let Some(row) = rows.try_next().await? {
                let Some(key) = domain(row.try_get("host_key")?) else {
                    continue;
                };
                let cookie = Cookie {
                    name: row.try_get("name")?,
                    secure: row.try_get("is_secure")?,
                    http_only: row.try_get("is_httponly")?,
                    expires_at: timestamp(row.try_get("expires_utc")?),
                };
                let site = report.sites.entry(key).or_default();
                if let Some(time) = cookie.expires_at {
                    site.earliest_expiry = Some(site.earliest_expiry.map_or(time, |t| t.min(time)));
                    site.latest_expiry = site.latest_expiry.max(Some(time));
                }
                site.cookies.push(cookie);
                site.cookie_count = site.cookies.len();
                report.cookie_count += 1;
            }
        }
    }
    Ok(())
}
