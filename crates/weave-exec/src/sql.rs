//! `data.sql`: queries against SQLite, PostgreSQL and MySQL/MariaDB.
//!
//! Connections are pooled per URL for the life of the process, so many jobs
//! share a few connections. Rows come back as objects by column name;
//! statements without rows give `{rowsAffected, lastInsertId}`.

use std::collections::HashMap;
use std::str::FromStr;
use std::sync::{Mutex, OnceLock};
use std::time::Duration;

use serde_json::{Map, Value, json};
use sqlx::{Column, Row, TypeInfo};

#[derive(Clone)]
enum Pool {
    Pg(sqlx::PgPool),
    My(sqlx::MySqlPool),
    Lite(sqlx::SqlitePool),
}

fn pools() -> &'static Mutex<HashMap<(String, bool), Pool>> {
    static POOLS: OnceLock<Mutex<HashMap<(String, bool), Pool>>> = OnceLock::new();
    POOLS.get_or_init(Default::default)
}

// Relative SQLite paths expand to a unique URL for each job. Bound idle
// references without evicting in-memory databases or closing active handles.
const DISK_POOL_LIMIT: usize = 32;
type DiskPools = hashlink::LinkedHashMap<(String, bool), sqlx::SqlitePool>;

fn disk_pools() -> &'static Mutex<DiskPools> {
    static DISK: OnceLock<Mutex<DiskPools>> = OnceLock::new();
    DISK.get_or_init(Default::default)
}

// These operations can open additional files outside the checked database.
// SQLite also uses ATTACH internally for VACUUM INTO.
extern "C" fn authorize(
    _: *mut std::ffi::c_void,
    action: i32,
    arg: *const std::ffi::c_char,
    _: *const std::ffi::c_char,
    _: *const std::ffi::c_char,
    _: *const std::ffi::c_char,
) -> i32 {
    use libsqlite3_sys::*;
    if action == SQLITE_ATTACH {
        return SQLITE_DENY;
    }
    if action == SQLITE_PRAGMA && !arg.is_null() {
        // SAFETY: SQLite provides the pragma name for the duration of this callback.
        let name = unsafe { std::ffi::CStr::from_ptr(arg) }.to_bytes();
        if name.eq_ignore_ascii_case(b"temp_store_directory")
            || name.eq_ignore_ascii_case(b"data_store_directory")
        {
            return SQLITE_DENY;
        }
    }
    SQLITE_OK
}

async fn pool(url: &str, allow_host_files: bool) -> Result<Pool, String> {
    let key = (url.to_owned(), allow_host_files);
    if let Some(p) = pools().lock().expect("sql pools").get(&key) {
        return Ok(p.clone());
    }
    let scheme = url.split(':').next().unwrap_or("");
    macro_rules! opts {
        () => {
            sqlx::pool::PoolOptions::new()
                .max_connections(8)
                .acquire_timeout(Duration::from_secs(30))
        };
    }
    let pool = match scheme {
        "postgres" | "postgresql" => Pool::Pg(opts!().connect(url).await.map_err(err)?),
        "mysql" | "mariadb" => {
            let url = url.replacen("mariadb:", "mysql:", 1);
            Pool::My(opts!().connect(&url).await.map_err(err)?)
        }
        "sqlite" => {
            let o = sqlx::sqlite::SqliteConnectOptions::from_str(url)
                .map_err(err)?
                .busy_timeout(Duration::from_secs(30));
            // Reserve disk databases with private permissions before SQLite
            // opens them. Memory and read-only connections must not create files.
            let (name, query) = url.split_once('?').unwrap_or((url, ""));
            let memory = matches!(name, "sqlite::memory:" | "sqlite://:memory:");
            let mode = reqwest::Url::parse(&format!("sqlite://db?{query}"))
                .map_err(err)?
                .query_pairs()
                .find(|(key, _)| key == "mode")
                .map(|(_, value)| value.into_owned());
            let in_memory = memory || mode.as_deref() == Some("memory");
            if !in_memory && let Some(p) = disk_pools().lock().expect("disk pools").to_back(&key) {
                return Ok(Pool::Lite(p.clone()));
            }
            let o = if in_memory {
                o.create_if_missing(true)
            } else {
                if mode.as_deref() != Some("ro") {
                    weave_schema::private_fs::ensure_file(o.get_filename()).map_err(err)?;
                }
                o.create_if_missing(false)
            };
            let mut options = opts!();
            if !allow_host_files {
                options = options.after_connect(|conn: &mut sqlx::SqliteConnection, _| {
                    Box::pin(async move {
                        let mut handle = conn.lock_handle().await?;
                        // SAFETY: the locked connection owns this handle. The static callback
                        // keeps no state or references to the connection.
                        let rc = unsafe {
                            libsqlite3_sys::sqlite3_set_authorizer(
                                handle.as_raw_handle().as_ptr(),
                                Some(authorize),
                                std::ptr::null_mut(),
                            )
                        };
                        if rc != libsqlite3_sys::SQLITE_OK {
                            return Err(sqlx::Error::Protocol("Cannot sandbox SQLite".into()));
                        }
                        Ok(())
                    })
                });
            }
            let db = options.connect_with(o).await.map_err(err)?;
            if !in_memory {
                let mut cache = disk_pools().lock().expect("disk pools");
                let db = cache.entry(key).or_insert(db).clone();
                if cache.len() > DISK_POOL_LIMIT {
                    cache.pop_front();
                }
                return Ok(Pool::Lite(db));
            }
            Pool::Lite(db)
        }
        other => {
            return Err(format!(
                "unsupported database '{other}': use sqlite:, postgres:// or mysql://"
            ));
        }
    };
    pools().lock().expect("sql pools").insert(key, pool.clone());
    Ok(pool)
}

fn err(e: impl std::fmt::Display) -> String {
    format!("database: {e}")
}

/// Whether a statement gives rows back.
fn returns_rows(query: &str) -> bool {
    let q = query.trim_start().to_ascii_lowercase();
    [
        "select", "with", "show", "pragma", "describe", "desc ", "explain", "values", "table ",
    ]
    .iter()
    .any(|k| q.starts_with(k))
        || q.contains(" returning ")
}

macro_rules! bind_all {
    ($q:expr, $params:expr) => {{
        let mut q = $q;
        for p in $params {
            q = match p {
                Value::Null => q.bind(None::<String>),
                Value::Bool(b) => q.bind(*b),
                Value::Number(n) => match n.as_i64() {
                    Some(i) => q.bind(i),
                    None => q.bind(n.as_f64().unwrap_or(0.0)),
                },
                Value::String(s) => q.bind(s.clone()),
                other => q.bind(other.to_string()),
            };
        }
        q
    }};
}

/// Try each Rust type in turn until one decodes the cell.
macro_rules! cell {
    ($row:expr, $i:expr, $($t:ty => $f:expr),+ $(,)?) => {{
        let row = $row;
        let i = $i;
        let mut out: Option<Value> = None;
        $(
            if out.is_none() {
                if let Ok(v) = row.try_get::<Option<$t>, _>(i) {
                    out = Some(match v { Some(v) => ($f)(v), None => Value::Null });
                }
            }
        )+
        out.unwrap_or_else(|| {
            let ty = row.columns()[i].type_info().name().to_owned();
            Value::String(format!("<{ty}: cast it to text in the query>"))
        })
    }};
}

fn pg_row(row: &sqlx::postgres::PgRow) -> Value {
    let mut m = Map::new();
    for (i, col) in row.columns().iter().enumerate() {
        let v = cell!(row, i,
            bool => Value::Bool,
            i16 => |v| json!(v),
            i32 => |v| json!(v),
            i64 => |v| json!(v),
            f32 => |v| json!(v),
            f64 => |v| json!(v),
            String => Value::String,
            Value => |v| v,
            chrono::DateTime<chrono::Utc> => |v: chrono::DateTime<chrono::Utc>| json!(v.to_rfc3339()),
            chrono::NaiveDateTime => |v: chrono::NaiveDateTime| json!(v.to_string()),
            chrono::NaiveDate => |v: chrono::NaiveDate| json!(v.to_string()),
            chrono::NaiveTime => |v: chrono::NaiveTime| json!(v.to_string()),
            Vec<u8> => |v: Vec<u8>| json!(String::from_utf8_lossy(&v)),
        );
        m.insert(col.name().to_owned(), v);
    }
    Value::Object(m)
}

fn my_row(row: &sqlx::mysql::MySqlRow) -> Value {
    let mut m = Map::new();
    for (i, col) in row.columns().iter().enumerate() {
        let is_bool = col.type_info().name() == "BOOLEAN";
        let v = if is_bool {
            cell!(row, i, bool => Value::Bool)
        } else {
            cell!(row, i,
                i64 => |v| json!(v),
                u64 => |v| json!(v),
                i32 => |v| json!(v),
                i16 => |v| json!(v),
                i8 => |v| json!(v),
                f64 => |v| json!(v),
                f32 => |v| json!(v),
                String => Value::String,
                Value => |v| v,
                chrono::NaiveDateTime => |v: chrono::NaiveDateTime| json!(v.to_string()),
                chrono::DateTime<chrono::Utc> => |v: chrono::DateTime<chrono::Utc>| json!(v.to_rfc3339()),
                chrono::NaiveDate => |v: chrono::NaiveDate| json!(v.to_string()),
                chrono::NaiveTime => |v: chrono::NaiveTime| json!(v.to_string()),
                Vec<u8> => |v: Vec<u8>| json!(String::from_utf8_lossy(&v)),
            )
        };
        m.insert(col.name().to_owned(), v);
    }
    Value::Object(m)
}

fn lite_row(row: &sqlx::sqlite::SqliteRow) -> Value {
    let mut m = Map::new();
    for (i, col) in row.columns().iter().enumerate() {
        let v = cell!(row, i,
            i64 => |v| json!(v),
            f64 => |v| json!(v),
            String => Value::String,
            Vec<u8> => |v: Vec<u8>| json!(String::from_utf8_lossy(&v)),
        );
        m.insert(col.name().to_owned(), v);
    }
    Value::Object(m)
}

/// Run one statement. `params` fill `$1, $2` (PostgreSQL) or `?`
/// (MySQL, SQLite) in order.
#[cfg(test)]
pub async fn run(url: &str, query: &str, params: Vec<Value>) -> Result<Value, String> {
    run_with_policy(url, query, params, false).await
}

pub async fn run_with_policy(
    url: &str,
    query: &str,
    params: Vec<Value>,
    allow_host_files: bool,
) -> Result<Value, String> {
    let pool = pool(url, allow_host_files).await?;
    let rows = returns_rows(query);
    Ok(match pool {
        Pool::Pg(p) => {
            let q = bind_all!(sqlx::query(query), &params);
            if rows {
                let out = q.fetch_all(&p).await.map_err(err)?;
                Value::Array(out.iter().map(pg_row).collect())
            } else {
                let r = q.execute(&p).await.map_err(err)?;
                json!({ "rowsAffected": r.rows_affected() })
            }
        }
        Pool::My(p) => {
            let q = bind_all!(sqlx::query(query), &params);
            if rows {
                let out = q.fetch_all(&p).await.map_err(err)?;
                Value::Array(out.iter().map(my_row).collect())
            } else {
                let r = q.execute(&p).await.map_err(err)?;
                json!({ "rowsAffected": r.rows_affected(), "lastInsertId": r.last_insert_id() })
            }
        }
        Pool::Lite(p) => {
            let q = bind_all!(sqlx::query(query), &params);
            if rows {
                let out = q.fetch_all(&p).await.map_err(err)?;
                Value::Array(out.iter().map(lite_row).collect())
            } else {
                let r = q.execute(&p).await.map_err(err)?;
                json!({ "rowsAffected": r.rows_affected(), "lastInsertId": r.last_insert_rowid() })
            }
        }
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn job_databases_have_bounded_pool_lifetime() {
        let tmp = tempfile::tempdir().unwrap();
        let url = |i| format!("sqlite://{}/{i}.db", tmp.path().display());
        for i in 0..=DISK_POOL_LIMIT {
            run(&url(i), "CREATE TABLE t (id INTEGER)", vec![])
                .await
                .unwrap();
        }
        {
            let cache = disk_pools().lock().unwrap();
            assert!(cache.len() <= DISK_POOL_LIMIT);
            assert!(!cache.contains_key(&(url(0), false)));
        }
        run(&url(0), "SELECT * FROM t", vec![]).await.unwrap();
    }

    #[tokio::test]
    async fn sqlite_denies_secondary_files() {
        let tmp = tempfile::tempdir().unwrap();
        let target = tmp.path().join("other.db");
        for stmt in ["ATTACH DATABASE ? AS other", "VACUUM INTO ?"] {
            let result = run("sqlite::memory:", stmt, vec![json!(target)]).await;
            assert!(result.is_err(), "{stmt}");
            assert!(!target.exists());
        }
    }

    #[tokio::test]
    async fn sqlite_round_trip() {
        let dir = tempfile::tempdir().unwrap();
        let url = format!("sqlite://{}", dir.path().join("t.db").display());
        run(
            &url,
            "CREATE TABLE acc (id INTEGER PRIMARY KEY, login TEXT, score REAL, note BLOB)",
            vec![],
        )
        .await
        .unwrap();
        let r = run(
            &url,
            "INSERT INTO acc (login, score) VALUES (?, ?)",
            vec![json!("anna"), json!(2.5)],
        )
        .await
        .unwrap();
        assert_eq!(r["rowsAffected"], 1);
        assert_eq!(r["lastInsertId"], 1);
        run(
            &url,
            "INSERT INTO acc (login, score) VALUES (?, ?)",
            vec![json!("bob"), Value::Null],
        )
        .await
        .unwrap();
        let rows = run(&url, "SELECT id, login, score FROM acc ORDER BY id", vec![])
            .await
            .unwrap();
        assert_eq!(
            rows,
            json!([
                {"id": 1, "login": "anna", "score": 2.5},
                {"id": 2, "login": "bob", "score": null}
            ])
        );
        let upd = run(
            &url,
            "UPDATE acc SET score = 1 WHERE login = 'bob' RETURNING id",
            vec![],
        )
        .await
        .unwrap();
        assert_eq!(upd, json!([{"id": 2}]));
    }

    /// Runs when `WEAVE_TEST_POSTGRES` holds a database URL.
    #[tokio::test]
    async fn postgres_types() {
        let Ok(url) = std::env::var("WEAVE_TEST_POSTGRES") else {
            return;
        };
        run(&url, "DROP TABLE IF EXISTS weave_t", vec![])
            .await
            .unwrap();
        run(
            &url,
            "CREATE TABLE weave_t (id SERIAL, login TEXT, ok BOOL, n INT4, big INT8, \
             f FLOAT8, at TIMESTAMPTZ DEFAULT '2026-01-02T03:04:05Z', meta JSONB, price NUMERIC)",
            vec![],
        )
        .await
        .unwrap();
        let r = run(
            &url,
            "INSERT INTO weave_t (login, ok, n, big, f, meta, price) \
             VALUES ($1, $2, 7, 9000000000, 1.5, '{\"a\":1}', 2.50)",
            vec![json!("anna"), json!(true)],
        )
        .await
        .unwrap();
        assert_eq!(r["rowsAffected"], 1);
        let rows = run(
            &url,
            "SELECT id, login, ok, n, big, f, at, meta, price, price::text AS p FROM weave_t",
            vec![],
        )
        .await
        .unwrap();
        let row = &rows[0];
        assert_eq!(row["id"], 1);
        assert_eq!(row["login"], "anna");
        assert_eq!(row["ok"], true);
        assert_eq!(row["n"], 7);
        assert_eq!(row["big"], 9_000_000_000i64);
        assert_eq!(row["f"], 1.5);
        assert_eq!(row["at"], "2026-01-02T03:04:05+00:00");
        assert_eq!(row["meta"], json!({"a": 1}));
        assert!(row["price"].as_str().unwrap().contains("cast it to text"));
        assert_eq!(row["p"], "2.50");
    }

    #[test]
    fn knows_which_statements_return_rows() {
        assert!(returns_rows("  select 1"));
        assert!(returns_rows("WITH x AS (select 1) select * from x"));
        assert!(returns_rows("insert into t values (1) returning id"));
        assert!(!returns_rows("insert into t values (1)"));
        assert!(!returns_rows("update t set a = 1"));
    }
}
