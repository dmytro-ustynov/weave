use std::collections::BTreeMap;
use std::path::Path;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use serde_json::{Value, json};
use weave_browser::{BrowserDriver, LaunchOptions, Result, SaveFormat, Target};
use weave_profiles::ProfileStore;
use weave_sched::{
    Admission, BatchOptions, Job, Launcher, TaskControl, TaskPlan, run_batch, run_task,
};
use weave_schema::{Profile, Scenario};

/// Counts how many fake browsers are open at once.
#[derive(Default, Clone)]
struct Fake {
    open: Arc<AtomicUsize>,
    peak: Arc<AtomicUsize>,
    launched_with: Arc<Mutex<Vec<Option<std::path::PathBuf>>>>,
}

struct FakeDriver {
    open: Arc<AtomicUsize>,
}

impl Launcher for Fake {
    type Driver = FakeDriver;
    async fn launch(&self, opts: LaunchOptions) -> Result<FakeDriver> {
        if let Some(user_data) = &opts.user_data_dir {
            let path = user_data.parent().unwrap().join(".lock");
            let lock: Value = serde_json::from_slice(&std::fs::read(path).unwrap()).unwrap();
            assert_eq!(lock["holder"], "run");
            assert_eq!(lock["id"], "batch");
            assert_eq!(lock["scenario"], "t");
            assert_eq!(lock["process"], "cli");
        }
        self.launched_with.lock().unwrap().push(opts.user_data_dir);
        let now = self.open.fetch_add(1, Ordering::SeqCst) + 1;
        self.peak.fetch_max(now, Ordering::SeqCst);
        Ok(FakeDriver {
            open: self.open.clone(),
        })
    }
}

impl BrowserDriver for FakeDriver {
    async fn navigate(&mut self, _: &str) -> Result<()> {
        tokio::time::sleep(Duration::from_millis(20)).await;
        Ok(())
    }
    async fn back(&mut self) -> Result<()> {
        Ok(())
    }
    async fn reload(&mut self) -> Result<()> {
        Ok(())
    }
    async fn current_url(&mut self) -> Result<String> {
        Ok(String::new())
    }
    async fn click(&mut self, _: &Target) -> Result<()> {
        Ok(())
    }
    async fn type_text(&mut self, _: &Target, _: &str) -> Result<()> {
        Ok(())
    }
    async fn press_key(&mut self, _: &str) -> Result<()> {
        Ok(())
    }
    async fn text(&mut self, _: &Target) -> Result<String> {
        Ok("x".into())
    }
    async fn wait_for(&mut self, _: &Target, _: u64) -> Result<()> {
        Ok(())
    }
    async fn evaluate(&mut self, _: &str) -> Result<Value> {
        Ok(Value::Null)
    }
    async fn screenshot(&mut self, _: &Path, _: bool) -> Result<()> {
        Ok(())
    }
    async fn save_page(&mut self, _: SaveFormat, _: &Path) -> Result<()> {
        Ok(())
    }
    async fn close(self) -> Result<()> {
        self.open.fetch_sub(1, Ordering::SeqCst);
        Ok(())
    }
}

fn scenario() -> Scenario {
    Scenario::from_json(r#"{
      "formatVersion": 1, "name": "t", "start": "go",
      "inputs": { "n": { "type": "number", "required": true } },
      "steps": [
        { "id": "go", "type": "browser.navigate", "params": { "url": "https://x.test/{{inputs.n}}" }, "next": "end" },
        { "id": "end", "type": "flow.end", "params": { "message": "job {{inputs.n}}" } }
      ]
    }"#).unwrap()
}

fn jobs(n: usize) -> Vec<Job> {
    (0..n)
        .map(|i| Job {
            index: i,
            inputs: BTreeMap::from([("n".into(), json!(i))]),
        })
        .collect()
}

fn options(concurrency: usize, profiles: &[&str], out: &Path) -> BatchOptions {
    BatchOptions {
        concurrency,
        out_root: out.to_path_buf(),
        profiles: profiles.iter().map(|s| s.to_string()).collect(),
        default_launch: LaunchOptions::default(),
        headless: None,
        slow_mo: Duration::ZERO,
        secrets: Default::default(),
        env: Default::default(),
        ..Default::default()
    }
}

#[tokio::test]
async fn runs_in_parallel_up_to_the_limit() {
    let tmp = tempfile::tempdir().unwrap();
    let fake = Fake::default();
    let mut seen = 0;
    let (results, summary) = run_batch(
        &fake,
        &scenario(),
        None,
        jobs(10),
        &options(4, &[], tmp.path()),
        |_| seen += 1,
    )
    .await;
    assert_eq!(seen, 10);
    assert_eq!(summary.ok, 10);
    assert_eq!(fake.peak.load(Ordering::SeqCst), 4);
    assert_eq!(fake.open.load(Ordering::SeqCst), 0, "every browser closed");
    assert_eq!(results[7].message.as_deref(), Some("job 7"));
    assert_eq!(results[7].out_dir, tmp.path().join("job-7"));
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let meta = results[7].out_dir.metadata().unwrap();
        assert_eq!(meta.permissions().mode() & 0o777, 0o700);
    }
}

#[tokio::test]
async fn shares_a_small_profile_pool_without_overlap() {
    let tmp = tempfile::tempdir().unwrap();
    let store = ProfileStore::new(tmp.path().join("profiles"));
    for id in ["p1", "p2"] {
        let p: Profile = serde_json::from_value(json!({ "id": id })).unwrap();
        store.create(&p).unwrap();
    }
    let fake = Fake::default();
    let (results, summary) = run_batch(
        &fake,
        &scenario(),
        Some(&store),
        jobs(6),
        &options(5, &["p1", "p2"], tmp.path()),
        |_| {},
    )
    .await;
    assert_eq!(summary.ok, 6, "{results:#?}");
    assert_eq!(fake.peak.load(Ordering::SeqCst), 2, "capped at pool size");
    assert!(results.iter().all(|r| r.profile.is_some()));
    let dirs = fake.launched_with.lock().unwrap();
    assert!(
        dirs.iter()
            .all(|d| d.as_ref().unwrap().ends_with("user-data"))
    );
    assert!(
        !tmp.path().join("profiles/p1/.lock").exists(),
        "lock released"
    );
}

#[tokio::test]
async fn missing_profile_fails_only_that_job() {
    let tmp = tempfile::tempdir().unwrap();
    let store = ProfileStore::new(tmp.path());
    let fake = Fake::default();
    let (results, summary) = run_batch(
        &fake,
        &scenario(),
        Some(&store),
        jobs(2),
        &options(1, &["ghost"], tmp.path()),
        |_| {},
    )
    .await;
    assert_eq!(summary.failed, 2);
    assert!(results[0].message.as_ref().unwrap().contains("not found"));
}

/// Fails for `n == "bad"`.
fn flaky() -> Scenario {
    Scenario::from_json(
        r#"{
      "formatVersion": 1, "name": "t", "start": "go",
      "steps": [
        { "id": "go", "type": "browser.navigate", "params": { "url": "https://x.test/{{n}}" }, "next": "check" },
        { "id": "check", "type": "flow.if", "params": { "condition": "n == 'bad'" }, "then": "fail", "else": "ok" },
        { "id": "fail", "type": "flow.end", "params": { "status": "error" } },
        { "id": "ok", "type": "flow.end", "params": { "status": "ok" } }
      ]
    }"#,
    )
    .unwrap()
}

fn rows(values: &[&str]) -> Vec<Job> {
    values
        .iter()
        .enumerate()
        .map(|(i, v)| Job {
            index: i,
            inputs: BTreeMap::from([("n".into(), json!(v))]),
        })
        .collect()
}

#[tokio::test]
async fn runs_until_enough_jobs_succeed() {
    let tmp = tempfile::tempdir().unwrap();
    let fake = Fake::default();
    let control = TaskControl::new("t", 2);
    let plan = TaskPlan {
        jobs: rows(&["good", "bad"]),
        until_ok: Some(5),
        max_attempts: None,
    };
    let (results, summary) = run_task(
        &fake,
        &flaky(),
        None,
        plan,
        &options(2, &[], tmp.path()),
        &control,
        |_| {},
    )
    .await;
    assert_eq!(summary.ok, 5, "{results:#?}");
    assert!(summary.failed >= 4);
    assert_eq!(control.stats().running, 0);
    // Job numbers keep counting while the rows repeat.
    assert!(results.iter().any(|r| r.index >= 8));

    // Every row failing: stops at max_attempts.
    let control = TaskControl::new("t", 3);
    let plan = TaskPlan {
        jobs: rows(&["bad"]),
        until_ok: Some(2),
        max_attempts: Some(7),
    };
    let (_, summary) = run_task(
        &fake,
        &flaky(),
        None,
        plan,
        &options(3, &[], tmp.path()),
        &control,
        |_| {},
    )
    .await;
    assert_eq!((summary.ok, summary.failed), (0, 7));
}

#[tokio::test]
async fn pause_resume_resize_and_stop() {
    let tmp = tempfile::tempdir().unwrap();
    let fake = Fake::default();
    let control = TaskControl::new("t", 1);
    let task = {
        let fake = fake.clone();
        let control = control.clone();
        let out = tmp.path().to_owned();
        tokio::spawn(async move {
            run_task(
                &fake,
                &scenario(),
                None,
                TaskPlan::once(jobs(40)),
                &options(1, &[], &out),
                &control,
                |_| {},
            )
            .await
        })
    };
    tokio::time::sleep(Duration::from_millis(70)).await;
    control.pause();
    tokio::time::sleep(Duration::from_millis(80)).await;
    let paused = control.stats();
    assert_eq!(paused.running, 0, "running jobs finish, no new ones start");
    tokio::time::sleep(Duration::from_millis(100)).await;
    assert_eq!(
        control.stats().started,
        paused.started,
        "nothing starts while paused"
    );
    assert!(paused.started < 40);

    control.set_threads(4);
    control.resume();
    tokio::time::sleep(Duration::from_millis(60)).await;
    assert_eq!(
        fake.peak.load(Ordering::SeqCst),
        4,
        "more threads take effect"
    );
    control.stop();
    let (results, summary) = task.await.unwrap();
    assert!(summary.jobs < 40, "stop ends the task early");
    assert_eq!(summary.jobs, results.len());
    assert_eq!(summary.failed, 0, "stopping lets running jobs finish");
    assert_eq!(fake.open.load(Ordering::SeqCst), 0);
}

/// At most `limit` browsers across all tasks.
struct Budget {
    limit: usize,
    used: Mutex<usize>,
}

impl Admission for Budget {
    fn try_admit(&self, _: &str, _: i64) -> bool {
        let mut u = self.used.lock().unwrap();
        if *u < self.limit {
            *u += 1;
            true
        } else {
            false
        }
    }
    fn release(&self, _: &str) {
        *self.used.lock().unwrap() -= 1;
    }
}

#[tokio::test]
async fn tasks_share_a_browser_budget() {
    let tmp = tempfile::tempdir().unwrap();
    let fake = Fake::default();
    let budget: Arc<dyn Admission> = Arc::new(Budget {
        limit: 3,
        used: Mutex::new(0),
    });
    let mut opts = options(4, &[], tmp.path());
    opts.admission = Some(budget);
    let a = TaskControl::new("a", 4);
    let b = TaskControl::new("b", 4);
    let s = scenario();
    let (ra, rb) = tokio::join!(
        run_task(&fake, &s, None, TaskPlan::once(jobs(8)), &opts, &a, |_| {}),
        run_task(&fake, &s, None, TaskPlan::once(jobs(8)), &opts, &b, |_| {}),
    );
    assert_eq!(ra.1.ok + rb.1.ok, 16);
    assert_eq!(fake.peak.load(Ordering::SeqCst), 3);
}

#[tokio::test]
async fn jobs_see_built_in_run_values() {
    let tmp = tempfile::tempdir().unwrap();
    let fake = Fake::default();
    let scenario = Scenario::from_json(
        r#"{
      "formatVersion": 1, "name": "builtins", "start": "a",
      "steps": [
        { "id": "a", "type": "data.set", "params": { "name": "who", "value": "{{run.id}}/{{run.job}}/{{run.attempt}}/{{run.scenario}}/{{run.step}}" }, "next": "b" },
        { "id": "b", "type": "data.set", "params": { "name": "day", "value": "{{today}}" }, "next": "end" },
        { "id": "end", "type": "flow.end" }
      ]
    }"#,
    )
    .unwrap();
    let control = TaskControl::new("run-7", 1);
    let plan = TaskPlan {
        jobs: rows(&["x"]),
        until_ok: Some(2),
        max_attempts: None,
    };
    let (results, _) = run_task(
        &fake,
        &scenario,
        None,
        plan,
        &options(1, &[], tmp.path()),
        &control,
        |_| {},
    )
    .await;
    let mut seen: Vec<String> = results
        .iter()
        .map(|r| {
            r.report.as_ref().unwrap().variables["who"]
                .as_str()
                .unwrap()
                .to_owned()
        })
        .collect();
    seen.sort();
    assert_eq!(seen, ["run-7/0/1/builtins/a", "run-7/1/2/builtins/a"]);
    let day = results[0].report.as_ref().unwrap().variables["day"]
        .as_str()
        .unwrap()
        .to_owned();
    assert_eq!(day.len(), 10, "{day}");
}
