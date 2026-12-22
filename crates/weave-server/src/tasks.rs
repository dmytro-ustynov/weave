//! Task manager pieces: the browser budget shared by all runs, and run
//! history kept in SQLite.

use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::Mutex;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::{Duration, Instant};
use weave_schema::private_fs;

use serde_json::Value;
use sqlx::Row;
use tokio::sync::OnceCell;
use weave_sched::Admission;

/// A waiting task that has not asked again for this long is gone (paused,
/// stopped or finished) and no longer holds lower priorities back.
const WAIT_STALE: Duration = Duration::from_secs(2);

/// Most browsers open at once across every run. Higher-priority runs get
/// a free browser first.
#[derive(Default)]
pub struct Budget {
    /// 0: no limit.
    limit: AtomicUsize,
    used: Mutex<usize>,
    waiting: Mutex<HashMap<String, (i64, Instant)>>,
}

impl Budget {
    pub fn new(limit: Option<usize>) -> Self {
        Self {
            limit: AtomicUsize::new(limit.unwrap_or(0)),
            ..Default::default()
        }
    }

    pub fn limit(&self) -> Option<usize> {
        match self.limit.load(Ordering::Relaxed) {
            0 => None,
            n => Some(n),
        }
    }

    pub fn set_limit(&self, limit: Option<usize>) {
        self.limit.store(limit.unwrap_or(0), Ordering::Relaxed);
    }

    pub fn in_use(&self) -> usize {
        *self.used.lock().unwrap()
    }
}

impl Admission for Budget {
    fn try_admit(&self, task: &str, priority: i64) -> bool {
        let mut waiting = self.waiting.lock().unwrap();
        waiting.retain(|_, (_, at)| at.elapsed() < WAIT_STALE);
        let mut used = self.used.lock().unwrap();
        let free = self.limit().is_none_or(|l| *used < l);
        let outranked = waiting.iter().any(|(t, (p, _))| t != task && *p > priority);
        if free && !outranked {
            *used += 1;
            waiting.remove(task);
            true
        } else {
            waiting.insert(task.to_owned(), (priority, Instant::now()));
            false
        }
    }

    fn release(&self, _task: &str) {
        let mut used = self.used.lock().unwrap();
        *used = used.saturating_sub(1);
    }
}

/// Finished runs in `<out>/.weave/history.db`, so the run list survives restarts.
pub struct History {
    path: PathBuf,
    pool: OnceCell<Option<sqlx::SqlitePool>>,
}

impl History {
    pub fn new(path: PathBuf) -> Self {
        Self {
            path,
            pool: OnceCell::new(),
        }
    }

    async fn pool(&self) -> Option<&sqlx::SqlitePool> {
        self.pool
            .get_or_init(|| async {
                match self.open().await {
                    Ok(p) => Some(p),
                    Err(e) => {
                        tracing::warn!("run history at {} is off: {e}", self.path.display());
                        None
                    }
                }
            })
            .await
            .as_ref()
    }

    async fn open(&self) -> Result<sqlx::SqlitePool, sqlx::Error> {
        if let Some(dir) = self.path.parent() {
            private_fs::create_dir_all(dir)?;
        }
        private_fs::ensure_file(&self.path)?;
        let opts = sqlx::sqlite::SqliteConnectOptions::new()
            .filename(&self.path)
            .journal_mode(sqlx::sqlite::SqliteJournalMode::Wal)
            .busy_timeout(Duration::from_secs(10));
        let pool = sqlx::pool::PoolOptions::new()
            .max_connections(2)
            .connect_with(opts)
            .await?;
        sqlx::query(
            "CREATE TABLE IF NOT EXISTS runs (
                id TEXT PRIMARY KEY,
                scenario TEXT NOT NULL,
                started_at INTEGER NOT NULL,
                json TEXT NOT NULL
            )",
        )
        .execute(&pool)
        .await?;
        sqlx::query("CREATE INDEX IF NOT EXISTS runs_by_scenario ON runs (scenario, started_at)")
            .execute(&pool)
            .await?;
        Ok(pool)
    }

    /// Store a finished run (step-by-step events left out).
    pub async fn save(&self, run: &Value) {
        let Some(pool) = self.pool().await else {
            return;
        };
        let mut run = run.clone();
        if let Some(results) = run.get_mut("results").and_then(Value::as_array_mut) {
            for r in results {
                if let Some(report) = r.get_mut("report").and_then(Value::as_object_mut) {
                    report.remove("events");
                }
            }
        }
        let res = sqlx::query(
            "INSERT OR REPLACE INTO runs (id, scenario, started_at, json) VALUES (?, ?, ?, ?)",
        )
        .bind(run["id"].as_str().unwrap_or_default().to_owned())
        .bind(run["scenario"].as_str().unwrap_or_default().to_owned())
        .bind(run["startedAt"].as_i64().unwrap_or(0))
        .bind(run.to_string())
        .execute(pool)
        .await;
        if let Err(e) = res {
            tracing::warn!("saving run history: {e}");
        }
    }

    /// Newest first, without per-job results.
    pub async fn list(&self, scenario: Option<&str>, limit: usize) -> Vec<Value> {
        let Some(pool) = self.pool().await else {
            return Vec::new();
        };
        let rows = match scenario {
            Some(s) => {
                sqlx::query(
                    "SELECT json FROM runs WHERE scenario = ? ORDER BY started_at DESC, id DESC LIMIT ?",
                )
                .bind(s.to_owned())
                .bind(limit as i64)
                .fetch_all(pool)
                .await
            }
            None => {
                sqlx::query("SELECT json FROM runs ORDER BY started_at DESC, id DESC LIMIT ?")
                    .bind(limit as i64)
                    .fetch_all(pool)
                    .await
            }
        };
        rows.unwrap_or_default()
            .iter()
            .filter_map(|r| serde_json::from_str::<Value>(&r.get::<String, _>(0)).ok())
            .map(|mut v| {
                if let Some(m) = v.as_object_mut() {
                    m.remove("results");
                }
                v
            })
            .collect()
    }

    pub async fn get(&self, id: &str) -> Option<Value> {
        let pool = self.pool().await?;
        let row = sqlx::query("SELECT json FROM runs WHERE id = ?")
            .bind(id.to_owned())
            .fetch_optional(pool)
            .await
            .ok()??;
        serde_json::from_str(&row.get::<String, _>(0)).ok()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn budget_serves_higher_priority_first() {
        let b = Budget::new(Some(1));
        assert!(b.try_admit("low", 0));
        // Full: both wait.
        assert!(!b.try_admit("low", 0));
        assert!(!b.try_admit("high", 5));
        b.release("low");
        // The low one asks first but the high one is waiting.
        assert!(!b.try_admit("low", 0));
        assert!(b.try_admit("high", 5));
        b.release("high");
        // A waiter that stopped asking no longer blocks.
        assert!(b.try_admit("low", 0));
        assert_eq!(b.in_use(), 1);
        b.set_limit(None);
        assert!(b.try_admit("x", 0));
    }

    #[tokio::test]
    async fn history_round_trip() {
        let dir = tempfile::tempdir().unwrap();
        let h = History::new(dir.path().join("out/.weave/history.db"));
        for (id, sc, at) in [("r1", "a", 1), ("r2", "b", 2), ("r3", "a", 3)] {
            h.save(&json!({
                "id": id, "scenario": sc, "startedAt": at,
                "results": [{ "index": 0, "report": { "events": [1, 2], "variables": {} } }]
            }))
            .await;
        }
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            for (name, mode) in [
                ("out", 0o700),
                ("out/.weave", 0o700),
                ("out/.weave/history.db", 0o600),
                ("out/.weave/history.db-wal", 0o600),
                ("out/.weave/history.db-shm", 0o600),
            ] {
                assert_eq!(
                    dir.path()
                        .join(name)
                        .metadata()
                        .unwrap()
                        .permissions()
                        .mode()
                        & 0o777,
                    mode,
                    "{name}"
                );
            }
        }
        let all = h.list(None, 10).await;
        assert_eq!(
            all.iter().map(|r| r["id"].clone()).collect::<Vec<_>>(),
            vec!["r3", "r2", "r1"]
        );
        assert!(all[0].get("results").is_none());
        assert_eq!(h.list(Some("a"), 1).await.len(), 1);
        let one = h.get("r2").await.unwrap();
        assert!(one["results"][0]["report"].get("events").is_none());
        assert!(h.get("nope").await.is_none());
    }
}
