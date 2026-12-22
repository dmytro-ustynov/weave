//! Runs one scenario as many jobs at once, as a task that can be paused,
//! resumed, stopped and resized while it runs.
//!
//! Each job gets its own browser process. When a profile pool is given, a
//! profile is used by at most one job at a time and goes back to the pool
//! when the job ends, so 3 profiles can serve 300 jobs.

use std::collections::{BTreeMap, VecDeque};
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, AtomicI64, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex, OnceLock};
use std::time::{Duration, Instant};

use futures::stream::{FuturesUnordered, StreamExt};
use serde::Serialize;
use serde_json::Value;
use tokio::sync::Notify;
use weave_browser::{BrowserDriver, ChromeDriver, DriverError, LaunchOptions};
use weave_exec::StepEvent;
use weave_exec::preview::Preview;
use weave_exec::{RunInfo, RunReport, RunStatus, Runner};
use weave_profiles::{Holder, LockContext, ProfileStore};
use weave_schema::Scenario;

/// Starts browsers. Swappable so the scheduler can be tested without Chrome.
#[allow(async_fn_in_trait)]
pub trait Launcher {
    type Driver: BrowserDriver;
    async fn launch(&self, opts: LaunchOptions) -> Result<Self::Driver, DriverError>;
}

/// Launches real Chrome or Chromium.
pub struct ChromeLauncher;

impl Launcher for ChromeLauncher {
    type Driver = ChromeDriver;
    async fn launch(&self, opts: LaunchOptions) -> Result<ChromeDriver, DriverError> {
        ChromeDriver::launch(opts).await
    }
}

/// One unit of work: the scenario with one set of inputs.
#[derive(Debug, Clone)]
pub struct Job {
    pub index: usize,
    pub inputs: BTreeMap<String, Value>,
}

/// Callback for every finished step: job index and the step's event.
pub type StepHook = Arc<dyn Fn(usize, &StepEvent) + Send + Sync>;

#[derive(Clone, Default)]
pub struct BatchOptions {
    /// Which process and caller to identify when a job holds a profile.
    pub lock_context: LockContext,
    /// Most jobs running at once. Capped at the profile pool size. A task's
    /// [`TaskControl`] can change it while running.
    pub concurrency: usize,
    /// Each job writes into `out_root/job-<index>/`.
    pub out_root: PathBuf,
    /// Profile ids to draw from. Empty: every job gets a fresh, throwaway browser.
    pub profiles: Vec<String>,
    /// Launch settings for jobs without a profile.
    pub default_launch: LaunchOptions,
    /// Force a window on or off, whatever the profile says.
    pub headless: Option<bool>,
    pub slow_mo: Duration,
    /// Values for `{{secret:name}}` in scenarios and profiles.
    pub secrets: Arc<weave_schema::Secrets>,
    /// Scenario folder for `flow.call`, `ext.exec` permission.
    pub env: weave_exec::RunEnv,
    /// Start no new job while the machine is this busy.
    pub limits: ResourceLimits,
    /// Called after every step of every job.
    pub on_step: Option<StepHook>,
    /// A budget shared with other tasks (the server's browser limit).
    pub admission: Option<Arc<dyn Admission>>,
}

/// A budget of browsers shared by several tasks. `try_admit` is asked
/// before each job starts; `release` is called when it ends.
pub trait Admission: Send + Sync {
    fn try_admit(&self, task: &str, priority: i64) -> bool;
    fn release(&self, task: &str);
}

#[derive(Debug, Clone, Serialize)]
pub struct JobResult {
    pub index: usize,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub profile: Option<String>,
    pub status: RunStatus,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub message: Option<String>,
    pub ms: u128,
    pub out_dir: PathBuf,
    /// Full run report; absent when the browser never started.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub report: Option<RunReport>,
}

#[derive(Debug, Clone, Default, Serialize, serde::Deserialize)]
pub struct BatchSummary {
    pub jobs: usize,
    pub ok: usize,
    pub failed: usize,
    pub ms: u128,
}

/// What to run: the job rows, and when to stop.
#[derive(Debug, Clone, Default)]
pub struct TaskPlan {
    /// Input rows. Without `until_ok` each row runs once.
    pub jobs: Vec<Job>,
    /// Keep starting jobs, cycling through the rows, until this many
    /// succeed.
    pub until_ok: Option<usize>,
    /// Most jobs started in total. With `until_ok` and no limit, ten
    /// attempts per wanted success.
    pub max_attempts: Option<usize>,
}

impl TaskPlan {
    pub fn once(jobs: Vec<Job>) -> Self {
        Self {
            jobs,
            ..Default::default()
        }
    }

    /// Most jobs that may start.
    pub fn attempts(&self) -> usize {
        match (self.until_ok, self.max_attempts) {
            (_, Some(m)) => m,
            (Some(n), None) => n.saturating_mul(10),
            (None, None) => self.jobs.len(),
        }
    }
}

/// Counters of a running task.
#[derive(Debug, Clone, Copy, Default, Serialize, serde::Deserialize, PartialEq, Eq)]
pub struct TaskStats {
    pub started: usize,
    pub running: usize,
    pub ok: usize,
    pub failed: usize,
}

/// Live handle on a task: change threads, pause, resume, stop, and read
/// counters and previews while it runs.
pub struct TaskControl {
    id: String,
    threads: AtomicUsize,
    priority: AtomicI64,
    paused: AtomicBool,
    stopping: AtomicBool,
    wake: Notify,
    stats: Mutex<TaskStats>,
    previews: Mutex<BTreeMap<usize, Arc<Preview>>>,
}

impl std::fmt::Debug for TaskControl {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("TaskControl")
            .field("id", &self.id)
            .field("threads", &self.threads())
            .field("paused", &self.is_paused())
            .field("stats", &self.stats())
            .finish()
    }
}

impl TaskControl {
    pub fn new(id: impl Into<String>, threads: usize) -> Arc<Self> {
        Arc::new(Self {
            id: id.into(),
            threads: AtomicUsize::new(threads.max(1)),
            priority: AtomicI64::new(0),
            paused: AtomicBool::new(false),
            stopping: AtomicBool::new(false),
            wake: Notify::new(),
            stats: Mutex::new(TaskStats::default()),
            previews: Mutex::new(BTreeMap::new()),
        })
    }

    pub fn id(&self) -> &str {
        &self.id
    }

    pub fn threads(&self) -> usize {
        self.threads.load(Ordering::Relaxed)
    }

    /// Change the number of browsers at once. Fewer threads take effect as
    /// running jobs end; none is interrupted.
    pub fn set_threads(&self, n: usize) {
        self.threads.store(n.max(1), Ordering::Relaxed);
        self.wake.notify_one();
    }

    pub fn priority(&self) -> i64 {
        self.priority.load(Ordering::Relaxed)
    }

    /// Higher goes first when tasks wait for the shared browser budget.
    pub fn set_priority(&self, p: i64) {
        self.priority.store(p, Ordering::Relaxed);
        self.wake.notify_one();
    }

    /// Start no new jobs; running ones finish.
    pub fn pause(&self) {
        self.paused.store(true, Ordering::Relaxed);
        self.wake.notify_one();
    }

    pub fn resume(&self) {
        self.paused.store(false, Ordering::Relaxed);
        self.wake.notify_one();
    }

    pub fn is_paused(&self) -> bool {
        self.paused.load(Ordering::Relaxed)
    }

    /// Start no new jobs and end the task when the running ones finish.
    pub fn stop(&self) {
        self.stopping.store(true, Ordering::Relaxed);
        self.wake.notify_one();
    }

    pub fn is_stopping(&self) -> bool {
        self.stopping.load(Ordering::Relaxed)
    }

    /// Wake the dispatcher (the shared budget freed a browser).
    pub fn nudge(&self) {
        self.wake.notify_one();
    }

    pub fn stats(&self) -> TaskStats {
        *self.stats.lock().unwrap()
    }

    /// Preview slots of the running jobs, by job index.
    pub fn previews(&self) -> BTreeMap<usize, Arc<Preview>> {
        self.previews.lock().unwrap().clone()
    }
}

/// Free memory and CPU thresholds for starting jobs.
#[derive(Debug, Clone, Copy, Default, Serialize, serde::Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct ResourceLimits {
    /// Start a job only with at least this much free memory.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub min_free_mem_mb: Option<u64>,
    /// Start a job only while total CPU use is below this.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub max_cpu_percent: Option<f32>,
}

impl ResourceLimits {
    pub fn is_set(&self) -> bool {
        self.min_free_mem_mb.is_some() || self.max_cpu_percent.is_some()
    }
}

/// Machine load right now.
#[derive(Debug, Clone, Copy, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Load {
    pub free_mem_mb: u64,
    pub total_mem_mb: u64,
    pub cpu_percent: f32,
}

/// Memory and CPU readings, refreshed at most once a second. `None` where
/// the system cannot be read.
pub fn machine_load() -> Option<Load> {
    type Sys = Mutex<(Option<sysinfo::System>, Option<Instant>)>;
    static SYS: OnceLock<Sys> = OnceLock::new();
    let sys = SYS.get_or_init(|| Mutex::new((Some(sysinfo::System::new()), None)));
    let mut g = sys.lock().unwrap();
    let stale = g.1.is_none_or(|t| t.elapsed() >= Duration::from_secs(1));
    let (system, at) = &mut *g;
    let system = system.as_mut()?;
    if stale {
        system.refresh_memory();
        system.refresh_cpu_usage();
        *at = Some(Instant::now());
    }
    Some(Load {
        free_mem_mb: system.available_memory() / (1024 * 1024),
        total_mem_mb: system.total_memory() / (1024 * 1024),
        cpu_percent: system.global_cpu_usage(),
    })
}

fn resources_ok(limits: &ResourceLimits) -> bool {
    if !limits.is_set() {
        return true;
    }
    let Some(load) = machine_load() else {
        return true;
    };
    limits.min_free_mem_mb.is_none_or(|m| load.free_mem_mb >= m)
        && limits.max_cpu_percent.is_none_or(|c| load.cpu_percent <= c)
}

/// Run every job once, calling `on_done` as each one finishes (in finish order).
pub async fn run_batch<L: Launcher>(
    launcher: &L,
    scenario: &Scenario,
    store: Option<&ProfileStore>,
    jobs: Vec<Job>,
    opts: &BatchOptions,
    on_done: impl FnMut(&JobResult),
) -> (Vec<JobResult>, BatchSummary) {
    let control = TaskControl::new("batch", opts.concurrency);
    run_task(
        launcher,
        scenario,
        store,
        TaskPlan::once(jobs),
        opts,
        &control,
        on_done,
    )
    .await
}

/// Run a task: start jobs while threads, the machine and the shared budget
/// allow; obey pause, resume, stop and thread changes from `control`.
pub async fn run_task<L: Launcher>(
    launcher: &L,
    scenario: &Scenario,
    store: Option<&ProfileStore>,
    plan: TaskPlan,
    opts: &BatchOptions,
    control: &TaskControl,
    mut on_done: impl FnMut(&JobResult),
) -> (Vec<JobResult>, BatchSummary) {
    let started = Instant::now();
    let pool: Mutex<VecDeque<String>> = Mutex::new(opts.profiles.iter().cloned().collect());
    let attempts = plan.attempts();
    let rows = plan.jobs.len().max(1);
    let mut running = FuturesUnordered::new();
    let mut results = Vec::new();
    loop {
        // Start what we may.
        let mut waiting = false;
        loop {
            let st = control.stats();
            if control.is_stopping() || control.is_paused() || st.started >= attempts {
                break;
            }
            if plan.until_ok.is_some_and(|n| st.ok + st.running >= n) {
                break;
            }
            if plan.jobs.is_empty() {
                break;
            }
            let mut limit = control.threads();
            if !opts.profiles.is_empty() {
                limit = limit.min(opts.profiles.len());
            }
            if st.running >= limit {
                break;
            }
            if !resources_ok(&opts.limits) {
                waiting = true;
                break;
            }
            if let Some(a) = &opts.admission
                && !a.try_admit(control.id(), control.priority())
            {
                waiting = true;
                break;
            }
            let row = &plan.jobs[st.started % rows];
            let job = Job {
                index: if plan.until_ok.is_some() {
                    st.started
                } else {
                    row.index
                },
                inputs: row.inputs.clone(),
            };
            let attempt = {
                let mut s = control.stats.lock().unwrap();
                s.started += 1;
                s.running += 1;
                s.started
            };
            running.push(run_job(
                launcher,
                scenario,
                store,
                &pool,
                opts,
                control,
                (job, attempt),
            ));
        }
        if running.is_empty() {
            let st = control.stats();
            let more = !control.is_stopping()
                && !plan.jobs.is_empty()
                && st.started < attempts
                && plan.until_ok.is_none_or(|n| st.ok < n);
            if !more {
                break;
            }
        }
        tokio::select! {
            Some(r) = running.next(), if !running.is_empty() => {
                if let Some(a) = &opts.admission {
                    a.release(control.id());
                }
                {
                    let mut s = control.stats.lock().unwrap();
                    s.running -= 1;
                    if r.status == RunStatus::Ok { s.ok += 1 } else { s.failed += 1 }
                }
                on_done(&r);
                results.push(r);
            }
            _ = control.wake.notified() => {}
            _ = tokio::time::sleep(Duration::from_millis(500)), if waiting || control.is_paused() => {}
        }
    }
    results.sort_by_key(|r| r.index);
    let ok = results.iter().filter(|r| r.status == RunStatus::Ok).count();
    let summary = BatchSummary {
        jobs: results.len(),
        ok,
        failed: results.len() - ok,
        ms: started.elapsed().as_millis(),
    };
    (results, summary)
}

async fn run_job<L: Launcher>(
    launcher: &L,
    scenario: &Scenario,
    store: Option<&ProfileStore>,
    pool: &Mutex<VecDeque<String>>,
    opts: &BatchOptions,
    control: &TaskControl,
    // The job, and how many jobs the task had started with it (from 1).
    (job, attempt): (Job, usize),
) -> JobResult {
    let started = Instant::now();
    let out_dir = opts.out_root.join(format!("job-{}", job.index));
    // The thread cap keeps jobs at or below the pool size.
    let profile_id = pool.lock().unwrap().pop_front();
    let preview = Arc::new(Preview::default());
    control
        .previews
        .lock()
        .unwrap()
        .insert(job.index, preview.clone());

    let outcome = execute(
        launcher,
        scenario,
        store,
        opts,
        &job,
        preview,
        RunInfo {
            id: control.id().to_string(),
            job: job.index,
            attempt,
            profile: profile_id.clone(),
        },
    )
    .await;

    control.previews.lock().unwrap().remove(&job.index);
    if let Some(id) = &profile_id {
        pool.lock().unwrap().push_back(id.clone());
    }
    let (status, message, report) = match outcome {
        Ok(report) => (report.status, report.message.clone(), Some(report)),
        Err(e) => (RunStatus::Error, Some(e), None),
    };
    JobResult {
        index: job.index,
        profile: profile_id,
        status,
        message,
        ms: started.elapsed().as_millis(),
        out_dir,
        report,
    }
}

async fn execute<L: Launcher>(
    launcher: &L,
    scenario: &Scenario,
    store: Option<&ProfileStore>,
    opts: &BatchOptions,
    job: &Job,
    preview: Arc<Preview>,
    info: RunInfo,
) -> Result<RunReport, String> {
    let profile = info.profile.clone();
    let profile_id = profile.as_deref();
    let out_dir = opts.out_root.join(format!("job-{}", job.index));
    weave_schema::private_fs::create_dir_all(&out_dir).map_err(|e| e.to_string())?;
    let (mut launch, _lock) = match (profile_id, store) {
        (Some(id), Some(store)) => {
            let lock = store
                .lock_for(
                    id,
                    opts.lock_context,
                    Holder::Run,
                    &info.id,
                    Some(&scenario.name),
                )
                .map_err(|e| e.to_string())?;
            let profile = store.load(id).map_err(|e| e.to_string())?;
            let launch = store.launch_options(&profile).map_err(|e| e.to_string())?;
            (launch, Some(lock))
        }
        (Some(id), None) => return Err(format!("profile '{id}' given but no profile store")),
        (None, _) => (opts.default_launch.clone(), None),
    };
    if let Some(h) = opts.headless {
        launch.headless = h;
    }
    weave_profiles::apply_secrets(&mut launch, &opts.secrets).map_err(|e| e.to_string())?;
    let mut driver = launcher.launch(launch).await.map_err(|e| e.to_string())?;
    let mut runner = Runner::new(scenario, &mut driver, job.inputs.clone()).with_run_info(info);
    runner.out_dir = out_dir;
    runner.slow_mo = opts.slow_mo;
    runner.secrets = opts.secrets.clone();
    runner.env = opts.env.clone();
    runner.preview = Some(preview);
    if let Some(hook) = opts.on_step.clone() {
        let index = job.index;
        runner.on_step = Some(Arc::new(move |e: &StepEvent| hook(index, e)));
    }
    let report = runner.run().await;
    if let Err(e) = driver.close().await {
        tracing::warn!(job = job.index, "closing browser: {e}");
    }
    Ok(report)
}
