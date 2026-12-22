//! The service layer shared by REST, MCP and (later) the desktop app.

use std::collections::{BTreeMap, HashMap};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use weave_browser::{BrowserDriver, ChromeDriver, LaunchOptions, Target};
use weave_exec::{Next, RunStatus, Runner, StepEvent};
use weave_profiles::{Holder, LockContext, Process, ProfileLock, ProfileStore};
use weave_sched::{
    BatchOptions, BatchSummary, ChromeLauncher, Job, JobResult, ResourceLimits, TaskControl,
    TaskPlan, TaskStats, run_task,
};
use weave_schema::{Issue, Profile, Scenario, Secrets, Severity, Step, validate};

use crate::schedule::{SCHEDULE_EXT, Schedule, ScheduleInfo, ScheduleState};

const SNAPSHOT_JS: &str = include_str!("snapshot.js");
const SCENARIO_EXT: &str = ".scenario.json";

#[derive(Debug, thiserror::Error)]
pub enum AppError {
    #[error("{0} not found")]
    NotFound(String),
    #[error("invalid request: {0}")]
    BadRequest(String),
    #[error("{0}")]
    Conflict(String),
    #[error("scenario has errors")]
    Invalid(Vec<Issue>),
    #[error(transparent)]
    Profile(#[from] weave_profiles::ProfileError),
    #[error("{0}")]
    Internal(String),
}

impl From<std::io::Error> for AppError {
    fn from(e: std::io::Error) -> Self {
        AppError::Internal(e.to_string())
    }
}

pub type Result<T> = std::result::Result<T, AppError>;

#[derive(Debug, Clone)]
pub struct AppConfig {
    /// Folder with `*.scenario.json` files.
    pub scenarios_dir: PathBuf,
    pub profiles_dir: PathBuf,
    /// Runs write to `out_dir/<run id>/`, sessions to `out_dir/<session id>/`.
    pub out_dir: PathBuf,
    /// Browser options for runs and sessions without a profile.
    pub default_launch: LaunchOptions,
    /// JSON file with secrets (`{{secret:name}}`); read on every use.
    pub secrets_path: Option<PathBuf>,
    /// Folder with `*.schedule.json` files.
    pub schedules_dir: PathBuf,
    /// Let scenarios run programs with `ext.exec`.
    pub allow_exec: bool,
    pub allow_host_files: bool,
    pub settings_path: Option<PathBuf>,
    /// Pinned browser builds; default `browsers` next to the profiles folder.
    pub browsers_dir: Option<PathBuf>,
    /// Where the editor keeps open tabs and unsaved drafts.
    pub ui_state_path: Option<PathBuf>,
    /// Folder for scenario data (CSV results, input lists) that the editor
    /// can browse and edit next to the scenarios and run output.
    pub data_dir: Option<PathBuf>,
    /// Most browsers open at once across all runs; `None` for no limit.
    pub max_browsers: Option<usize>,
    /// API keys for REST and MCP (`api-keys.json`); `None` keeps none.
    pub api_keys_path: Option<PathBuf>,
}

/// The folders the editor's file browser can open.
#[derive(
    Debug, Clone, Copy, PartialEq, Eq, Deserialize, Serialize, Default, schemars::JsonSchema,
)]
#[serde(rename_all = "lowercase")]
pub enum FileRoot {
    #[default]
    Scenarios,
    Data,
    Out,
}

/// One entry of a folder listing.
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct FileEntry {
    pub name: String,
    /// Path relative to the root, with `/` separators.
    pub path: String,
    pub dir: bool,
    pub size: u64,
    /// Last change, milliseconds since 1970.
    pub modified: Option<u64>,
}

/// Everything the editor's scenario tree shows under one scenario.
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ScenarioOverview {
    pub name: String,
    pub title: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub description: Option<String>,
    pub steps: usize,
    /// Folder of the scenario inside the scenarios folder ("" at the top).
    pub folder: String,
    pub scripts: Vec<ScriptRef>,
    pub calls: Vec<CallRef>,
    pub inputs: Vec<InputInfo>,
    pub outputs: Vec<OutputInfo>,
    /// Other files in the scenario's own folder (not for top-level scenarios).
    pub files: Vec<FileEntry>,
    pub runs: Vec<RunBrief>,
    pub schedules: Vec<ScheduleBrief>,
}

/// A script file used by `file` in one or more steps.
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ScriptRef {
    /// As written in the step.
    pub file: String,
    /// Where it was found, relative to the scenarios folder.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub path: Option<String>,
    pub exists: bool,
    /// Lives outside the scenario's own folder (e.g. a shared `lib/`).
    pub shared: bool,
    pub steps: Vec<String>,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct CallRef {
    pub scenario: String,
    pub exists: bool,
    pub steps: Vec<String>,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct InputInfo {
    pub name: String,
    pub kind: String,
    pub required: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub default: Option<Value>,
}

/// A declared output file, with its template filled in from input defaults.
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct OutputInfo {
    pub template: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub path: Option<String>,
    /// Set when the file is inside a folder the editor can open.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub root: Option<FileRoot>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub rel: Option<String>,
    pub exists: bool,
    pub size: u64,
    /// Data rows (lines after the header) for CSV files.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub rows: Option<usize>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub note: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct RunBrief {
    pub id: String,
    pub scenario: String,
    pub state: RunState,
    pub started_at: u64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub summary: Option<BatchSummary>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub schedule: Option<String>,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ScheduleBrief {
    pub name: String,
    pub enabled: bool,
    pub when: String,
}

/// Biggest file the editor will open (20 MB).
pub const MAX_PREVIEW_BYTES: u64 = 20 * 1024 * 1024;
/// Most entries one folder listing returns.
const MAX_LISTING: usize = 5000;

impl AppConfig {
    pub fn profile_store(&self) -> ProfileStore {
        let store = ProfileStore::new(&self.profiles_dir);
        match &self.browsers_dir {
            Some(d) => store.with_browsers_dir(d),
            None => store,
        }
    }
}

/// What the desktop app lets the UI do to its window.
pub struct DesktopHooks {
    /// Close the app (after the UI has asked about unsaved work).
    pub quit: Box<dyn Fn() + Send + Sync>,
}

/// File types the editor may add to the scenarios folder.
const SCENARIO_FILE_EXTS: &[&str] = &["json", "js", "csv", "txt", "md"];

/// A browser download started from the API or the app.
#[derive(Debug, Clone, Default, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct InstallState {
    pub requested: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub version: Option<String>,
    pub done_bytes: u64,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub total_bytes: Option<u64>,
    pub finished: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub error: Option<String>,
}

/// Installed builds and downloads, for the browsers screen.
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct BrowsersView {
    pub dir: PathBuf,
    pub platform: String,
    pub installed: Vec<weave_browser::install::Installed>,
    pub installs: Vec<InstallState>,
}

/// Cheap to clone; all clones share state.
#[derive(Clone)]
pub struct App {
    inner: Arc<Inner>,
    // Per handle, so HTTP, MCP and the scheduler can share the same engine.
    pub(crate) lock_context: LockContext,
}

struct Inner {
    cfg: AppConfig,
    keys: Arc<crate::auth::KeyStore>,
    store: ProfileStore,
    runs: Mutex<BTreeMap<String, RunRecord>>,
    sessions: Mutex<HashMap<String, Arc<tokio::sync::Mutex<LiveSession>>>>,
    schedule_states: Mutex<HashMap<String, ScheduleState>>,
    /// Browser downloads in progress or finished, by requested version.
    installs: Mutex<BTreeMap<String, InstallState>>,
    desktop: std::sync::OnceLock<DesktopHooks>,
    ui_ready: std::sync::atomic::AtomicBool,
    quit_confirmed: std::sync::atomic::AtomicBool,
    scheduler_started: std::sync::atomic::AtomicBool,
    seq: AtomicU64,
    budget: Arc<crate::tasks::Budget>,
    history: crate::tasks::History,
    /// Run and step events for `/events` (SSE).
    events: tokio::sync::broadcast::Sender<Value>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum RunState {
    Running,
    Finished,
    Cancelled,
}

/// What a client sees about a run.
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct RunRecord {
    pub id: String,
    pub scenario: String,
    pub state: RunState,
    pub started_at: u64,
    pub jobs_total: usize,
    pub jobs_done: usize,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub summary: Option<BatchSummary>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub results: Vec<JobResult>,
    pub out_dir: PathBuf,
    /// The schedule that started this run, if any.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub schedule: Option<String>,
    /// Browsers at once; can change while running.
    pub threads: usize,
    /// Higher runs get free browsers first when `maxBrowsers` is reached.
    pub priority: i64,
    /// No new jobs start; running ones finish.
    pub paused: bool,
    /// Stop asked: no new jobs; the run ends when running ones finish.
    pub stopping: bool,
    /// Jobs started, running, succeeded and failed so far.
    pub stats: TaskStats,
    /// Keep starting jobs until this many succeed.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub until_ok: Option<usize>,
    /// Most jobs started in total.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub max_attempts: Option<usize>,
    #[serde(skip_serializing_if = "is_default")]
    pub limits: ResourceLimits,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub finished_at: Option<u64>,
    #[serde(skip)]
    abort: Option<tokio::task::AbortHandle>,
    #[serde(skip)]
    control: Option<Arc<TaskControl>>,
}

fn is_default<T: Default + PartialEq>(v: &T) -> bool {
    *v == T::default()
}

impl RunRecord {
    /// With live counters from the running task.
    fn live(&self) -> RunRecord {
        let mut r = self.clone();
        if let Some(c) = &self.control {
            r.stats = c.stats();
            r.threads = c.threads();
            r.priority = c.priority();
            r.paused = c.is_paused();
            r.stopping = c.is_stopping();
            r.jobs_done = r.stats.ok + r.stats.failed;
        }
        r
    }
}

/// Changes to a running run.
#[derive(Debug, Clone, Default, Deserialize, Serialize, schemars::JsonSchema)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct RunUpdate {
    /// Browsers at once.
    #[serde(default)]
    pub threads: Option<usize>,
    /// Higher goes first when browsers are limited.
    #[serde(default)]
    pub priority: Option<i64>,
}

/// Request to start a run. Either `scenario` (a file name in the scenarios
/// folder) or `scenarioJson` (an inline scenario) must be set.
#[derive(Debug, Clone, Default, Deserialize, Serialize, schemars::JsonSchema)]
#[serde(rename_all = "camelCase")]
pub struct RunRequest {
    /// Scenario name in the scenarios folder, without `.scenario.json`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub scenario: Option<String>,
    /// A whole scenario object, for one-off runs.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub scenario_json: Option<Value>,
    /// Inputs shared by every job.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub inputs: BTreeMap<String, Value>,
    /// One entry per job; each is merged over `inputs`. Empty means one job.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub jobs: Vec<BTreeMap<String, Value>>,
    /// Profile ids to share between jobs.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub profiles: Vec<String>,
    /// Use every profile with this tag.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub tag: Option<String>,
    /// Browsers at once (default 4).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub concurrency: Option<usize>,
    /// Show browser windows.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub headed: bool,
    /// POST the result here when the run ends: a URL, or
    /// `{"url": ..., "onlyFailed": true, "headers": {...}, "signingSecret": ...}`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub webhook: Option<crate::webhook::WebhookSpec>,
    /// Keep starting jobs, cycling through `jobs`, until this many succeed.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub until_ok: Option<usize>,
    /// Most jobs started in total (default with `untilOk`: 10 per success).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub max_attempts: Option<usize>,
    /// Higher runs get free browsers first when `maxBrowsers` is reached.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub priority: Option<i64>,
    /// Start a job only with this much free memory (MB).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub min_free_mem_mb: Option<u64>,
    /// Start a job only while total CPU use is below this (percent).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub max_cpu_percent: Option<f32>,
}

/// A browser kept open between calls, driven one step at a time.
pub struct LiveSession {
    pub id: String,
    driver: Option<ChromeDriver>,
    vars: BTreeMap<String, Value>,
    out_dir: PathBuf,
    profile_lock: Option<ProfileLock>,
    login: Option<String>,
    /// Set when the session is a step debugger for a scenario.
    debug: Option<DebugState>,
}

struct DebugState {
    name: Option<String>,
    scenario: Scenario,
    inputs: BTreeMap<String, Value>,
    /// Next step to run; `None` once finished.
    current: Option<String>,
    events: Vec<StepEvent>,
    status: RunStatus,
    message: Option<String>,
    /// Where running loops are, kept between continues.
    memory: weave_exec::FlowMemory,
}

/// Start a step-by-step run. Same scenario fields as [`RunRequest`].
#[derive(Debug, Clone, Default, Deserialize, Serialize, schemars::JsonSchema)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct DebugRequest {
    /// Saved scenario name. With scenarioJson, use its folder for the edited graph.
    #[serde(default)]
    pub scenario: Option<String>,
    #[serde(default)]
    pub scenario_json: Option<Value>,
    #[serde(default)]
    pub inputs: BTreeMap<String, Value>,
    #[serde(default)]
    pub profile: Option<String>,
    /// Show the browser (default true: you usually want to watch).
    #[serde(default)]
    pub headed: Option<bool>,
}

/// Options for each debugger command. (No `deny_unknown_fields`: MCP
/// flattens this into its argument struct.)
#[derive(Debug, Clone, Default, Deserialize, Serialize, schemars::JsonSchema)]
#[serde(rename_all = "camelCase")]
pub struct DebugControl {
    /// Replace the scenario before running (edits made while paused).
    #[serde(default)]
    pub scenario_json: Option<Value>,
    /// `continue` stops before any of these steps.
    #[serde(default)]
    pub breakpoints: Vec<String>,
    /// `goto`: the step to run next.
    #[serde(default)]
    pub step: Option<String>,
}

/// What the debugger shows after each command.
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct DebugView {
    pub id: String,
    pub scenario: String,
    /// `paused` (waiting at `current`) or `finished`.
    pub state: &'static str,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub current: Option<String>,
    pub status: RunStatus,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub message: Option<String>,
    pub events: Vec<StepEvent>,
    pub variables: BTreeMap<String, Value>,
}

#[derive(Debug, Clone, Default, Deserialize, Serialize, schemars::JsonSchema)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct SessionRequest {
    /// Run under this profile (cookies, fingerprint, proxy).
    #[serde(default)]
    pub profile: Option<String>,
    /// Show the browser window.
    #[serde(default)]
    pub headed: bool,
    /// Open this URL right away.
    #[serde(default)]
    pub url: Option<String>,
}

#[derive(Debug, Clone, Serialize)]
pub struct StepResult {
    pub ok: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub error: Option<String>,
    pub variables: BTreeMap<String, Value>,
    /// What the page looks like after the step.
    pub snapshot: Value,
}

fn now() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0)
}

fn check_name(name: &str) -> Result<()> {
    let ok = !name.is_empty()
        && name
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_' || c == '.');
    if ok && !name.starts_with('.') {
        Ok(())
    } else {
        Err(AppError::BadRequest(format!(
            "bad name '{name}': use letters, digits, '-', '_', '.'"
        )))
    }
}

/// Scenario names may have folders: `shop/login`. Each part follows
/// [`check_name`].
fn check_scenario_name(name: &str) -> Result<()> {
    let parts: Vec<_> = name.split('/').collect();
    if parts.len() > 5 {
        return Err(AppError::BadRequest(format!(
            "'{name}': folders nest too deep"
        )));
    }
    parts.into_iter().try_for_each(check_name)
}

/// Every `*.scenario.json` under `dir`, as (`folder/name`, path), up to 5
/// levels deep. Hidden folders are skipped.
fn collect_scenarios(dir: &Path, prefix: &str, depth: usize, out: &mut Vec<(String, PathBuf)>) {
    let Ok(entries) = std::fs::read_dir(dir) else {
        return;
    };
    for entry in entries.flatten() {
        let file = entry.file_name().to_string_lossy().into_owned();
        if file.starts_with('.') || entry.path().is_symlink() {
            continue;
        }
        let path = entry.path();
        if path.is_dir() {
            if depth < 4 {
                collect_scenarios(&path, &format!("{prefix}{file}/"), depth + 1, out);
            }
        } else if let Some(name) = file.strip_suffix(SCENARIO_EXT) {
            out.push((format!("{prefix}{name}"), path));
        }
    }
}

/// Errors only; warnings are fine to run.
fn errors_of(s: &Scenario) -> Vec<Issue> {
    validate(s)
        .into_iter()
        .filter(|i| i.severity == Severity::Error)
        .collect()
}

impl App {
    pub fn new_desktop(cfg: AppConfig) -> Self {
        let mut app = Self::new(cfg);
        app.lock_context = LockContext {
            process: Process::Desktop,
            client: "desktop",
        };
        app
    }

    pub fn new(cfg: AppConfig) -> Self {
        let store = cfg.profile_store();
        let budget = Arc::new(crate::tasks::Budget::new(cfg.max_browsers));
        let history = crate::tasks::History::new(cfg.out_dir.join(".weave").join("history.db"));
        let keys = Arc::new(crate::auth::KeyStore::new(cfg.api_keys_path.clone()));
        Self {
            lock_context: LockContext {
                process: Process::Server,
                client: "REST",
            },
            inner: Arc::new(Inner {
                keys,
                cfg,
                store,
                runs: Mutex::new(BTreeMap::new()),
                sessions: Mutex::new(HashMap::new()),
                schedule_states: Mutex::new(HashMap::new()),
                installs: Mutex::new(BTreeMap::new()),
                desktop: std::sync::OnceLock::new(),
                ui_ready: Default::default(),
                quit_confirmed: Default::default(),
                scheduler_started: Default::default(),
                seq: AtomicU64::new(1),
                budget,
                history,
                events: tokio::sync::broadcast::channel(1024).0,
            }),
        }
    }

    /// What runs may reach besides the browser.
    pub fn run_env(&self) -> weave_exec::RunEnv {
        self.run_env_for(None)
    }

    /// Run settings for a saved scenario (its folder holds its scripts).
    fn run_env_for(&self, scenario: Option<&str>) -> weave_exec::RunEnv {
        let dir = &self.inner.cfg.scenarios_dir;
        weave_exec::RunEnv {
            scenarios_dir: Some(dir.clone()),
            scenario_dir: scenario.and_then(|n| dir.join(n).parent().map(PathBuf::from)),
            data_dir: self.inner.cfg.data_dir.clone(),
            allowed_folders: crate::settings::Settings::grants(
                self.inner.cfg.settings_path.as_deref(),
            ),
            allow_host_files: self.inner.cfg.allow_host_files,
            allow_exec: self.inner.cfg.allow_exec,
        }
    }

    /// API keys for REST and MCP.
    pub fn keys(&self) -> Arc<crate::auth::KeyStore> {
        self.inner.keys.clone()
    }

    pub fn config(&self) -> &AppConfig {
        &self.inner.cfg
    }

    fn new_id(&self, prefix: &str) -> String {
        format!(
            "{prefix}-{}-{}",
            now(),
            self.inner.seq.fetch_add(1, Ordering::Relaxed)
        )
    }

    fn scenario_path(&self, name: &str) -> Result<PathBuf> {
        check_scenario_name(name)?;
        let root = &self.inner.cfg.scenarios_dir;
        let path = root.join(format!("{name}{SCENARIO_EXT}"));
        weave_exec::files::within(root, &path).map_err(AppError::BadRequest)?;
        Ok(path)
    }

    // ---- scenarios -------------------------------------------------------

    pub fn list_scenarios(&self) -> Result<Vec<Value>> {
        let mut out = Vec::new();
        let mut files = Vec::new();
        collect_scenarios(&self.inner.cfg.scenarios_dir, "", 0, &mut files);
        for (name, path) in files {
            let name = name.as_str();
            let summary = match std::fs::read_to_string(&path).map(|t| Scenario::from_json(&t)) {
                Ok(Ok(s)) => serde_json::json!({
                    "name": name, "title": s.name, "description": s.description,
                    "steps": s.steps.len(), "inputs": s.inputs.keys().collect::<Vec<_>>(),
                }),
                _ => serde_json::json!({ "name": name, "error": "could not parse" }),
            };
            out.push(summary);
        }
        out.sort_by(|a, b| a["name"].as_str().cmp(&b["name"].as_str()));
        Ok(out)
    }

    pub fn get_scenario(&self, name: &str) -> Result<Scenario> {
        let path = self.scenario_path(name)?;
        let text = std::fs::read_to_string(&path)
            .map_err(|_| AppError::NotFound(format!("scenario '{name}'")))?;
        Scenario::from_json(&text).map_err(|e| AppError::BadRequest(e.to_string()))
    }

    /// Validate and save. Returns warnings. Refuses scenarios with errors.
    pub fn put_scenario(&self, name: &str, json: Value) -> Result<Vec<Issue>> {
        let scenario = self.parse_scenario(json)?;
        let issues = validate(&scenario);
        if issues.iter().any(|i| i.severity == Severity::Error) {
            return Err(AppError::Invalid(issues));
        }
        let path = self.scenario_path(name)?;
        if let Some(dir) = path.parent() {
            weave_schema::private_fs::create_dir_all(dir)?;
        }
        weave_schema::private_fs::write(&path, scenario.to_json() + "\n")?;
        Ok(issues)
    }

    pub fn delete_scenario(&self, name: &str) -> Result<()> {
        let path = self.scenario_path(name)?;
        std::fs::remove_file(&path).map_err(|_| AppError::NotFound(format!("scenario '{name}'")))
    }

    pub fn parse_scenario(&self, json: Value) -> Result<Scenario> {
        let text = serde_json::to_string(&json).expect("value serialises");
        Scenario::from_json(&text).map_err(|e| AppError::BadRequest(e.to_string()))
    }

    pub fn validate_json(&self, json: Value) -> Result<Vec<Issue>> {
        Ok(validate(&self.parse_scenario(json)?))
    }

    // ---- profiles --------------------------------------------------------

    pub fn list_profiles(&self) -> Result<Vec<Profile>> {
        Ok(self.inner.store.list()?)
    }

    pub async fn clean_profile(
        &self,
        id: &str,
        spec: weave_schema::profile::CleanSpec,
        grant: &crate::auth::Grant,
    ) -> Result<weave_profiles::CleanReport> {
        use crate::auth::Scope;
        use weave_schema::profile::CleanCategory::{Cache, History};
        let standard = |c: &_| matches!(c, Cache | History);
        if spec.categories.iter().any(standard) && !grant.allows(Scope::Write) {
            return Err(weave_profiles::ProfileError::WriteDenied.into());
        }
        if (spec.override_keep_sites || spec.categories.iter().any(|c| !standard(c)))
            && !grant.allows(Scope::ProfileAdmin)
        {
            return Err(weave_profiles::ProfileError::CleanDenied.into());
        }
        let secrets = self.secrets()?;
        Ok(self
            .inner
            .store
            .clean(id, spec, self.lock_context, secrets)
            .await?)
    }

    pub async fn inspect_profile(&self, id: &str) -> Result<weave_profiles::ProfileReport> {
        Ok(self.inner.store.inspect(id, self.lock_context).await?)
    }

    pub fn get_profile(&self, id: &str) -> Result<Profile> {
        Ok(self.inner.store.load(id)?)
    }

    pub fn create_profile(&self, profile: Profile) -> Result<Profile> {
        Ok(self.inner.store.create(&profile)?)
    }

    pub(crate) fn create_profile_for(
        &self,
        profile: &Profile,
        grant: &crate::auth::Grant,
    ) -> Result<Profile> {
        Ok(self
            .inner
            .store
            .create_with_access(profile, grant.allows(crate::auth::Scope::ProfileAdmin))?)
    }

    pub(crate) fn edit_profile_for(
        &self,
        id: &str,
        patch: Value,
        grant: &crate::auth::Grant,
        mut options: weave_profiles::EditOptions,
    ) -> Result<Value> {
        use crate::auth::Scope;
        options.profile_admin = grant.allows(Scope::ProfileAdmin);
        let write = grant.allows(Scope::Write);
        if !write {
            // A standalone profileAdmin grant is limited to the three protected
            // settings. In particular it may not reset an entire afterRun block.
            let protected_only = patch.as_object().is_some_and(|p| p.len() == 1)
                && patch
                    .get("data")
                    .and_then(Value::as_object)
                    .is_some_and(|data| {
                        !data.is_empty()
                            && data.iter().all(|(key, value)| match key.as_str() {
                                "keepSites" => true,
                                "afterRun" => value.as_object().is_some_and(|rules| {
                                    rules
                                        .keys()
                                        .all(|k| matches!(k.as_str(), "cookies" | "storage"))
                                }),
                                _ => false,
                            })
                    });
            if !options.profile_admin || !protected_only {
                return Err(weave_profiles::ProfileError::WriteDenied.into());
            }
        }
        let saved = self.update_profile(id, patch, options)?;
        if write || grant.allows(Scope::Read) {
            Ok(serde_json::json!(saved))
        } else {
            Ok(serde_json::json!({"id": id, "data": saved.data}))
        }
    }

    pub fn update_profile(
        &self,
        id: &str,
        patch: Value,
        options: weave_profiles::EditOptions,
    ) -> Result<Profile> {
        Ok(self
            .inner
            .store
            .update(id, patch, self.lock_context, options)?)
    }

    pub fn set_site_isolation(&self, id: &str, enabled: bool) -> Result<Profile> {
        Ok(self
            .inner
            .store
            .set_site_isolation(id, enabled, self.lock_context)?)
    }

    pub fn fingerprint_presets(&self) -> Vec<weave_schema::FingerprintPreset> {
        weave_schema::builtin_presets()
    }

    // ---- desktop app and editor state ----------------------------------------

    /// Called once by the desktop app.
    pub fn set_desktop(&self, hooks: DesktopHooks) {
        let _ = self.inner.desktop.set(hooks);
    }

    pub fn is_desktop(&self) -> bool {
        self.inner.desktop.get().is_some()
    }

    /// The UI has its close handler in place, so closing can wait for it.
    pub fn ui_ready(&self) -> bool {
        self.inner.ui_ready.load(Ordering::SeqCst)
    }

    pub fn set_ui_ready(&self) {
        self.inner.ui_ready.store(true, Ordering::SeqCst);
    }

    /// The user agreed to close (or nothing was unsaved).
    pub fn quit_confirmed(&self) -> bool {
        self.inner.quit_confirmed.load(Ordering::SeqCst)
    }

    pub fn quit(&self) -> Result<()> {
        let hooks = self
            .inner
            .desktop
            .get()
            .ok_or_else(|| AppError::BadRequest("only the desktop app can quit".into()))?;
        self.inner.quit_confirmed.store(true, Ordering::SeqCst);
        (hooks.quit)();
        Ok(())
    }

    /// Show the scenarios folder (or a file or folder in it) in Finder,
    /// Explorer or the Linux file manager. Desktop app only.
    pub fn reveal(&self, root: FileRoot, rel: Option<&str>) -> Result<()> {
        if !self.is_desktop() {
            return Err(AppError::BadRequest(
                "only the desktop app can open folders".into(),
            ));
        }
        let target = self.resolve_file(root, rel.unwrap_or(""))?;
        if !target.exists() {
            weave_schema::private_fs::create_dir_all(&target)?;
        }
        let mut cmd = if cfg!(target_os = "macos") {
            let mut c = std::process::Command::new("open");
            if target.is_file() {
                c.arg("-R");
            }
            c
        } else if cfg!(windows) {
            let mut c = std::process::Command::new("explorer");
            if target.is_file() {
                // Explorer wants `/select,<path>` as one argument.
                let mut arg = std::ffi::OsString::from("/select,");
                arg.push(&target);
                c.arg(arg);
                c.spawn().map_err(|e| {
                    AppError::Internal(format!("opening {}: {e}", target.display()))
                })?;
                return Ok(());
            }
            c
        } else {
            std::process::Command::new("xdg-open")
        };
        cmd.arg(&target)
            .spawn()
            .map_err(|e| AppError::Internal(format!("opening {}: {e}", target.display())))?;
        Ok(())
    }

    /// Open tabs and drafts saved by the editor.
    pub fn ui_state(&self) -> Result<Value> {
        let Some(path) = &self.inner.cfg.ui_state_path else {
            return Ok(Value::Null);
        };
        match std::fs::read_to_string(path) {
            Ok(text) => Ok(serde_json::from_str(&text).unwrap_or(Value::Null)),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(Value::Null),
            Err(e) => Err(e.into()),
        }
    }

    pub fn put_ui_state(&self, state: &Value) -> Result<()> {
        let path = self
            .inner
            .cfg
            .ui_state_path
            .as_ref()
            .ok_or_else(|| AppError::BadRequest("no place to keep editor state".into()))?;
        if let Some(dir) = path.parent() {
            weave_schema::private_fs::create_dir_all(dir)?;
        }
        let tmp = path.with_extension("json.tmp");
        weave_schema::private_fs::write(
            &tmp,
            serde_json::to_vec_pretty(state).expect("serialises"),
        )?;
        #[cfg(unix)]
        std::fs::set_permissions(
            &tmp,
            weave_schema::private_fs::replacement_permissions(path)?,
        )?;
        std::fs::rename(&tmp, path)?;
        Ok(())
    }

    /// Add a file to the scenarios folder (importing a scenario folder with
    /// its scripts). `rel` is like `censor-net/extract.js`.
    pub fn put_scenario_file(&self, rel: &str, bytes: &[u8], overwrite: bool) -> Result<PathBuf> {
        check_scenario_name(rel)?;
        let ext = rel.rsplit('.').next().unwrap_or("");
        if !rel.contains('.') || !SCENARIO_FILE_EXTS.contains(&ext) {
            return Err(AppError::BadRequest(format!(
                "'{rel}': only {} files can go in the scenarios folder",
                SCENARIO_FILE_EXTS.join(", ")
            )));
        }
        let path = self.resolve_file(FileRoot::Scenarios, rel)?;
        if path.exists() && !overwrite {
            return Err(AppError::Conflict(format!("{rel} already exists")));
        }
        if let Some(dir) = path.parent() {
            weave_schema::private_fs::create_dir_all(dir)?;
        }
        weave_schema::private_fs::write(&path, bytes)?;
        Ok(path)
    }

    // ---- scenario overview -------------------------------------------------

    /// Scripts, called scenarios, inputs, outputs, runs and schedules of one
    /// scenario, for the editor's scenario tree.
    pub fn scenario_overview(&self, name: &str) -> Result<ScenarioOverview> {
        let scenario = self.get_scenario(name)?;
        let root = &self.inner.cfg.scenarios_dir;
        let folder = name
            .rsplit_once('/')
            .map(|(f, _)| f.to_owned())
            .unwrap_or_default();
        let own_dir = root.join(&folder);

        // Scripts used through `file`, and scenarios called with flow.call.
        let mut scripts: Vec<ScriptRef> = Vec::new();
        let mut calls: Vec<CallRef> = Vec::new();
        for step in &scenario.steps {
            if let Some(file) = step.params.get("file").and_then(Value::as_str) {
                if let Some(s) = scripts.iter_mut().find(|s| s.file == file) {
                    s.steps.push(step.id.clone());
                    continue;
                }
                let found = if file.contains("{{") || file.starts_with('/') || file.contains("..") {
                    None
                } else {
                    let path = own_dir.join(file);
                    (weave_exec::files::within(&own_dir, &path).is_ok() && path.is_file())
                        .then_some(path)
                };
                let path = found.as_ref().and_then(|p| {
                    p.strip_prefix(root)
                        .ok()
                        .map(|r| r.to_string_lossy().replace('\\', "/"))
                });
                scripts.push(ScriptRef {
                    file: file.to_owned(),
                    exists: found.is_some(),
                    shared: found.as_ref().is_some_and(|p| {
                        if folder.is_empty() {
                            p.parent() != Some(root.as_path())
                        } else {
                            !p.starts_with(&own_dir)
                        }
                    }),
                    path,
                    steps: vec![step.id.clone()],
                });
            }
            if step.kind == "flow.call"
                && let Some(callee) = step.params.get("scenario").and_then(Value::as_str)
            {
                if let Some(c) = calls.iter_mut().find(|c| c.scenario == callee) {
                    c.steps.push(step.id.clone());
                } else {
                    calls.push(CallRef {
                        scenario: callee.to_owned(),
                        exists: self.scenario_path(callee).is_ok_and(|p| p.is_file()),
                        steps: vec![step.id.clone()],
                    });
                }
            }
        }

        let inputs = scenario
            .inputs
            .iter()
            .map(|(k, spec)| InputInfo {
                name: k.clone(),
                kind: serde_json::to_value(spec.kind)
                    .ok()
                    .and_then(|v| v.as_str().map(str::to_owned))
                    .unwrap_or_default(),
                required: spec.required,
                default: spec.default.clone(),
            })
            .collect();

        let env = self.run_env_for(Some(name));
        let outputs = scenario
            .outputs
            .iter()
            .map(|t| self.output_info(&scenario, t, &env))
            .collect();

        // Other files in the scenario's own folder.
        let used: Vec<&str> = scripts.iter().filter_map(|s| s.path.as_deref()).collect();
        let files = if folder.is_empty() {
            Vec::new()
        } else {
            self.list_files(FileRoot::Scenarios, &folder)?
                .into_iter()
                .filter(|f| !f.name.ends_with(SCENARIO_EXT) && !used.contains(&f.path.as_str()))
                .collect()
        };

        // Runs: the ones in memory plus records left in the output folder.
        let mut runs: Vec<RunBrief> = self
            .inner
            .runs
            .lock()
            .unwrap()
            .values()
            .filter(|r| r.scenario == name)
            .map(|r| RunBrief {
                id: r.id.clone(),
                scenario: r.scenario.clone(),
                state: r.state,
                started_at: r.started_at,
                summary: r.summary.clone(),
                schedule: r.schedule.clone(),
            })
            .collect();
        if let Ok(entries) = std::fs::read_dir(&self.inner.cfg.out_dir) {
            for e in entries.flatten() {
                let id = e.file_name().to_string_lossy().into_owned();
                if !id.starts_with("run-") || runs.iter().any(|r| r.id == id) {
                    continue;
                }
                let Ok(text) = std::fs::read_to_string(e.path().join("run.json")) else {
                    continue;
                };
                if let Ok(brief) = serde_json::from_str::<RunBrief>(&text)
                    && brief.scenario == name
                {
                    runs.push(brief);
                }
            }
        }
        runs.sort_by_key(|r| std::cmp::Reverse((r.started_at, r.id.clone())));
        runs.truncate(10);

        let schedules = self
            .list_schedules()?
            .into_iter()
            .filter_map(|info| {
                let s = info.schedule?;
                (s.run.scenario.as_deref() == Some(name)).then(|| ScheduleBrief {
                    name: info.name,
                    enabled: s.enabled,
                    when: match (&s.cron, s.every_minutes) {
                        (Some(c), _) => format!("cron {c}"),
                        (None, Some(m)) => format!("every {m} min"),
                        _ => String::new(),
                    },
                })
            })
            .collect();

        Ok(ScenarioOverview {
            name: name.to_owned(),
            title: scenario.name.clone(),
            description: scenario.description.clone(),
            steps: scenario.steps.len(),
            folder,
            scripts,
            calls,
            inputs,
            outputs,
            files,
            runs,
            schedules,
        })
    }

    fn output_info(
        &self,
        scenario: &Scenario,
        template: &str,
        env: &weave_exec::RunEnv,
    ) -> OutputInfo {
        let mut info = OutputInfo {
            template: template.to_owned(),
            path: None,
            root: None,
            rel: None,
            exists: false,
            size: 0,
            rows: None,
            note: None,
        };
        let defaults: BTreeMap<String, Value> = scenario
            .inputs
            .iter()
            .filter_map(|(k, s)| s.default.clone().map(|v| (k.clone(), v)))
            .collect();
        let scope = weave_exec::expr::Scope {
            inputs: &defaults,
            vars: &scenario.variables,
            builtins: None,
            secrets: None,
        };
        let rendered = match weave_exec::expr::render(template, &scope) {
            Ok(r) => r,
            Err(e) => {
                info.note = Some(format!("depends on run inputs ({e})"));
                return info;
            }
        };
        let path = weave_schema::paths::expand_tilde(&rendered);
        if !path.is_absolute() {
            info.note = Some("saved inside each run's output folder".into());
            info.path = Some(rendered);
            return info;
        }
        info.path = Some(path.to_string_lossy().into_owned());
        let path = match env.resolve_file(&self.inner.cfg.out_dir, &rendered) {
            Ok(path) => path,
            Err(e) => {
                info.note = Some(e);
                return info;
            }
        };
        for root in [FileRoot::Data, FileRoot::Scenarios, FileRoot::Out] {
            let Ok(base) = self.root_dir(root) else {
                continue;
            };
            let base = base.canonicalize().unwrap_or(base);
            let probe = path.canonicalize().unwrap_or_else(|_| path.clone());
            if let Ok(rel) = probe.strip_prefix(&base) {
                info.root = Some(root);
                info.rel = Some(rel.to_string_lossy().replace('\\', "/"));
                break;
            }
        }
        if let Ok(meta) = std::fs::metadata(&path) {
            info.exists = meta.is_file();
            info.size = meta.len();
            let is_csv = path
                .extension()
                .is_some_and(|e| e.eq_ignore_ascii_case("csv"));
            if info.exists && is_csv && meta.len() <= MAX_PREVIEW_BYTES {
                info.rows = csv::ReaderBuilder::new()
                    .flexible(true)
                    .from_path(&path)
                    .ok()
                    .map(|mut r| r.records().count());
            }
        }
        if info.root.is_none() {
            info.note = Some("outside the Weave folders; open it from Finder".into());
        }
        info
    }

    // ---- file browser ------------------------------------------------------

    fn root_dir(&self, root: FileRoot) -> Result<PathBuf> {
        let cfg = &self.inner.cfg;
        match root {
            FileRoot::Scenarios => Ok(cfg.scenarios_dir.clone()),
            FileRoot::Out => Ok(cfg.out_dir.clone()),
            FileRoot::Data => cfg
                .data_dir
                .clone()
                .ok_or_else(|| AppError::BadRequest("no data folder is configured".into())),
        }
    }

    /// Resolve `rel` inside a root, refusing `..`, hidden parts and links
    /// that lead outside it.
    fn resolve_file(&self, root: FileRoot, rel: &str) -> Result<PathBuf> {
        let base = self.root_dir(root)?;
        let rel = rel.trim_matches('/');
        let mut path = base.clone();
        if !rel.is_empty() {
            for part in rel.split('/') {
                if part.is_empty()
                    || part == "."
                    || part == ".."
                    || part.starts_with('.')
                    || part.contains('\\')
                    || part.contains('\0')
                    // `C:` would restart the path on Windows; `a:b` is an
                    // NTFS stream.
                    || (cfg!(windows) && part.contains(':'))
                {
                    return Err(AppError::BadRequest(format!("bad path '{rel}'")));
                }
                path.push(part);
            }
        }
        weave_exec::files::within(&base, &path).map_err(AppError::BadRequest)?;
        Ok(path)
    }

    /// The folders and files directly inside `rel` (folders first).
    pub fn list_files(&self, root: FileRoot, rel: &str) -> Result<Vec<FileEntry>> {
        let dir = self.resolve_file(root, rel)?;
        let prefix = match rel.trim_matches('/') {
            "" => String::new(),
            r => format!("{r}/"),
        };
        let entries = match std::fs::read_dir(&dir) {
            Ok(e) => e,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(Vec::new()),
            Err(e) => return Err(e.into()),
        };
        let mut out: Vec<FileEntry> = entries
            .flatten()
            .filter_map(|e| {
                let name = e.file_name().to_string_lossy().into_owned();
                if name.starts_with('.') {
                    return None;
                }
                let meta = e.metadata().ok()?;
                Some(FileEntry {
                    path: format!("{prefix}{name}"),
                    name,
                    dir: meta.is_dir(),
                    size: if meta.is_dir() { 0 } else { meta.len() },
                    modified: meta
                        .modified()
                        .ok()
                        .and_then(|t| t.duration_since(UNIX_EPOCH).ok())
                        .map(|d| d.as_millis() as u64),
                })
            })
            .take(MAX_LISTING)
            .collect();
        out.sort_by(|a, b| {
            b.dir
                .cmp(&a.dir)
                .then_with(|| a.name.to_lowercase().cmp(&b.name.to_lowercase()))
        });
        Ok(out)
    }

    /// The bytes of one file, up to [`MAX_PREVIEW_BYTES`].
    pub fn read_file(&self, root: FileRoot, rel: &str) -> Result<Vec<u8>> {
        let path = self.resolve_file(root, rel)?;
        let meta = std::fs::metadata(&path).map_err(|_| AppError::NotFound(rel.to_owned()))?;
        if !meta.is_file() {
            return Err(AppError::BadRequest(format!("'{rel}' is not a file")));
        }
        if meta.len() > MAX_PREVIEW_BYTES {
            return Err(AppError::BadRequest(format!(
                "'{rel}' is {} MB, too big to open here",
                meta.len() / 1024 / 1024
            )));
        }
        Ok(std::fs::read(&path)?)
    }

    /// Write a text file into the scenarios or data folder. Run output is
    /// read-only.
    pub fn write_file(
        &self,
        root: FileRoot,
        rel: &str,
        bytes: &[u8],
        overwrite: bool,
    ) -> Result<PathBuf> {
        match root {
            FileRoot::Scenarios => self.put_scenario_file(rel, bytes, overwrite),
            FileRoot::Out => Err(AppError::BadRequest("run output is read-only".into())),
            FileRoot::Data => {
                let ext = rel.rsplit('.').next().unwrap_or("");
                if !rel.contains('.') || !SCENARIO_FILE_EXTS.contains(&ext) {
                    return Err(AppError::BadRequest(format!(
                        "'{rel}': only {} files can be saved here",
                        SCENARIO_FILE_EXTS.join(", ")
                    )));
                }
                let path = self.resolve_file(root, rel)?;
                if path.exists() && !overwrite {
                    return Err(AppError::Conflict(format!("{rel} already exists")));
                }
                if let Some(dir) = path.parent() {
                    weave_schema::private_fs::create_dir_all(dir)?;
                }
                weave_schema::private_fs::write(&path, bytes)?;
                Ok(path)
            }
        }
    }

    // ---- pinned browser builds ----------------------------------------------

    pub fn browsers(&self) -> BrowsersView {
        let dir = self.inner.store.browsers_dir().to_path_buf();
        BrowsersView {
            installed: weave_browser::install::list(&dir),
            platform: weave_browser::install::platform().to_owned(),
            installs: self
                .inner
                .installs
                .lock()
                .unwrap()
                .values()
                .cloned()
                .collect(),
            dir,
        }
    }

    /// Start downloading a build; progress shows in [`browsers`](Self::browsers).
    pub fn install_browser(&self, requested: &str) -> Result<InstallState> {
        let requested = requested.trim().to_owned();
        if requested.is_empty() {
            return Err(AppError::BadRequest("give a version".into()));
        }
        {
            let mut installs = self.inner.installs.lock().unwrap();
            if let Some(s) = installs.get(&requested).filter(|s| !s.finished) {
                return Ok(s.clone());
            }
            installs.insert(
                requested.clone(),
                InstallState {
                    requested: requested.clone(),
                    ..Default::default()
                },
            );
        }
        let app = self.clone();
        let dir = self.inner.store.browsers_dir().to_path_buf();
        let key = requested.clone();
        tokio::spawn(async move {
            let progress_app = app.clone();
            let progress_key = key.clone();
            let res = weave_browser::install::install(&dir, &key, move |done, total| {
                if let Some(s) = progress_app
                    .inner
                    .installs
                    .lock()
                    .unwrap()
                    .get_mut(&progress_key)
                {
                    s.done_bytes = done;
                    s.total_bytes = total;
                }
            })
            .await;
            if let Some(s) = app.inner.installs.lock().unwrap().get_mut(&key) {
                s.finished = true;
                match res {
                    Ok(b) => s.version = Some(b.version),
                    Err(e) => s.error = Some(e.to_string()),
                }
            }
        });
        Ok(self.inner.installs.lock().unwrap()[&requested].clone())
    }

    /// Wait for a download started with [`install_browser`](Self::install_browser).
    pub async fn wait_install(&self, requested: &str) -> Result<InstallState> {
        loop {
            let s = self
                .inner
                .installs
                .lock()
                .unwrap()
                .get(requested.trim())
                .cloned();
            match s {
                Some(s) if s.finished => return Ok(s),
                Some(_) => tokio::time::sleep(Duration::from_millis(500)).await,
                None => return Err(AppError::NotFound(format!("download '{requested}'"))),
            }
        }
    }

    pub fn remove_browser(&self, version: &str) -> Result<()> {
        let dir = self.inner.store.browsers_dir();
        match weave_browser::install::remove(dir, version) {
            Ok(true) => Ok(()),
            Ok(false) => Err(AppError::NotFound(format!("browser {version}"))),
            Err(e) => Err(AppError::BadRequest(e.to_string())),
        }
    }

    // ---- secrets -----------------------------------------------------------

    /// Secrets as they are on disk now (plus `WEAVE_SECRET_*` variables).
    pub fn secrets(&self) -> Result<Arc<Secrets>> {
        match &self.inner.cfg.secrets_path {
            Some(p) => Secrets::load(p)
                .map(Arc::new)
                .map_err(|e| AppError::Internal(e.to_string())),
            None => Ok(Arc::new(Secrets::default())),
        }
    }

    /// Secret names only; values never leave the engine.
    pub fn secret_names(&self) -> Result<Vec<String>> {
        Ok(self.secrets()?.names())
    }

    pub fn set_secret(&self, name: &str, value: &str) -> Result<()> {
        check_name(name)?;
        let path = self.secrets_path()?;
        let mut s = Secrets::load(path).map_err(|e| AppError::Internal(e.to_string()))?;
        s.set(name, value);
        s.save(path).map_err(|e| AppError::Internal(e.to_string()))
    }

    pub fn delete_secret(&self, name: &str) -> Result<()> {
        let path = self.secrets_path()?;
        let mut s = Secrets::load(path).map_err(|e| AppError::Internal(e.to_string()))?;
        if !s.remove(name) {
            return Err(AppError::NotFound(format!("secret '{name}'")));
        }
        s.save(path).map_err(|e| AppError::Internal(e.to_string()))
    }

    fn secrets_path(&self) -> Result<&Path> {
        self.inner
            .cfg
            .secrets_path
            .as_deref()
            .ok_or_else(|| AppError::BadRequest("no secrets file configured".into()))
    }

    // ---- schedules -----------------------------------------------------------

    fn schedule_path(&self, name: &str) -> Result<PathBuf> {
        check_name(name)?;
        let root = &self.inner.cfg.schedules_dir;
        let path = root.join(format!("{name}{SCHEDULE_EXT}"));
        weave_exec::files::within(root, &path).map_err(AppError::BadRequest)?;
        Ok(path)
    }

    /// Every schedule file with its live state, sorted by name.
    pub fn list_schedules(&self) -> Result<Vec<ScheduleInfo>> {
        let mut out = Vec::new();
        let entries = match std::fs::read_dir(&self.inner.cfg.schedules_dir) {
            Ok(e) => e,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(out),
            Err(e) => return Err(e.into()),
        };
        for entry in entries {
            let file = entry?.file_name().to_string_lossy().into_owned();
            let Some(name) = file.strip_suffix(SCHEDULE_EXT) else {
                continue;
            };
            let (schedule, error) = match self.get_schedule(name) {
                Ok(s) => (Some(s), None),
                Err(e) => (None, Some(e.to_string())),
            };
            out.push(ScheduleInfo {
                name: name.to_owned(),
                schedule,
                error,
                state: self.schedule_state(name),
            });
        }
        out.sort_by(|a, b| a.name.cmp(&b.name));
        Ok(out)
    }

    pub fn get_schedule(&self, name: &str) -> Result<Schedule> {
        let path = self.schedule_path(name)?;
        let text = std::fs::read_to_string(&path).map_err(|e| match e.kind() {
            std::io::ErrorKind::NotFound => AppError::NotFound(format!("schedule '{name}'")),
            _ => e.into(),
        })?;
        let s: Schedule = serde_json::from_str(&text)
            .map_err(|e| AppError::BadRequest(format!("schedule '{name}': {e}")))?;
        s.check()
            .map_err(|e| AppError::BadRequest(format!("schedule '{name}': {e}")))?;
        Ok(s)
    }

    /// Validate and save; returns the next start times.
    pub fn put_schedule(&self, name: &str, json: Value) -> Result<Vec<String>> {
        let s: Schedule =
            serde_json::from_value(json).map_err(|e| AppError::BadRequest(e.to_string()))?;
        s.check().map_err(AppError::BadRequest)?;
        if let Some(sc) = &s.run.scenario {
            self.get_scenario(sc)?;
        }
        let path = self.schedule_path(name)?;
        weave_schema::private_fs::create_dir_all(&self.inner.cfg.schedules_dir)?;
        let text = serde_json::to_string_pretty(&s).expect("serialises");
        weave_schema::private_fs::write(path, text + "\n")?;
        // Plan afresh with the new timing.
        self.inner.schedule_states.lock().unwrap().remove(name);
        Ok(s.preview(3)
            .unwrap_or_default()
            .iter()
            .map(|t| t.to_rfc3339())
            .collect())
    }

    pub fn delete_schedule(&self, name: &str) -> Result<()> {
        let path = self.schedule_path(name)?;
        std::fs::remove_file(&path).map_err(|e| match e.kind() {
            std::io::ErrorKind::NotFound => AppError::NotFound(format!("schedule '{name}'")),
            _ => e.into(),
        })?;
        self.inner.schedule_states.lock().unwrap().remove(name);
        Ok(())
    }

    /// Start a schedule's run now (also what the timer calls).
    pub fn run_schedule(&self, name: &str) -> Result<RunRecord> {
        let s = self.get_schedule(name)?;
        let mut req = s.run.clone();
        if let Some(csv) = &s.jobs_csv {
            if let Some(name) = &req.scenario {
                self.scenario_path(name)?;
            }
            let env = self.run_env_for(req.scenario.as_deref());
            let path = env
                .resolve_file(&self.inner.cfg.schedules_dir, csv)
                .map_err(AppError::BadRequest)?;
            req.jobs = crate::schedule::read_csv(&path)?;
        }
        let res = self.start_run_from(req, Some(name.to_owned()));
        self.set_schedule_state(name, |st| match &res {
            Ok(r) => {
                st.last_run = Some(chrono::Local::now());
                st.last_run_id = Some(r.id.clone());
                st.last_error = None;
                st.runs += 1;
            }
            Err(e) => st.last_error = Some(e.to_string()),
        });
        res
    }

    pub fn schedule_state(&self, name: &str) -> ScheduleState {
        self.inner
            .schedule_states
            .lock()
            .unwrap()
            .get(name)
            .cloned()
            .unwrap_or_default()
    }

    pub(crate) fn set_schedule_state(&self, name: &str, f: impl FnOnce(&mut ScheduleState)) {
        let mut map = self.inner.schedule_states.lock().unwrap();
        f(map.entry(name.to_owned()).or_default());
    }

    /// Start the background scheduler once (the server and desktop app do).
    pub fn start_scheduler(&self) {
        if !self
            .inner
            .scheduler_started
            .swap(true, std::sync::atomic::Ordering::SeqCst)
        {
            tokio::spawn(crate::schedule::run_loop(self.clone()));
        }
    }

    // ---- runs ------------------------------------------------------------

    /// Start a run in the background and return its id at once.
    pub fn start_run(&self, req: RunRequest) -> Result<RunRecord> {
        self.start_run_from(req, None)
    }

    fn start_run_from(&self, req: RunRequest, schedule: Option<String>) -> Result<RunRecord> {
        let (label, scenario) = match (&req.scenario, &req.scenario_json) {
            (Some(name), None) => (name.clone(), self.get_scenario(name)?),
            (None, Some(json)) => ("inline".to_owned(), self.parse_scenario(json.clone())?),
            _ => {
                return Err(AppError::BadRequest(
                    "set exactly one of scenario or scenarioJson".into(),
                ));
            }
        };
        let errors = errors_of(&scenario);
        if !errors.is_empty() {
            return Err(AppError::Invalid(errors));
        }
        let mut profiles = req.profiles.clone();
        if let Some(tag) = &req.tag {
            profiles.extend(self.inner.store.with_tag(tag)?.into_iter().map(|p| p.id));
            if profiles.is_empty() {
                return Err(AppError::BadRequest(format!("no profiles tagged '{tag}'")));
            }
        }
        for id in &profiles {
            self.inner.store.load(id)?;
        }
        let rows = if req.jobs.is_empty() {
            vec![BTreeMap::new()]
        } else {
            req.jobs.clone()
        };
        let jobs: Vec<Job> = rows
            .into_iter()
            .enumerate()
            .map(|(index, row)| {
                let mut inputs = req.inputs.clone();
                inputs.extend(row);
                Job { index, inputs }
            })
            .collect();

        let id = self.new_id("run");
        let out_dir = self.inner.cfg.out_dir.join(&id);
        weave_schema::private_fs::create_dir_all(&out_dir)?;
        let threads = req.concurrency.unwrap_or(4).max(1);
        let limits = ResourceLimits {
            min_free_mem_mb: req.min_free_mem_mb,
            max_cpu_percent: req.max_cpu_percent,
        };
        let control = TaskControl::new(id.clone(), threads);
        control.set_priority(req.priority.unwrap_or(0));
        let events = self.inner.events.clone();
        let step_run = id.clone();
        let on_step: weave_sched::StepHook = Arc::new(move |job, e: &StepEvent| {
            if events.receiver_count() > 0 {
                let _ =
                    events.send(json!({ "type": "step", "run": step_run, "job": job, "event": e }));
            }
        });
        let opts = BatchOptions {
            lock_context: self.lock_context,
            concurrency: threads,
            out_root: out_dir.clone(),
            profiles,
            default_launch: self.inner.cfg.default_launch.clone(),
            headless: req.headed.then_some(false),
            slow_mo: Duration::ZERO,
            secrets: self.secrets()?,
            env: self.run_env_for(req.scenario.as_deref()),
            limits,
            on_step: Some(on_step),
            admission: Some(self.inner.budget.clone()),
        };
        let plan = TaskPlan {
            jobs,
            until_ok: req.until_ok,
            max_attempts: req.max_attempts,
        };
        let record = RunRecord {
            id: id.clone(),
            scenario: label,
            state: RunState::Running,
            started_at: now(),
            jobs_total: req.until_ok.unwrap_or(plan.jobs.len()),
            jobs_done: 0,
            summary: None,
            results: Vec::new(),
            out_dir,
            schedule,
            threads,
            priority: req.priority.unwrap_or(0),
            paused: false,
            stopping: false,
            stats: TaskStats::default(),
            until_ok: req.until_ok,
            max_attempts: req.max_attempts,
            limits,
            finished_at: None,
            abort: None,
            control: Some(control.clone()),
        };
        self.emit_run(&record);
        self.inner.runs.lock().unwrap().insert(id.clone(), record);

        let app = self.clone();
        let run_id = id.clone();
        let webhook = req.webhook.clone();
        let secrets = opts.secrets.clone();
        let handle = tokio::spawn(async move {
            let store = app.inner.cfg.profile_store();
            let progress_app = app.clone();
            let progress_id = run_id.clone();
            let (results, summary) = run_task(
                &ChromeLauncher,
                &scenario,
                Some(&store),
                plan,
                &opts,
                &control,
                move |_| {
                    if let Ok(rec) = progress_app.get_run(&progress_id) {
                        progress_app.emit_run(&rec);
                    }
                },
            )
            .await;
            let failed = summary.failed > 0;
            let finished = {
                let mut runs = app.inner.runs.lock().unwrap();
                runs.get_mut(&run_id).map(|r| {
                    let mut live = r.live();
                    live.state = RunState::Finished;
                    live.summary = Some(summary);
                    live.results = results;
                    live.finished_at = Some(now());
                    live.control = None;
                    live.abort = None;
                    *r = live;
                    r.clone()
                })
            };
            if let Some(rec) = &finished {
                app.emit_run(rec);
                app.inner
                    .history
                    .save(&serde_json::to_value(rec).expect("serialises"))
                    .await;
            }
            if let Some(rec) = &finished {
                // A small record next to the output, so the editor can list
                // past runs of a scenario after a restart.
                let brief = RunBrief {
                    id: rec.id.clone(),
                    scenario: rec.scenario.clone(),
                    state: rec.state,
                    started_at: rec.started_at,
                    summary: rec.summary.clone(),
                    schedule: rec.schedule.clone(),
                };
                let _ = weave_schema::private_fs::write(
                    rec.out_dir.join("run.json"),
                    serde_json::to_vec_pretty(&brief).expect("serialises"),
                );
            }
            if let (Some(hook), Some(rec)) = (&webhook, finished) {
                crate::webhook::send(hook, &secrets, failed, &webhook_payload(&rec, failed)).await;
            }
        });
        let mut runs = self.inner.runs.lock().unwrap();
        let rec = runs.get_mut(&id).expect("just inserted");
        if rec.state == RunState::Running {
            rec.abort = Some(handle.abort_handle());
        }
        Ok(rec.clone())
    }

    /// A run of this process (running or finished since it started).
    pub fn get_run(&self, id: &str) -> Result<RunRecord> {
        self.inner
            .runs
            .lock()
            .unwrap()
            .get(id)
            .map(RunRecord::live)
            .ok_or_else(|| AppError::NotFound(format!("run '{id}'")))
    }

    /// A run of this process, or an earlier one from the run history.
    pub async fn find_run(&self, id: &str) -> Result<Value> {
        if let Ok(r) = self.get_run(id) {
            return Ok(serde_json::to_value(r).expect("serialises"));
        }
        self.inner
            .history
            .get(id)
            .await
            .ok_or_else(|| AppError::NotFound(format!("run '{id}'")))
    }

    /// Runs without per-job results, newest first: this process's runs, then
    /// earlier ones from the run history.
    pub async fn list_runs(&self, scenario: Option<&str>, limit: usize) -> Vec<Value> {
        let mut live: Vec<RunRecord> = self
            .inner
            .runs
            .lock()
            .unwrap()
            .values()
            .filter(|r| scenario.is_none_or(|s| r.scenario == s))
            .map(|r| RunRecord {
                results: Vec::new(),
                ..r.live()
            })
            .collect();
        live.sort_by(|a, b| b.started_at.cmp(&a.started_at).then(b.id.cmp(&a.id)));
        let ids: std::collections::HashSet<String> = live.iter().map(|r| r.id.clone()).collect();
        let mut out: Vec<Value> = live
            .into_iter()
            .map(|r| serde_json::to_value(r).expect("serialises"))
            .collect();
        for past in self.inner.history.list(scenario, limit).await {
            if !past["id"].as_str().is_some_and(|id| ids.contains(id)) {
                out.push(past);
            }
        }
        out.sort_by(|a, b| {
            b["startedAt"]
                .as_u64()
                .cmp(&a["startedAt"].as_u64())
                .then_with(|| b["id"].as_str().cmp(&a["id"].as_str()))
        });
        out.truncate(limit);
        out
    }

    /// Stop at once: running browsers are closed mid-job.
    pub fn cancel_run(&self, id: &str) -> Result<RunRecord> {
        let rec = {
            let mut runs = self.inner.runs.lock().unwrap();
            let rec = runs
                .get_mut(id)
                .ok_or_else(|| AppError::NotFound(format!("run '{id}'")))?;
            if rec.state == RunState::Running {
                if let Some(h) = rec.abort.take() {
                    h.abort();
                }
                let mut live = rec.live();
                live.state = RunState::Cancelled;
                live.finished_at = Some(now());
                live.control = None;
                *rec = live;
            }
            rec.clone()
        };
        // An aborted task never gives its browsers back to the budget.
        if rec.state == RunState::Cancelled {
            for _ in 0..rec.stats.running {
                weave_sched::Admission::release(&*self.inner.budget, id);
            }
        }
        self.emit_run(&rec);
        Ok(rec)
    }

    fn control(&self, id: &str) -> Result<Arc<TaskControl>> {
        let runs = self.inner.runs.lock().unwrap();
        let rec = runs
            .get(id)
            .ok_or_else(|| AppError::NotFound(format!("run '{id}'")))?;
        rec.control
            .clone()
            .ok_or_else(|| AppError::Conflict(format!("run '{id}' is not running")))
    }

    fn after_control(&self, id: &str) -> Result<RunRecord> {
        let rec = self.get_run(id)?;
        self.emit_run(&rec);
        Ok(rec)
    }

    /// Start no new jobs until resumed; running ones finish.
    pub fn pause_run(&self, id: &str) -> Result<RunRecord> {
        self.control(id)?.pause();
        self.after_control(id)
    }

    pub fn resume_run(&self, id: &str) -> Result<RunRecord> {
        self.control(id)?.resume();
        self.after_control(id)
    }

    /// Start no new jobs; the run ends when the running ones finish.
    pub fn stop_run(&self, id: &str) -> Result<RunRecord> {
        self.control(id)?.stop();
        self.after_control(id)
    }

    /// Change threads or priority while running.
    pub fn update_run(&self, id: &str, upd: RunUpdate) -> Result<RunRecord> {
        let c = self.control(id)?;
        if let Some(t) = upd.threads {
            if t == 0 {
                return Err(AppError::BadRequest("threads must be at least 1".into()));
            }
            c.set_threads(t);
        }
        if let Some(p) = upd.priority {
            c.set_priority(p);
        }
        self.after_control(id)
    }

    /// Running jobs of a run with their latest preview frame time; asking
    /// keeps previews coming for a few seconds.
    pub fn run_previews(&self, id: &str) -> Result<Vec<Value>> {
        let previews = match self.control(id) {
            Ok(c) => c.previews(),
            Err(AppError::Conflict(_)) => Default::default(),
            Err(e) => return Err(e),
        };
        Ok(previews
            .into_iter()
            .map(|(job, p)| {
                p.watch();
                let f = p.frame();
                json!({
                    "job": job,
                    "step": f.as_ref().map(|f| f.step.clone()),
                    "atMs": f.as_ref().map(|f| f.at_ms),
                })
            })
            .collect())
    }

    /// The latest small JPEG of one running job.
    pub fn job_preview(&self, id: &str, job: usize) -> Result<Vec<u8>> {
        let p = self
            .control(id)?
            .previews()
            .remove(&job)
            .ok_or_else(|| AppError::NotFound(format!("running job {job} of run '{id}'")))?;
        p.watch();
        p.frame()
            .map(|f| f.jpeg)
            .ok_or_else(|| AppError::NotFound("no preview yet; ask again in a second".into()))
    }

    /// Machine load and the browser budget.
    pub fn system(&self) -> Value {
        json!({
            "load": weave_sched::machine_load(),
            "maxBrowsers": self.inner.budget.limit(),
            "browsersInUse": self.inner.budget.in_use(),
        })
    }

    /// Change the browser limit for all runs (`None`: no limit).
    pub fn set_max_browsers(&self, limit: Option<usize>) -> Value {
        self.inner.budget.set_limit(limit.filter(|n| *n > 0));
        self.system()
    }

    /// Run and step events, for `/events`.
    pub fn subscribe(&self) -> tokio::sync::broadcast::Receiver<Value> {
        self.inner.events.subscribe()
    }

    fn emit_run(&self, rec: &RunRecord) {
        if self.inner.events.receiver_count() > 0 {
            let brief = RunRecord {
                results: Vec::new(),
                ..rec.clone()
            };
            let _ = self
                .inner
                .events
                .send(json!({ "type": "run", "run": brief }));
        }
    }

    /// Wait until a run is no longer running, or the timeout passes.
    pub async fn wait_run(&self, id: &str, timeout: Duration) -> Result<RunRecord> {
        let deadline = tokio::time::Instant::now() + timeout;
        loop {
            let rec = self.get_run(id)?;
            if rec.state != RunState::Running || tokio::time::Instant::now() >= deadline {
                return Ok(rec);
            }
            tokio::time::sleep(Duration::from_millis(200)).await;
        }
    }

    // ---- live sessions ---------------------------------------------------

    pub async fn open_profile_for_login(&self, id: String) -> Result<Value> {
        self.open_browser(
            SessionRequest {
                profile: Some(id),
                headed: true,
                url: None,
            },
            Holder::Login,
            None,
        )
        .await
    }

    pub fn sign_in_results(&self, id: &str) -> Result<weave_profiles::CheckResults> {
        Ok(self.inner.store.sign_in_results(id)?)
    }

    pub async fn check_profile_signin(
        &self,
        id: &str,
        name: Option<&str>,
    ) -> Result<weave_profiles::CheckResults> {
        let lock = self.inner.store.lock_for(
            id,
            self.lock_context,
            Holder::Check,
            &self.new_id("check"),
            None,
        )?;
        let secrets = self.secrets()?;
        Ok(self
            .inner
            .store
            .check_sign_in(id, name, &secrets, &lock)
            .await?)
    }

    pub async fn open_session(&self, req: SessionRequest) -> Result<Value> {
        self.open_browser(req, Holder::Session, None).await
    }

    async fn open_browser(
        &self,
        req: SessionRequest,
        holder: Holder,
        scenario: Option<&str>,
    ) -> Result<Value> {
        let id = self.new_id("session");
        let (mut launch, lock) = match &req.profile {
            Some(pid) => {
                let lock =
                    self.inner
                        .store
                        .lock_for(pid, self.lock_context, holder, &id, scenario)?;
                let p = self.inner.store.load(pid)?;
                (self.inner.store.launch_options(&p)?, Some(lock))
            }
            None => (self.inner.cfg.default_launch.clone(), None),
        };
        if req.headed {
            launch.headless = false;
        }
        let secrets = self.secrets()?;
        weave_profiles::apply_secrets(&mut launch, &secrets)?;
        let out_dir = self.inner.cfg.out_dir.join(&id);
        weave_schema::private_fs::create_dir_all(&out_dir)?;
        let driver = ChromeDriver::launch(launch)
            .await
            .map_err(|e| AppError::Internal(e.to_string()))?;
        let session = LiveSession {
            id: id.clone(),
            driver: Some(driver),
            vars: BTreeMap::new(),
            out_dir,
            profile_lock: lock,
            login: if matches!(holder, Holder::Login) {
                req.profile
            } else {
                None
            },
            debug: None,
        };
        let session = Arc::new(tokio::sync::Mutex::new(session));
        self.inner
            .sessions
            .lock()
            .unwrap()
            .insert(id.clone(), session);
        if let Some(url) = req.url {
            let step = serde_json::json!({ "id": "open", "type": "browser.navigate", "params": { "url": url } });
            let res = self.session_step(&id, step).await?;
            return Ok(serde_json::json!({ "id": id, "step": res }));
        }
        Ok(serde_json::json!({ "id": id }))
    }

    fn session(&self, id: &str) -> Result<Arc<tokio::sync::Mutex<LiveSession>>> {
        self.inner
            .sessions
            .lock()
            .unwrap()
            .get(id)
            .cloned()
            .ok_or_else(|| AppError::NotFound(format!("session '{id}'")))
    }

    /// Run one step (same JSON as a scenario step; `id` optional) and return
    /// the variables and a snapshot of the page.
    pub async fn session_step(&self, id: &str, mut step: Value) -> Result<StepResult> {
        if let Some(obj) = step.as_object_mut() {
            obj.entry("id")
                .or_insert_with(|| Value::String("live".into()));
        }
        let step: Step =
            serde_json::from_value(step).map_err(|e| AppError::BadRequest(e.to_string()))?;
        if weave_schema::steps::lookup(&step.kind).is_none() {
            return Err(AppError::BadRequest(format!(
                "unknown step type '{}'",
                step.kind
            )));
        }
        let session = self.session(id)?;
        let mut s = session.lock().await;
        let s = &mut *s;
        let driver = s
            .driver
            .as_mut()
            .ok_or_else(|| AppError::NotFound(format!("session '{id}'")))?;
        let host =
            Scenario::from_json(r#"{"formatVersion":1,"name":"live","start":"live","steps":[]}"#)
                .expect("static scenario");
        let mut runner =
            Runner::new(&host, driver, BTreeMap::new()).with_variables(std::mem::take(&mut s.vars));
        runner.out_dir = s.out_dir.clone();
        runner.secrets = self.secrets()?;
        runner.env = self.run_env();
        let outcome = runner.exec_step(&step).await;
        s.vars = runner.into_variables();
        let snapshot = Self::snapshot_of(driver).await;
        Ok(StepResult {
            ok: outcome.is_ok(),
            error: outcome.err().map(|e| e.to_string()),
            variables: s.vars.clone(),
            snapshot,
        })
    }

    async fn snapshot_of(driver: &mut ChromeDriver) -> Value {
        match driver.evaluate(SNAPSHOT_JS).await {
            Ok(v) => v,
            Err(e) => serde_json::json!({ "error": e.to_string() }),
        }
    }

    pub async fn session_snapshot(&self, id: &str) -> Result<Value> {
        let session = self.session(id)?;
        let mut s = session.lock().await;
        let driver = s
            .driver
            .as_mut()
            .ok_or_else(|| AppError::NotFound(format!("session '{id}'")))?;
        Ok(Self::snapshot_of(driver).await)
    }

    pub async fn close_session(&self, id: &str) -> Result<Option<weave_profiles::CheckResults>> {
        let session = self
            .inner
            .sessions
            .lock()
            .unwrap()
            .remove(id)
            .ok_or_else(|| AppError::NotFound(format!("session '{id}'")))?;
        let mut s = session.lock().await;
        if let Some(d) = s.driver.take() {
            let _ = d.close().await;
        }
        if let (Some(profile), Some(lock)) = (&s.login, &s.profile_lock) {
            let secrets = self.secrets()?;
            let results = self
                .inner
                .store
                .check_sign_in(profile, None, &secrets, lock)
                .await?;
            return Ok(Some(results));
        }
        Ok(None)
    }

    // ---- recorder ----------------------------------------------------------

    /// Start recording what the user does in a session's browser window.
    pub async fn record_start(&self, id: &str) -> Result<crate::record::Recorded> {
        let session = self.session(id)?;
        let mut s = session.lock().await;
        let driver = Self::driver_of(&mut s, id)?;
        driver
            .start_recording()
            .await
            .map_err(|e| AppError::Internal(e.to_string()))?;
        Ok(crate::record::to_steps(&driver.recorded()))
    }

    /// Steps recorded so far, without stopping.
    pub async fn record_peek(&self, id: &str) -> Result<Value> {
        let session = self.session(id)?;
        let mut s = session.lock().await;
        let driver = Self::driver_of(&mut s, id)?;
        let rec = crate::record::to_steps(&driver.recorded());
        let mut v = serde_json::to_value(rec).expect("serialises");
        v["recording"] = Value::Bool(driver.is_recording());
        Ok(v)
    }

    /// Stop recording and return the steps.
    pub async fn record_stop(&self, id: &str) -> Result<crate::record::Recorded> {
        let session = self.session(id)?;
        let mut s = session.lock().await;
        let driver = Self::driver_of(&mut s, id)?;
        let actions = driver
            .stop_recording()
            .await
            .map_err(|e| AppError::Internal(e.to_string()))?;
        Ok(crate::record::to_steps(&actions))
    }

    // ---- element picker and target tester ----------------------------------

    /// Let the user click an element in a session's browser window.
    /// Poll [`pick_poll`](Self::pick_poll) for the result.
    pub async fn pick_start(&self, id: &str) -> Result<Value> {
        let session = self.session(id)?;
        let mut s = session.lock().await;
        let driver = Self::driver_of(&mut s, id)?;
        driver
            .start_picker()
            .await
            .map_err(|e| AppError::Internal(e.to_string()))?;
        Ok(json!({ "status": "picking" }))
    }

    /// `{"status": "picking" | "picked" | "cancelled", "target", "counts"}`.
    pub async fn pick_poll(&self, id: &str) -> Result<Value> {
        let session = self.session(id)?;
        let mut s = session.lock().await;
        let driver = Self::driver_of(&mut s, id)?;
        let picked = driver
            .picked()
            .await
            .map_err(|e| AppError::Internal(e.to_string()))?;
        Ok(match picked {
            None => json!({ "status": "picking" }),
            Some(Value::Null) => json!({ "status": "cancelled" }),
            Some(target) => {
                let counts = match Target::from_json(&target) {
                    Ok(t) => driver.test_target(&t).await.ok(),
                    Err(_) => None,
                };
                json!({ "status": "picked", "target": target, "counts": counts })
            }
        })
    }

    pub async fn pick_stop(&self, id: &str) -> Result<()> {
        let session = self.session(id)?;
        let mut s = session.lock().await;
        let driver = Self::driver_of(&mut s, id)?;
        let _ = driver.stop_picker().await;
        Ok(())
    }

    /// How many elements each way in a target finds in the session's page
    /// (`-1` = invalid selector), with the matches outlined for a moment.
    /// `uses` is the index of the entry a step would act on.
    pub async fn test_target(&self, id: &str, target: Value) -> Result<Value> {
        let t = Target::from_json(&target).map_err(|e| AppError::BadRequest(e.to_string()))?;
        let session = self.session(id)?;
        let mut s = session.lock().await;
        let driver = Self::driver_of(&mut s, id)?;
        let counts = driver
            .test_target(&t)
            .await
            .map_err(|e| AppError::BadRequest(e.to_string()))?;
        let uses = counts.iter().position(|&n| n > 0);
        let entries: Vec<Value> = t
            .any
            .iter()
            .zip(&counts)
            .map(|(l, n)| json!({ "target": Target::one(l.clone()).to_json(), "matches": n }))
            .collect();
        Ok(json!({ "counts": counts, "entries": entries, "uses": uses, "found": uses.is_some() }))
    }

    fn driver_of<'s>(s: &'s mut LiveSession, id: &str) -> Result<&'s mut ChromeDriver> {
        s.driver
            .as_mut()
            .ok_or_else(|| AppError::NotFound(format!("session '{id}'")))
    }

    // ---- step debugger ---------------------------------------------------

    /// Open a browser paused before the scenario's first step.
    pub async fn debug_start(&self, req: DebugRequest) -> Result<DebugView> {
        // Validate the saved scenario before granting its folder to an editor draft.
        let saved = req
            .scenario
            .as_deref()
            .map(|name| self.get_scenario(name))
            .transpose()?;
        let scenario = match req.scenario_json {
            Some(json) => self.parse_scenario(json)?,
            None => {
                saved.ok_or_else(|| AppError::BadRequest("set scenario or scenarioJson".into()))?
            }
        };
        let errors = errors_of(&scenario);
        if !errors.is_empty() {
            return Err(AppError::Invalid(errors));
        }
        let opened = self
            .open_browser(
                SessionRequest {
                    profile: req.profile.clone(),
                    headed: req.headed.unwrap_or(true),
                    url: None,
                },
                Holder::Debug,
                Some(&scenario.name),
            )
            .await?;
        let id = opened["id"].as_str().unwrap_or_default().to_owned();
        let session = self.session(&id)?;
        let mut s = session.lock().await;
        s.vars = scenario.variables.clone();
        s.debug = Some(DebugState {
            name: req.scenario,
            current: Some(scenario.start.clone()),
            scenario,
            inputs: req.inputs,
            events: Vec::new(),
            status: RunStatus::Ok,
            message: None,
            memory: Default::default(),
        });
        Ok(Self::debug_view(&s))
    }

    pub async fn debug_state(&self, id: &str) -> Result<DebugView> {
        let session = self.session(id)?;
        let s = session.lock().await;
        if s.debug.is_none() {
            return Err(AppError::NotFound(format!("debug session '{id}'")));
        }
        Ok(Self::debug_view(&s))
    }

    /// Run the paused step and pause again at the next one.
    pub async fn debug_step(&self, id: &str, ctl: DebugControl) -> Result<DebugView> {
        self.debug_drive(id, ctl, Some(1)).await
    }

    /// Run until a breakpoint, the end, or an unhandled error.
    pub async fn debug_continue(&self, id: &str, ctl: DebugControl) -> Result<DebugView> {
        self.debug_drive(id, ctl, None).await
    }

    /// Move the pause point to another step (also restarts a finished run).
    pub async fn debug_goto(&self, id: &str, ctl: DebugControl) -> Result<DebugView> {
        let step = ctl
            .step
            .clone()
            .ok_or_else(|| AppError::BadRequest("set 'step'".into()))?;
        self.debug_drive(id, ctl, Some(0)).await?;
        let session = self.session(id)?;
        let mut s = session.lock().await;
        let d = s.debug.as_mut().expect("checked by debug_drive");
        if !d.scenario.steps.iter().any(|st| st.id == step) {
            return Err(AppError::NotFound(format!("step '{step}'")));
        }
        d.current = Some(step);
        d.status = RunStatus::Ok;
        d.message = None;
        Ok(Self::debug_view(&s))
    }

    async fn debug_drive(
        &self,
        id: &str,
        ctl: DebugControl,
        limit: Option<usize>,
    ) -> Result<DebugView> {
        let new_scenario = match ctl.scenario_json {
            Some(json) => {
                let sc = self.parse_scenario(json)?;
                let errors = errors_of(&sc);
                if !errors.is_empty() {
                    return Err(AppError::Invalid(errors));
                }
                Some(sc)
            }
            None => None,
        };
        let secrets = self.secrets()?;
        let session = self.session(id)?;
        let mut guard = session.lock().await;
        let s = &mut *guard;
        let Some(d) = s.debug.as_mut() else {
            return Err(AppError::NotFound(format!("debug session '{id}'")));
        };
        if let Some(sc) = new_scenario {
            d.scenario = sc;
        }
        let driver = s
            .driver
            .as_mut()
            .ok_or_else(|| AppError::NotFound(format!("session '{id}'")))?;
        let mut runner = Runner::new(&d.scenario, driver, d.inputs.clone())
            .with_variables(std::mem::take(&mut s.vars))
            .with_memory(std::mem::take(&mut d.memory));
        runner.out_dir = s.out_dir.clone();
        runner.secrets = secrets;
        runner.env = self.run_env_for(d.name.as_deref());
        let max = limit.unwrap_or(weave_exec::MAX_STEPS);
        let mut ran = 0;
        while ran < max {
            let Some(current) = d.current.clone() else {
                break;
            };
            // `continue` from a breakpoint must move past it first.
            if ran > 0 && ctl.breakpoints.contains(&current) {
                break;
            }
            let out = runner.step_once(&current).await;
            d.events.push(out.event);
            ran += 1;
            match out.next {
                Next::Step(next) => d.current = Some(next),
                Next::Finished { status, message } => {
                    d.current = None;
                    d.status = status;
                    d.message = message;
                }
            }
        }
        let (vars, memory) = runner.into_parts();
        s.vars = vars;
        d.memory = memory;
        Ok(Self::debug_view(s))
    }

    fn debug_view(s: &LiveSession) -> DebugView {
        let d = s.debug.as_ref().expect("debug session");
        DebugView {
            id: s.id.clone(),
            scenario: d.name.clone().unwrap_or_else(|| "inline".into()),
            state: if d.current.is_some() {
                "paused"
            } else {
                "finished"
            },
            current: d.current.clone(),
            status: d.status,
            message: d.message.clone(),
            events: d.events.clone(),
            variables: s.vars.clone(),
        }
    }

    pub fn list_sessions(&self) -> Vec<String> {
        let mut ids: Vec<_> = self
            .inner
            .sessions
            .lock()
            .unwrap()
            .keys()
            .cloned()
            .collect();
        ids.sort();
        ids
    }

    /// Close every live browser, e.g. on shutdown.
    pub async fn shutdown(&self) {
        for id in self.list_sessions() {
            let _ = self.close_session(&id).await;
        }
    }
}

/// True when the run report says every job succeeded.
pub fn run_ok(rec: &RunRecord) -> bool {
    rec.summary.as_ref().is_some_and(|s| s.failed == 0)
        && rec.results.iter().all(|r| r.status == RunStatus::Ok)
}

/// Resolve a path relative to a base folder unless already absolute.
pub fn resolve(base: &Path, p: &Path) -> PathBuf {
    if p.is_absolute() {
        p.to_path_buf()
    } else {
        base.join(p)
    }
}

/// What a webhook receives: the run with each job's status and variables.
fn webhook_payload(rec: &RunRecord, failed: bool) -> Value {
    let jobs: Vec<Value> = rec
        .results
        .iter()
        .map(|j| {
            serde_json::json!({
                "index": j.index,
                "profile": j.profile,
                "status": j.status,
                "message": j.message,
                "ms": j.ms,
                "outDir": j.out_dir,
                "variables": j.report.as_ref().map(|r| &r.variables),
            })
        })
        .collect();
    serde_json::json!({
        "event": if failed { "run.failed" } else { "run.finished" },
        "run": {
            "id": rec.id,
            "scenario": rec.scenario,
            "schedule": rec.schedule,
            "startedAt": rec.started_at,
            "finishedAt": now(),
            "summary": rec.summary,
            "outDir": rec.out_dir,
            "jobs": jobs,
        }
    })
}
