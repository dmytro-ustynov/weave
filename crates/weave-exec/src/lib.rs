//! Runs a scenario graph against a [`BrowserDriver`].

mod captcha;
mod cookies;
mod data;
mod excel;
mod exec;
pub mod expr;
pub mod files;
mod mcp;
mod net;
mod otp;
pub mod preview;
mod script;
pub mod shared;
mod sheets;
mod sql;
mod text;

use std::collections::{BTreeMap, HashMap, HashSet};
use std::path::PathBuf;
use std::sync::Arc;
use std::time::Duration;

use serde::Serialize;
use serde_json::{Value, json};
use weave_browser::{BrowserDriver, DragTo, DriverError, SaveFormat, Target};
use weave_schema::{Scenario, Secrets, Step};

use crate::expr::Scope;

/// Upper bound on executed steps, so a bad loop cannot run forever.
pub const MAX_STEPS: usize = 1_000_000;

/// Callback for every finished step of a run.
pub type OnStep = Arc<dyn Fn(&StepEvent) + Send + Sync>;

/// A run report keeps at most this many events (the most recent ones).
pub const MAX_EVENTS: usize = 5_000;

/// Where each running `flow.loop` / `flow.forEach` is. Kept between runner
/// instances by the step debugger.
#[derive(Debug, Clone, Default)]
pub struct FlowMemory {
    loops: HashMap<(usize, String), LoopState>,
    /// Running loops, outermost first. Reaching a loop that is in here
    /// ends every loop above it (they were left early).
    stack: Vec<(usize, String)>,
    /// The step that ran last, to tell a loop's body coming back from a
    /// fresh arrival.
    prev: Option<String>,
}

#[derive(Debug, Clone)]
struct LoopState {
    /// Iterations started so far.
    done: u64,
    /// `flow.forEach` items, fixed when the loop starts.
    items: Option<Vec<Value>>,
    /// Steps of the body: reachable from `body` without passing the loop.
    body: HashSet<String>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum RunStatus {
    Ok,
    Error,
}

/// One entry of the run log, streamed to the UI, API and MCP clients.
#[derive(Debug, Clone, Serialize)]
pub struct StepEvent {
    pub step: String,
    #[serde(rename = "type")]
    pub kind: String,
    pub ok: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub error: Option<String>,
    pub ms: u128,
    /// The step's rendered `log` (on success) or `logError` (on failure).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub log: Option<String>,
}

#[derive(Debug, Clone, Serialize)]
pub struct RunReport {
    pub status: RunStatus,
    /// Message from the `flow.end` step or the last error.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub message: Option<String>,
    pub variables: BTreeMap<String, Value>,
    pub events: Vec<StepEvent>,
    /// Older events left out to keep the report small (long loops).
    #[serde(default, skip_serializing_if = "is_zero")]
    pub events_dropped: usize,
}

fn is_zero(n: &usize) -> bool {
    *n == 0
}

#[derive(Debug, thiserror::Error)]
pub enum StepError {
    #[error(transparent)]
    Driver(#[from] DriverError),
    #[error("bad params: {0}")]
    Params(String),
    #[error("step type '{0}' is not implemented yet")]
    NotImplemented(String),
    #[error("expression error: {0}")]
    Expr(String),
    #[error("network: {0}")]
    Net(String),
    #[error("file {0}")]
    File(String),
    #[error("{0}")]
    Script(String),
    /// Data steps: an empty list, a failed query, an unreadable sheet.
    #[error("{0}")]
    Data(String),
}

/// Hide secret values inside a variable before it leaves the engine.
fn mask_value(secrets: &Secrets, v: &Value) -> Value {
    match v {
        Value::String(s) => Value::String(secrets.mask(s)),
        Value::Array(a) => Value::Array(a.iter().map(|x| mask_value(secrets, x)).collect()),
        Value::Object(m) => Value::Object(
            m.iter()
                .map(|(k, x)| (k.clone(), mask_value(secrets, x)))
                .collect(),
        ),
        other => other.clone(),
    }
}

fn file_err(path: &std::path::Path, e: std::io::Error) -> StepError {
    StepError::File(format!("{}: {e}", path.display()))
}

/// Result of [`Runner::step_once`].
#[derive(Debug, Clone)]
pub struct StepOutcome {
    pub event: StepEvent,
    pub next: Next,
}

/// Where the graph goes after a step.
#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(rename_all = "camelCase", tag = "kind")]
pub enum Next {
    Step(String),
    Finished {
        status: RunStatus,
        message: Option<String>,
    },
}

/// Where control goes after a step.
enum Flow {
    Goto(Option<String>),
    End {
        status: RunStatus,
        message: Option<String>,
    },
}

/// What a run may reach outside the browser. Set by whoever starts it.
#[derive(Debug, Clone, Default)]
pub struct RunEnv {
    /// Where `flow.call` finds scenarios by name.
    pub scenarios_dir: Option<PathBuf>,
    /// Folder of the scenario file being run: `file` params of script
    /// steps are looked up here first.
    pub scenario_dir: Option<PathBuf>,
    /// Allow `ext.exec` (programs and shell commands).
    pub allow_exec: bool,
    pub data_dir: Option<PathBuf>,
    pub allowed_folders: Vec<PathBuf>,
    pub allow_host_files: bool,
}

impl RunEnv {
    pub fn resolve_file(&self, base: &std::path::Path, name: &str) -> Result<PathBuf, String> {
        files::Files::new(base, self).resolve(name)
    }
}

/// `flow.call` nesting limit, against scenarios that call themselves forever.
const MAX_CALL_DEPTH: u8 = 8;

/// A caller suspended while a `flow.call` runs.
struct Frame {
    scenario: Arc<Scenario>,
    vars: BTreeMap<String, Value>,
    inputs: BTreeMap<String, Value>,
    call: Step,
    name: String,
    dir: Option<PathBuf>,
}

/// Runs one scenario on one browser.
/// How long element steps (click, type, extract ...) wait for their element
/// when the step sets no `timeoutMs`.
pub const ELEMENT_WAIT_MS: u64 = 10_000;

/// Facts about the job a runner works on, readable in templates as
/// `{{run.job}}`, `{{run.attempt}}`, `{{run.id}}`, `{{run.profile}}`,
/// `{{run.startedAt}}`, plus `{{run.scenario}}`, `{{run.step}}` and
/// `{{run.outDir}}` which the runner fills in itself.
#[derive(Debug, Clone, Default)]
pub struct RunInfo {
    /// Run id (`run-...`); empty for a run started outside a task.
    pub id: String,
    /// Job number within the run, from 0 (matches the job-N folder).
    pub job: usize,
    /// How many jobs the run had started, this one included, from 1.
    pub attempt: usize,
    /// Profile the job runs under, if any.
    pub profile: Option<String>,
}

impl RunInfo {
    fn builtins(&self, scenario: &Scenario) -> BTreeMap<String, Value> {
        let started = chrono::Local::now().format("%Y-%m-%d %H:%M:%S").to_string();
        let run = json!({
            "id": self.id,
            "job": self.job,
            "attempt": self.attempt.max(1),
            "profile": self.profile.clone().unwrap_or_default(),
            "scenario": scenario.name,
            "startedAt": started,
            "step": scenario.start,
            "outDir": "",
        });
        BTreeMap::from([
            ("run".into(), run),
            ("now".into(), json!(started)),
            ("today".into(), json!(&started[..10])),
        ])
    }
}

pub struct Runner<'a, D: BrowserDriver> {
    /// The scenario being run; inside a `flow.call`, the called one.
    scenario: Arc<Scenario>,
    /// Callers waiting for a `flow.call` to finish, innermost last.
    frames: Vec<Frame>,
    driver: &'a mut D,
    /// Relative output paths in steps resolve against this folder.
    pub out_dir: PathBuf,
    /// Pause after every step, for watching a run.
    pub slow_mo: Duration,
    /// Values for `{{secret:name}}`; they are masked in errors and reports.
    pub secrets: Arc<Secrets>,
    /// Scenario folder for `flow.call`, `ext.exec` permission.
    pub env: RunEnv,
    inputs: BTreeMap<String, Value>,
    vars: BTreeMap<String, Value>,
    /// `run`, `now` and `today`; see [`RunInfo`].
    builtins: BTreeMap<String, Value>,
    memory: FlowMemory,
    /// Called after every step of [`run`](Self::run), to stream progress.
    pub on_step: Option<OnStep>,
    /// Filled with small screenshots between steps while someone watches.
    pub preview: Option<Arc<preview::Preview>>,
}

impl<'a, D: BrowserDriver> Runner<'a, D> {
    pub fn new(scenario: &'a Scenario, driver: &'a mut D, inputs: BTreeMap<String, Value>) -> Self {
        let mut all_inputs = BTreeMap::new();
        for (name, spec) in &scenario.inputs {
            if let Some(d) = &spec.default {
                all_inputs.insert(name.clone(), d.clone());
            }
        }
        all_inputs.extend(inputs);
        Self {
            scenario: Arc::new(scenario.clone()),
            frames: Vec::new(),
            driver,
            out_dir: PathBuf::from("."),
            slow_mo: Duration::ZERO,
            secrets: Arc::new(Secrets::default()),
            env: RunEnv::default(),
            inputs: all_inputs,
            vars: scenario.variables.clone(),
            builtins: RunInfo::default().builtins(scenario),
            memory: FlowMemory::default(),
            on_step: None,
            preview: None,
        }
    }

    /// Facts about this job that steps read as `{{run.job}}`, `{{run.attempt}}` ...
    pub fn with_run_info(mut self, info: RunInfo) -> Self {
        self.builtins = info.builtins(&self.scenario);
        self
    }

    /// Continue loops where an earlier runner left them (step debugger).
    pub fn with_memory(mut self, memory: FlowMemory) -> Self {
        self.memory = memory;
        self
    }

    /// Current variables and loop positions, consuming the runner.
    pub fn into_parts(self) -> (BTreeMap<String, Value>, FlowMemory) {
        (self.vars, self.memory)
    }

    /// Start from existing variables instead of the scenario's defaults.
    pub fn with_variables(mut self, vars: BTreeMap<String, Value>) -> Self {
        self.vars = vars;
        self
    }

    /// Current variables, consuming the runner.
    pub fn into_variables(self) -> BTreeMap<String, Value> {
        self.vars
    }

    /// Execute one step outside the graph (live sessions). Edges are ignored;
    /// returns the step id the graph would go to next, if any.
    pub async fn exec_step(&mut self, step: &Step) -> Result<Option<String>, StepError> {
        if step.kind == "flow.call" {
            return Err(StepError::Params(
                "flow.call runs inside scenarios, not as a single live step".into(),
            ));
        }
        match self.exec(step).await? {
            Flow::Goto(next) => Ok(next),
            Flow::End { .. } => Ok(None),
        }
    }

    /// Execute one step of the graph, following `onError` routing on failure.
    /// Used by [`run`](Self::run) and by the step debugger.
    pub async fn step_once(&mut self, id: &str) -> StepOutcome {
        self.refresh_builtins(id);
        let scenario = self.scenario.clone();
        let Some(step) = scenario.steps.iter().find(|s| s.id == id) else {
            return StepOutcome {
                event: StepEvent {
                    step: id.to_owned(),
                    kind: String::new(),
                    ok: false,
                    error: Some(format!("unknown step '{id}'")),
                    ms: 0,
                    log: None,
                },
                next: Next::Finished {
                    status: RunStatus::Error,
                    message: Some(format!("unknown step '{id}'")),
                },
            };
        };
        let started = std::time::Instant::now();
        let outcome = self.exec(step).await;
        self.memory.prev = Some(id.to_owned());
        let ms = started.elapsed().as_millis();
        if !self.slow_mo.is_zero() {
            tokio::time::sleep(self.slow_mo).await;
        }
        let mut event = StepEvent {
            step: id.to_owned(),
            kind: step.kind.clone(),
            ok: true,
            error: None,
            ms,
            log: None,
        };
        let next = match outcome {
            Ok(Flow::Goto(Some(next))) => Next::Step(next),
            // A dead end finishes the run successfully.
            Ok(Flow::Goto(None)) => Next::Finished {
                status: RunStatus::Ok,
                message: None,
            },
            Ok(Flow::End { status, message }) => Next::Finished {
                status,
                message: message.map(|m| self.secrets.mask(&m)),
            },
            Err(e) => {
                let msg = self.secrets.mask(&e.to_string());
                tracing::warn!(step = %id, "step failed: {msg}");
                event.ok = false;
                event.error = Some(msg.clone());
                self.vars
                    .insert("lastError".into(), Value::String(msg.clone()));
                event.log = self.log_line(step.log_error.as_deref(), id, true);
                match self.error_target(step, id).await {
                    Some(target) => Next::Step(target),
                    None => Next::Finished {
                        status: RunStatus::Error,
                        message: Some(msg),
                    },
                }
            }
        };
        if event.ok {
            event.log = self.log_line(step.log.as_deref(), id, false);
        }
        let next = self.finish_calls(next).await;
        StepOutcome { event, next }
    }

    /// When a called scenario ends, go back to its caller: store the result
    /// and continue after the `flow.call` step (or at its `onError`).
    async fn finish_calls(&mut self, mut next: Next) -> Next {
        while let Next::Finished { status, message } = &next {
            let Some(frame) = self.frames.pop() else {
                break;
            };
            let (status, message) = (*status, message.clone());
            let child_vars = std::mem::replace(&mut self.vars, frame.vars);
            let depth = self.frames.len();
            self.memory.loops.retain(|(d, _), _| *d <= depth);
            self.memory.stack.retain(|(d, _)| *d <= depth);
            self.scenario = frame.scenario;
            self.inputs = frame.inputs;
            self.env.scenario_dir = frame.dir;
            let step = frame.call;
            let into = match step.params.get("into") {
                Some(_) => self.render(&step, "into").unwrap_or_else(|_| "call".into()),
                None => "call".into(),
            };
            let variables: serde_json::Map<String, Value> = child_vars
                .iter()
                .map(|(k, v)| (k.clone(), mask_value(&self.secrets, v)))
                .collect();
            self.vars.insert(
                into,
                json!({ "status": status, "message": message, "variables": variables }),
            );
            let allow_fail = step
                .params
                .get("allowFail")
                .and_then(Value::as_bool)
                .unwrap_or(false);
            next = if status == RunStatus::Ok || allow_fail {
                match &step.next {
                    Some(n) => Next::Step(n.clone()),
                    None => Next::Finished {
                        status: RunStatus::Ok,
                        message: None,
                    },
                }
            } else {
                let msg = format!("'{}' failed: {}", frame.name, message.unwrap_or_default());
                self.vars
                    .insert("lastError".into(), Value::String(msg.clone()));
                match self.error_target(&step, &step.id).await {
                    Some(t) => Next::Step(t),
                    None => Next::Finished {
                        status: RunStatus::Error,
                        message: Some(msg),
                    },
                }
            };
        }
        next
    }

    /// Execute from `start` until a `flow.end`, a dead end or an unhandled error.
    pub async fn run(mut self) -> RunReport {
        let mut events = std::collections::VecDeque::new();
        let mut dropped = 0;
        let mut current = self.scenario.start.clone();
        let mut result = (
            RunStatus::Error,
            Some(format!("stopped after {MAX_STEPS} steps")),
        );
        for _ in 0..MAX_STEPS {
            let out = self.step_once(&current).await;
            if let Some(f) = &self.on_step {
                f(&out.event);
            }
            if let Some(p) = self.preview.clone()
                && p.due()
                && let Ok(jpeg) = self.driver.thumbnail(preview::WIDTH).await
            {
                p.set(jpeg, &current);
            }
            if events.len() == MAX_EVENTS {
                events.pop_front();
                dropped += 1;
            }
            events.push_back(out.event);
            match out.next {
                Next::Step(id) => current = id,
                Next::Finished { status, message } => {
                    result = (status, message);
                    break;
                }
            }
        }
        let variables = self
            .vars
            .iter()
            .map(|(k, v)| (k.clone(), mask_value(&self.secrets, v)))
            .collect();
        RunReport {
            status: result.0,
            message: result.1,
            variables,
            events: events.into(),
            events_dropped: dropped,
        }
    }

    /// Keep `now`, `today` and `run.step` current before a step runs.
    fn refresh_builtins(&mut self, step: &str) {
        let now = chrono::Local::now();
        self.builtins.insert(
            "now".into(),
            json!(now.format("%Y-%m-%d %H:%M:%S").to_string()),
        );
        self.builtins
            .insert("today".into(), json!(now.format("%Y-%m-%d").to_string()));
        if let Some(Value::Object(run)) = self.builtins.get_mut("run") {
            run.insert("step".into(), json!(step));
            run.insert("outDir".into(), json!(self.out_dir.display().to_string()));
        }
    }

    /// Current variables.
    pub fn variables(&self) -> &BTreeMap<String, Value> {
        &self.vars
    }

    async fn error_target(&mut self, step: &Step, id: &str) -> Option<String> {
        if let Some(t) = &step.on_error {
            return Some(t.clone());
        }
        let policy = self.scenario.on_error.as_ref()?;
        if policy.screenshot
            && let Ok(path) = self.resolve_path(&format!("error-{id}.png"))
        {
            let _ = self.driver.screenshot(&path, false).await;
        }
        // Do not loop if the error handler itself fails.
        policy.goto.clone().filter(|g| g != id)
    }

    /// Render a step's `log` / `logError` line, masked, and trace it.
    fn log_line(&self, template: Option<&str>, id: &str, error: bool) -> Option<String> {
        let line = self
            .secrets
            .mask(&expr::render_log(template?, &self.scope())?);
        if error {
            tracing::error!(step = %id, "log: {line}");
        } else if line.trim_start().to_lowercase().starts_with("warn:") {
            tracing::warn!(step = %id, "log: {line}");
        } else {
            tracing::info!(step = %id, "log: {line}");
        }
        Some(line)
    }

    fn scope(&self) -> Scope<'_> {
        Scope {
            inputs: &self.inputs,
            vars: &self.vars,
            builtins: Some(&self.builtins),
            secrets: Some(&self.secrets),
        }
    }

    fn render(&self, step: &Step, key: &str) -> Result<String, StepError> {
        let raw = step
            .params
            .get(key)
            .ok_or_else(|| StepError::Params(format!("missing '{key}'")))?;
        match raw {
            Value::String(s) => expr::render(s, &self.scope()).map_err(StepError::Expr),
            other => Ok(other.to_string()),
        }
    }

    fn target(&self, step: &Step) -> Result<Target, StepError> {
        let raw = step
            .params
            .get("target")
            .ok_or_else(|| StepError::Params("missing 'target'".into()))?;
        Ok(Target::from_json(&self.render_json(raw)?)?)
    }

    /// The step's target, once it is on the page: waits up to the step's
    /// `timeoutMs` (default [`ELEMENT_WAIT_MS`]); `"wait": false` skips it.
    async fn element(&mut self, step: &Step) -> Result<Target, StepError> {
        let t = self.target(step)?;
        if step.params.get("wait") != Some(&Value::Bool(false)) {
            let ms = step.timeout_ms.unwrap_or(ELEMENT_WAIT_MS);
            self.driver.wait_for(&t, ms).await?;
        }
        Ok(t)
    }

    fn path(&self, step: &Step) -> Result<PathBuf, StepError> {
        self.resolve_path(&self.render(step, "path")?)
    }

    fn files(&self) -> files::Files {
        files::Files::new(&self.out_dir, &self.env)
    }

    fn resolve_path(&self, p: &str) -> Result<PathBuf, StepError> {
        self.files().resolve(p).map_err(StepError::Params)
    }

    fn check_navigation(&self, url: &str) -> Result<(), StepError> {
        if !self.env.allow_host_files
            && let Ok(url) = reqwest::Url::parse(url)
            && url.scheme() == "file"
        {
            let path = url
                .to_file_path()
                .map_err(|_| StepError::Params("Invalid local file URL".into()))?;
            self.files().check(&path).map_err(StepError::Params)?;
        }
        Ok(())
    }

    async fn exec(&mut self, step: &Step) -> Result<Flow, StepError> {
        // `"human": false` (or true) on a step overrides the launch setting
        // for that step only.
        let human = step.params.get("human").and_then(Value::as_bool);
        let prev = human.map(|h| self.driver.set_human_input(h));
        let out = self.exec_kind(step).await;
        if let Some(p) = prev {
            self.driver.set_human_input(p);
        }
        out
    }

    async fn exec_kind(&mut self, step: &Step) -> Result<Flow, StepError> {
        let next = Flow::Goto(step.next.clone());
        match step.kind.as_str() {
            "browser.navigate" => {
                let url = self.render(step, "url")?;
                self.check_navigation(&url)?;
                self.driver.navigate(&url).await?;
                self.vars.insert(
                    "pageUrl".into(),
                    Value::String(self.driver.current_url().await?),
                );
            }
            "browser.back" => self.driver.back().await?,
            "browser.reload" => self.driver.reload().await?,
            "browser.waitFor" => {
                let t = self.target(step)?;
                let ms = step.timeout_ms.unwrap_or(10_000);
                self.driver.wait_for(&t, ms).await?;
            }
            "input.click" => {
                let t = self.element(step).await?;
                self.driver.click(&t).await?;
            }
            "input.type" => {
                let t = self.element(step).await?;
                let text = self.render(step, "text")?;
                self.driver.type_text(&t, &text).await?;
            }
            "input.press" => {
                let key = self.render(step, "key")?;
                self.driver.press_key(&key).await?;
            }
            "input.selectOption" => {
                let t = self.element(step).await?;
                let value = self.render(step, "value")?;
                self.driver.select_option(&t, &value).await?;
            }
            "input.drag" => {
                let from = self.element(step).await?;
                let to = match step.params.get("to") {
                    Some(raw) => DragTo::Target(Target::from_json(&self.render_json(raw)?)?),
                    None => {
                        let dx = self.signed(step, "x", 0.0)?;
                        let dy = self.signed(step, "y", 0.0)?;
                        if dx == 0.0 && dy == 0.0 {
                            return Err(StepError::Params(
                                "input.drag needs 'to' (a target) or 'x'/'y' pixels".into(),
                            ));
                        }
                        DragTo::Offset(dx, dy)
                    }
                };
                self.driver.drag(&from, to).await?;
            }
            "browser.newTab" => {
                let url = self.opt_render(step, "url")?;
                if let Some(url) = &url {
                    self.check_navigation(url)?;
                }
                let index = self.driver.new_tab(url.as_deref()).await?;
                self.vars.insert("tabIndex".into(), json!(index));
            }
            "browser.switchTab" => {
                let index = self.num(step, "index", 0)?;
                self.driver.switch_tab(index as usize).await?;
                self.vars.insert("tabIndex".into(), json!(index));
                self.vars.insert(
                    "pageUrl".into(),
                    Value::String(self.driver.current_url().await?),
                );
            }
            "browser.closeTab" => self.driver.close_tab().await?,
            "browser.setViewport" => {
                let w = self.num(step, "width", 0)?;
                let h = self.num(step, "height", 0)?;
                self.driver.set_viewport(w as u32, h as u32).await?;
            }
            "input.hover" => {
                let t = self.element(step).await?;
                self.driver.hover(&t).await?;
            }
            "input.scroll" => {
                let t = match step.params.get("target") {
                    Some(_) => Some(self.element(step).await?),
                    None => None,
                };
                let dx = self.signed(step, "x", 0.0)? as i64;
                let dy = self.signed(step, "y", if t.is_none() { 600.0 } else { 0.0 })? as i64;
                self.driver.scroll(t.as_ref(), dx, dy).await?;
            }
            "input.uploadFile" => {
                let t = self.element(step).await?;
                let paths: Vec<PathBuf> = match step.params.get("path") {
                    Some(Value::Array(items)) => items
                        .iter()
                        .map(|v| self.render_value(v).and_then(|p| self.resolve_path(&p)))
                        .collect::<Result<_, _>>()?,
                    _ => vec![self.path(step)?],
                };
                self.driver.upload_files(&t, &paths).await?;
            }
            "net.httpRequest" => {
                let req = self.request(step)?;
                let into = self
                    .opt_render(step, "into")?
                    .unwrap_or_else(|| "response".into());
                let res = net::http(self.driver, req).await?;
                self.vars.insert(into, res);
            }
            "net.download" => {
                let path = self.path(step)?;
                let info = if step.params.get("target").is_some() {
                    let t = self.target(step)?;
                    let ms = step.timeout_ms.unwrap_or(60_000);
                    let name = self.driver.download_by_click(&t, &path, ms).await?;
                    json!({ "path": path, "suggestedName": name })
                } else {
                    let req = self.request(step)?;
                    net::download(self.driver, req, &path).await?
                };
                if let Some(into) = self.opt_render(step, "into")? {
                    self.vars.insert(into, info);
                }
            }
            "captcha.solve" => {
                let kind = self.render(step, "kind")?;
                let api_key = self.render(step, "apiKey")?;
                let service = self.opt_render(step, "service")?.unwrap_or_default();
                let base = captcha::service_url(&service);
                let found = self.driver.evaluate(captcha::DETECT_JS).await?;
                let site_key = match self.opt_render(step, "siteKey")? {
                    Some(k) => Some(k),
                    None => found["siteKey"].as_str().map(str::to_owned),
                };
                let page_url = found["url"].as_str().unwrap_or_default().to_owned();
                let image = if kind == "image" {
                    use base64::Engine;
                    let t = self.target(step)?;
                    let png = self.driver.element_screenshot(&t).await?;
                    Some(base64::engine::general_purpose::STANDARD.encode(png))
                } else {
                    None
                };
                let action = self.opt_render(step, "action")?;
                let task = captcha::task(
                    &kind,
                    base.contains("capsolver"),
                    &page_url,
                    site_key.as_deref(),
                    image.as_deref(),
                    action.as_deref(),
                )?;
                let poll = Duration::from_millis(self.num(step, "pollMs", 5000)?);
                let timeout = Duration::from_millis(step.timeout_ms.unwrap_or(180_000));
                let answer = captcha::solve(&base, &api_key, task, poll, timeout).await?;
                let apply = step
                    .params
                    .get("apply")
                    .and_then(Value::as_bool)
                    .unwrap_or(true);
                if apply {
                    if kind == "image" {
                        if step.params.get("inputTarget").is_some() {
                            let t = Target::from_json(&step.params["inputTarget"])?;
                            self.driver.type_text(&t, &answer).await?;
                        }
                    } else {
                        self.driver
                            .evaluate(&captcha::inject_js(&kind, &answer))
                            .await?;
                    }
                }
                let into = self
                    .opt_render(step, "into")?
                    .unwrap_or_else(|| "captcha".into());
                self.vars.insert(into, Value::String(answer));
            }
            "browser.exportCookies" => {
                let path = self
                    .opt_render(step, "path")?
                    .map(|p| self.resolve_path(&p))
                    .transpose()?;
                let format = cookies::Format::parse(
                    self.opt_render(step, "format")?.as_deref(),
                    path.as_deref(),
                )?;
                let domain = self.opt_render(step, "domain")?;
                let all = self.driver.all_cookies().await?;
                let picked: Vec<Value> = all
                    .into_iter()
                    .filter(|c| match &domain {
                        Some(d) => cookies::domain_matches(c["domain"].as_str().unwrap_or(""), d),
                        None => true,
                    })
                    .collect();
                let list = cookies::export_list(&picked);
                if let Some(path) = &path {
                    let text = match format {
                        cookies::Format::Json => {
                            serde_json::to_string_pretty(&list).expect("serialises")
                        }
                        cookies::Format::Netscape => cookies::to_netscape(&list),
                    };
                    if let Some(dir) = path.parent().filter(|d| !d.as_os_str().is_empty()) {
                        weave_schema::private_fs::create_dir_all(dir)
                            .map_err(|e| file_err(path, e))?;
                    }
                    use tokio::io::AsyncWriteExt;
                    let mut file = tokio::fs::File::from_std(
                        weave_schema::private_fs::create(path).map_err(|e| file_err(path, e))?,
                    );
                    file.write_all(text.as_bytes())
                        .await
                        .map_err(|e| file_err(path, e))?;
                    file.flush().await.map_err(|e| file_err(path, e))?;
                }
                let into = match (self.opt_render(step, "into")?, &path) {
                    (Some(i), _) => Some(i),
                    (None, None) => Some("cookies".into()),
                    (None, Some(_)) => None,
                };
                if let Some(into) = into {
                    self.vars.insert(into, Value::Array(list));
                }
            }
            "browser.importCookies" => {
                let mut list = match (step.params.get("cookies"), self.opt_render(step, "path")?) {
                    (Some(Value::String(_)), _) => cookies::parse(&self.render(step, "cookies")?)?,
                    (Some(v), _) => cookies::from_json(&self.render_json(v)?)?,
                    (None, Some(p)) => {
                        let path = self.resolve_path(&p)?;
                        let text = tokio::fs::read_to_string(&path)
                            .await
                            .map_err(|e| file_err(&path, e))?;
                        cookies::parse(&text)?
                    }
                    (None, None) => {
                        return Err(StepError::Params("give 'path' or 'cookies'".into()));
                    }
                };
                if let Some(d) = self.opt_render(step, "domain")? {
                    list.retain(|c| {
                        let host = c["domain"].as_str().map(str::to_owned).unwrap_or_else(|| {
                            c["url"]
                                .as_str()
                                .and_then(|u| u.split("://").nth(1))
                                .and_then(|r| r.split('/').next())
                                .unwrap_or_default()
                                .to_owned()
                        });
                        cookies::domain_matches(&host, &d)
                    });
                }
                let n = list.len();
                self.driver.set_cookies(list).await?;
                if let Some(into) = self.opt_render(step, "into")? {
                    self.vars.insert(into, json!(n));
                }
            }
            "browser.clearCookies" => {
                let domain = self.opt_render(step, "domain")?;
                let all = self.driver.all_cookies().await?;
                let gone: Vec<Value> = all
                    .into_iter()
                    .filter(|c| match &domain {
                        Some(d) => cookies::domain_matches(c["domain"].as_str().unwrap_or(""), d),
                        None => true,
                    })
                    .collect();
                self.driver.delete_cookies(&gone).await?;
                if let Some(into) = self.opt_render(step, "into")? {
                    self.vars.insert(into, json!(gone.len()));
                }
            }
            "browser.clearStorage" => {
                let origin = match self.opt_render(step, "origin")? {
                    Some(o) => o.trim_end_matches('/').to_owned(),
                    None => self
                        .driver
                        .evaluate("location.origin")
                        .await?
                        .as_str()
                        .filter(|o| o.starts_with("http"))
                        .map(str::to_owned)
                        .ok_or_else(|| {
                            StepError::Params(
                                "open a web page first or give 'origin' (like https://example.com)"
                                    .into(),
                            )
                        })?,
                };
                let types = self.opt_render(step, "types")?.unwrap_or_else(|| {
                    "local_storage,indexeddb,cache_storage,service_workers,websql,file_systems"
                        .into()
                });
                self.driver.clear_site_data(&origin, &types).await?;
                // sessionStorage is not a DevTools storage type; clear it in
                // the page when the page is on that origin.
                let _ = self
                    .driver
                    .evaluate(&format!(
                        "location.origin === {} && sessionStorage.clear()",
                        serde_json::to_string(&origin).expect("serialises")
                    ))
                    .await;
            }
            "ext.script" => {
                let body = match (step.params.get("script"), self.opt_render(step, "file")?) {
                    (Some(_), _) => self.render_raw(step, "script")?,
                    (None, Some(f)) => {
                        let path = self.script_path(&f)?;
                        tokio::fs::read_to_string(&path)
                            .await
                            .map_err(|e| file_err(&path, e))?
                    }
                    (None, None) => {
                        return Err(StepError::Params("give 'script' or 'file'".into()));
                    }
                };
                let vars = self.vars.clone();
                let inputs = self.inputs.clone();
                let files = self.files();
                let timeout = Duration::from_millis(step.timeout_ms.unwrap_or(60_000));
                let out = tokio::task::spawn_blocking(move || {
                    script::run(&body, &vars, &inputs, files, timeout)
                })
                .await
                .map_err(|e| StepError::Script(e.to_string()))?
                .map_err(|e| StepError::Script(self.secrets.mask(&e)))?;
                for line in &out.log {
                    tracing::info!(step = %step.id, "script: {}", self.secrets.mask(line));
                }
                self.vars = out.vars;
                match out.result {
                    Value::Object(m) => self.vars.extend(m),
                    Value::Null => {}
                    other => {
                        let into = self
                            .opt_render(step, "into")?
                            .unwrap_or_else(|| "scriptResult".into());
                        self.vars.insert(into, other);
                    }
                }
                if !out.log.is_empty() {
                    self.vars.insert("scriptLog".into(), json!(out.log));
                }
            }
            "ext.exec" => {
                if !self.env.allow_exec {
                    return Err(StepError::Params(
                        "ext.exec is turned off; start Weave with --allow-exec (or WEAVE_ALLOW_EXEC=1) to let scenarios run programs".into(),
                    ));
                }
                let program = match step.params.get("command") {
                    None | Some(Value::Null) => None,
                    Some(_) => {
                        let prog = self.render(step, "command")?;
                        let args = match step.params.get("args") {
                            Some(Value::Array(a)) => a
                                .iter()
                                .map(|v| self.render_value(v))
                                .collect::<Result<Vec<_>, _>>()?,
                            Some(_) => {
                                return Err(StepError::Params("'args' must be a list".into()));
                            }
                            None => Vec::new(),
                        };
                        Some((prog, args))
                    }
                };
                let mut env = Vec::new();
                if let Some(Value::Object(m)) = step.params.get("env") {
                    for (k, v) in m {
                        env.push((k.clone(), self.render_value(v)?));
                    }
                }
                let cmd = exec::Command {
                    program,
                    shell: self.opt_render(step, "shell")?,
                    cwd: match self.opt_render(step, "cwd")? {
                        Some(c) => self.resolve_path(&c)?,
                        None => self.out_dir.clone(),
                    },
                    env,
                    stdin: self.opt_render(step, "stdin")?,
                    timeout: Duration::from_millis(step.timeout_ms.unwrap_or(60_000)),
                };
                let mut res = exec::run(cmd).await?;
                let flag = |k: &str| step.params.get(k).and_then(Value::as_bool).unwrap_or(false);
                if flag("json") {
                    let parsed = serde_json::from_str(res["stdout"].as_str().unwrap_or(""))
                        .map_err(|e| StepError::Params(format!("stdout is not JSON: {e}")))?;
                    res["json"] = parsed;
                }
                let code = res["code"].as_i64();
                let into = self
                    .opt_render(step, "into")?
                    .unwrap_or_else(|| "exec".into());
                let failed = code != Some(0);
                let stderr = res["stderr"].as_str().unwrap_or("").to_owned();
                self.vars.insert(into, res);
                if failed && !flag("allowFail") {
                    let tail: String = stderr.lines().rev().take(3).collect::<Vec<_>>().join(" | ");
                    return Err(StepError::Script(format!(
                        "command exited with {}{}",
                        code.map(|c| c.to_string())
                            .unwrap_or_else(|| "a signal".into()),
                        if tail.is_empty() {
                            String::new()
                        } else {
                            format!(": {tail}")
                        }
                    )));
                }
            }
            "ext.mcpCall" => {
                let server = if step.params.get("url").is_some_and(|v| !v.is_null()) {
                    let mut headers = Vec::new();
                    if let Some(Value::Object(m)) = step.params.get("headers") {
                        for (k, v) in m {
                            headers.push((k.clone(), self.render_value(v)?));
                        }
                    }
                    mcp::Server::Http {
                        url: self.render(step, "url")?,
                        token: self.opt_render(step, "token")?,
                        headers,
                    }
                } else if step.params.get("command").is_some_and(|v| !v.is_null()) {
                    if !self.env.allow_exec {
                        return Err(StepError::Params(
                            "starting an MCP server program needs exec to be allowed; start Weave with --allow-exec, or give 'url'".into(),
                        ));
                    }
                    let args = match step.params.get("args") {
                        Some(Value::Array(a)) => a
                            .iter()
                            .map(|v| self.render_value(v))
                            .collect::<Result<Vec<_>, _>>()?,
                        Some(_) => return Err(StepError::Params("'args' must be a list".into())),
                        None => Vec::new(),
                    };
                    let mut env = Vec::new();
                    if let Some(Value::Object(m)) = step.params.get("env") {
                        for (k, v) in m {
                            env.push((k.clone(), self.render_value(v)?));
                        }
                    }
                    mcp::Server::Program {
                        command: self.render(step, "command")?,
                        args,
                        env,
                        cwd: self.out_dir.clone(),
                    }
                } else {
                    return Err(StepError::Params(
                        "give the server's 'url' or a 'command' to start".into(),
                    ));
                };
                let op = match self.opt_render(step, "op")?.as_deref() {
                    None | Some("call") => {
                        let arguments = match step.params.get("arguments") {
                            None | Some(Value::Null) => serde_json::Map::new(),
                            Some(v @ Value::Object(_)) => match self.render_json(v)? {
                                Value::Object(m) => m,
                                _ => unreachable!(),
                            },
                            Some(Value::String(_)) => {
                                let text = self.render(step, "arguments")?;
                                match serde_json::from_str(&text) {
                                    Ok(Value::Object(m)) => m,
                                    _ => {
                                        return Err(StepError::Params(
                                            "'arguments' must be an object (or JSON text of one)"
                                                .into(),
                                        ));
                                    }
                                }
                            }
                            Some(_) => {
                                return Err(StepError::Params(
                                    "'arguments' must be an object".into(),
                                ));
                            }
                        };
                        mcp::Op::Call {
                            tool: self.render(step, "tool")?,
                            arguments,
                        }
                    }
                    Some("list") => mcp::Op::List,
                    Some(other) => {
                        return Err(StepError::Params(format!(
                            "op must be call or list, not '{other}'"
                        )));
                    }
                };
                let timeout = Duration::from_millis(step.timeout_ms.unwrap_or(120_000));
                let res = mcp::run(server, op, timeout).await?;
                let into = self
                    .opt_render(step, "into")?
                    .unwrap_or_else(|| "mcp".into());
                let failed = res["isError"] == true;
                let text = res["text"].as_str().unwrap_or("").to_owned();
                self.vars.insert(into, res);
                let allow_fail = step
                    .params
                    .get("allowFail")
                    .and_then(Value::as_bool)
                    .unwrap_or(false);
                if failed && !allow_fail {
                    let short: String = text.chars().take(300).collect();
                    return Err(StepError::Script(format!(
                        "the MCP tool reported an error: {short}"
                    )));
                }
            }
            "flow.call" => {
                if self.frames.len() >= MAX_CALL_DEPTH as usize {
                    return Err(StepError::Params(format!(
                        "flow.call nested more than {MAX_CALL_DEPTH} deep"
                    )));
                }
                let name = self.render(step, "scenario")?;
                let path = self.called_path(&name)?;
                let text = tokio::fs::read_to_string(&path)
                    .await
                    .map_err(|e| file_err(&path, e))?;
                let child = Scenario::from_json(&text)
                    .map_err(|e| StepError::Params(format!("{}: {e}", path.display())))?;
                let mut inputs = BTreeMap::new();
                for (k, spec) in &child.inputs {
                    if let Some(d) = &spec.default {
                        inputs.insert(k.clone(), d.clone());
                    }
                }
                if let Some(Value::Object(m)) = step.params.get("inputs") {
                    for (k, v) in m {
                        inputs.insert(k.clone(), self.render_json(v)?);
                    }
                }
                // The called scenario runs on the same browser with its own
                // variables; `finish_call` brings the caller back.
                let start = child.start.clone();
                let child_vars = child.variables.clone();
                let frame = Frame {
                    scenario: std::mem::replace(&mut self.scenario, Arc::new(child)),
                    vars: std::mem::replace(&mut self.vars, child_vars),
                    inputs: std::mem::replace(&mut self.inputs, inputs),
                    call: step.clone(),
                    name,
                    dir: std::mem::replace(
                        &mut self.env.scenario_dir,
                        path.parent().map(PathBuf::from),
                    ),
                };
                self.frames.push(frame);
                return Ok(Flow::Goto(Some(start)));
            }
            "otp.totp" => {
                let t = otp::Totp::parse(&self.render(step, "secret")?)?;
                let min_valid = self.num(step, "minValidSec", 3)?;
                let (code, _left) = otp::totp_now(&t, min_valid).await?;
                let into = self
                    .opt_render(step, "into")?
                    .unwrap_or_else(|| "otp".into());
                self.vars.insert(into, Value::String(code));
            }
            "otp.email" => {
                let tls = step
                    .params
                    .get("tls")
                    .and_then(Value::as_bool)
                    .unwrap_or(true);
                let pattern = match step.params.get("pattern") {
                    Some(_) => self.render_raw(step, "pattern")?,
                    None => r"\b(\d{4,8})\b".into(),
                };
                let q = otp::MailQuery {
                    host: self.render(step, "host")?,
                    port: self.num(step, "port", if tls { 993 } else { 143 })? as u16,
                    tls,
                    user: self.render(step, "user")?,
                    password: self.render(step, "password")?,
                    folder: self
                        .opt_render(step, "folder")?
                        .unwrap_or_else(|| "INBOX".into()),
                    from: self.opt_render(step, "from")?,
                    subject: self.opt_render(step, "subject")?,
                    pattern: regex::Regex::new(&pattern)
                        .map_err(|e| StepError::Params(format!("bad pattern: {e}")))?,
                    look_back: Duration::from_secs(self.num(step, "lookBackSec", 60)?),
                    poll: Duration::from_millis(self.num(step, "pollMs", 5000)?),
                    timeout: Duration::from_millis(step.timeout_ms.unwrap_or(120_000)),
                };
                let hit = otp::wait_for_mail(&q).await?;
                let into = self
                    .opt_render(step, "into")?
                    .unwrap_or_else(|| "otp".into());
                self.vars.insert(
                    format!("{into}Mail"),
                    json!({ "from": hit.from, "subject": hit.subject, "date": hit.date }),
                );
                self.vars.insert(into, Value::String(hit.value));
            }
            "otp.smsNumber" => {
                let service = self.render(step, "service")?;
                let api = otp::SmsApi::from(&service)?;
                let key = self.render(step, "apiKey")?;
                let product = self.render(step, "product")?;
                let country = self
                    .opt_render(step, "country")?
                    .unwrap_or_else(|| "any".into());
                let operator = self
                    .opt_render(step, "operator")?
                    .unwrap_or_else(|| "any".into());
                let order = otp::rent_number(&api, &key, &product, &country, &operator).await?;
                let into = self
                    .opt_render(step, "into")?
                    .unwrap_or_else(|| "sms".into());
                self.vars.insert(into, otp::order_json(&service, &order));
            }
            "otp.sms" => {
                let service = self.render(step, "service")?;
                let api = otp::SmsApi::from(&service)?;
                let key = self.render(step, "apiKey")?;
                let id = self.render(step, "id")?;
                let pattern = match step.params.get("pattern") {
                    Some(_) => Some(
                        regex::Regex::new(&self.render_raw(step, "pattern")?)
                            .map_err(|e| StepError::Params(format!("bad pattern: {e}")))?,
                    ),
                    None => None,
                };
                let flag = |k: &str| step.params.get(k).and_then(Value::as_bool).unwrap_or(true);
                let (code, text) = otp::wait_for_sms(
                    &api,
                    &key,
                    &id,
                    pattern.as_ref(),
                    Duration::from_millis(self.num(step, "pollMs", 5000)?),
                    Duration::from_millis(step.timeout_ms.unwrap_or(300_000)),
                    flag("cancelOnTimeout"),
                )
                .await?;
                if flag("finish") {
                    otp::set_done(&api, &key, &id, true).await?;
                }
                let into = self
                    .opt_render(step, "into")?
                    .unwrap_or_else(|| "otp".into());
                self.vars.insert(format!("{into}Text"), Value::String(text));
                self.vars.insert(into, Value::String(code));
            }
            "data.regex" => {
                let input = self.render(step, "input")?;
                let pattern = self.render_raw(step, "pattern")?;
                let into = self.render(step, "into")?;
                let re = regex::Regex::new(&pattern)
                    .map_err(|e| StepError::Params(format!("bad pattern: {e}")))?;
                let default_group = if re.captures_len() > 1 { 1 } else { 0 };
                let group = self.num(step, "group", default_group)? as usize;
                let all = step
                    .params
                    .get("all")
                    .and_then(Value::as_bool)
                    .unwrap_or(false);
                let pick = |c: regex::Captures| c.get(group).map(|m| json!(m.as_str()));
                let value = if all {
                    Value::Array(re.captures_iter(&input).filter_map(pick).collect())
                } else {
                    re.captures(&input).and_then(pick).unwrap_or(Value::Null)
                };
                self.vars.insert(into, value);
            }
            "data.appendFile" => {
                let path = self.path(step)?;
                let text = self.render(step, "text")?;
                if let Some(dir) = path.parent().filter(|d| !d.as_os_str().is_empty()) {
                    weave_schema::private_fs::create_dir_all(dir)
                        .map_err(|e| file_err(&path, e))?;
                }
                use tokio::io::AsyncWriteExt;
                let mut f = tokio::fs::File::from_std(
                    weave_schema::private_fs::append(&path).map_err(|e| file_err(&path, e))?,
                );
                f.write_all(format!("{text}\n").as_bytes())
                    .await
                    .map_err(|e| file_err(&path, e))?;
                f.flush().await.map_err(|e| file_err(&path, e))?;
            }
            "data.readFile" => {
                let path = self.path(step)?;
                let into = self.render(step, "into")?;
                let text = tokio::fs::read_to_string(&path)
                    .await
                    .map_err(|e| file_err(&path, e))?;
                let lines = step
                    .params
                    .get("lines")
                    .and_then(Value::as_bool)
                    .unwrap_or(false);
                let value = if lines {
                    Value::Array(
                        text.lines()
                            .filter(|l| !l.trim().is_empty())
                            .map(|l| json!(l))
                            .collect(),
                    )
                } else {
                    Value::String(text)
                };
                self.vars.insert(into, value);
            }
            "ext.runScript" => {
                // The body runs in the page as an async function of
                // (vars, inputs); a returned object is merged into vars.
                let body = match (step.params.get("script"), self.opt_render(step, "file")?) {
                    (Some(_), _) => self.render_raw(step, "script")?,
                    (None, Some(f)) => {
                        let path = self.script_path(&f)?;
                        tokio::fs::read_to_string(&path)
                            .await
                            .map_err(|e| file_err(&path, e))?
                    }
                    (None, None) => {
                        return Err(StepError::Params("give 'script' or 'file'".into()));
                    }
                };
                let script = format!(
                    "(async (vars, inputs) => {{ {body}\n }})({}, {})",
                    serde_json::to_string(&self.vars).expect("serialises"),
                    serde_json::to_string(&self.inputs).expect("serialises"),
                );
                match self.driver.evaluate(&script).await? {
                    Value::Object(m) => self.vars.extend(m),
                    Value::Null => {}
                    other => {
                        self.vars.insert("scriptResult".into(), other);
                    }
                }
            }
            "page.extract" => {
                let t = self.element(step).await?;
                let into = self.render(step, "into")?;
                let text = self.driver.text(&t).await?;
                self.vars
                    .insert(into, Value::String(text.trim().to_owned()));
            }
            "page.evaluate" => {
                let script = self.render(step, "script")?;
                let value = self.driver.evaluate(&script).await?;
                if step.params.get("into").is_some() {
                    let into = self.render(step, "into")?;
                    self.vars.insert(into, value);
                }
            }
            "page.screenshot" => {
                let path = self.path(step)?;
                let full = step
                    .params
                    .get("fullPage")
                    .and_then(Value::as_bool)
                    .unwrap_or(false);
                self.driver.screenshot(&path, full).await?;
            }
            "page.save" => {
                let fmt = self.render(step, "format")?;
                let format = SaveFormat::parse(&fmt).ok_or_else(|| {
                    StepError::Params(format!("unknown format '{fmt}' (mhtml, html, pdf)"))
                })?;
                let path = self.path(step)?;
                self.driver.save_page(format, &path).await?;
            }
            "data.set" => {
                let name = self.render(step, "name")?;
                let value = match step.params.get("value") {
                    Some(Value::String(s)) => {
                        Value::String(expr::render(s, &self.scope()).map_err(StepError::Expr)?)
                    }
                    Some(v) => v.clone(),
                    None => Value::Null,
                };
                self.vars.insert(name, value);
            }
            "flow.wait" => {
                let ms = self.num(step, "ms", 0)?;
                tokio::time::sleep(Duration::from_millis(ms)).await;
            }
            "flow.if" => {
                let cond = self.render_raw(step, "condition")?;
                let yes = expr::condition(&cond, &self.scope()).map_err(StepError::Expr)?;
                return Ok(Flow::Goto(if yes {
                    step.then.clone()
                } else {
                    step.else_.clone()
                }));
            }
            "flow.loop" => return self.flow_loop(step),
            "flow.forEach" => return self.flow_for_each(step),
            "flow.switch" => {
                let value = self.render(step, "value")?;
                let to = match step.params.get("cases") {
                    Some(Value::Object(cases)) => cases.get(&value).and_then(Value::as_str),
                    _ => return Err(StepError::Params("'cases' must be an object".into())),
                };
                return Ok(Flow::Goto(match to {
                    Some(to) => Some(to.to_owned()),
                    None => step.else_.clone().or_else(|| step.next.clone()),
                }));
            }
            kind if kind.starts_with("data.") && data::handles(kind) => {
                data::exec(self, step).await?;
            }
            "flow.retry" => {
                let counter = self.render(step, "counter")?;
                let max = step.params.get("max").and_then(Value::as_u64).unwrap_or(3);
                let goto = self.render(step, "goto")?;
                let n = self.vars.get(&counter).and_then(Value::as_u64).unwrap_or(0) + 1;
                self.vars.insert(counter, json!(n));
                return Ok(Flow::Goto(if n <= max {
                    Some(goto)
                } else {
                    step.on_exhausted.clone()
                }));
            }
            "flow.end" => {
                let status = match step.params.get("status").and_then(Value::as_str) {
                    Some("error") => RunStatus::Error,
                    _ => RunStatus::Ok,
                };
                let message = match step.params.get("message") {
                    Some(_) => Some(self.render(step, "message")?),
                    None => None,
                };
                return Ok(Flow::End { status, message });
            }
            other => return Err(StepError::NotImplemented(other.to_owned())),
        }
        Ok(next)
    }

    /// Loop bookkeeping shared by `flow.loop` and `flow.forEach`: whether
    /// this visit continues a running loop (the previous step was in its
    /// body) or starts it afresh.
    fn loop_visit(&mut self, step: &Step) -> Result<((usize, String), bool), StepError> {
        if step.body.is_none() {
            return Err(StepError::Params(format!(
                "{} needs a 'body' step",
                step.kind
            )));
        }
        let key = (self.frames.len(), step.id.clone());
        let mem = &mut self.memory;
        let continuing = match mem.stack.iter().position(|k| *k == key) {
            Some(p) => {
                // Loops started inside this one and not finished were left.
                for k in mem.stack.drain(p + 1..) {
                    mem.loops.remove(&k);
                }
                let back_from_body = match (mem.loops.get(&key), &mem.prev) {
                    (Some(state), Some(prev)) => state.body.contains(prev),
                    _ => false,
                };
                if !back_from_body {
                    mem.stack.pop();
                    mem.loops.remove(&key);
                }
                back_from_body
            }
            None => false,
        };
        Ok((key, continuing))
    }

    /// Start a loop afresh.
    fn loop_start(&mut self, step: &Step, key: &(usize, String), items: Option<Vec<Value>>) {
        let body = self.body_steps(step);
        self.memory.loops.insert(
            key.clone(),
            LoopState {
                done: 0,
                items,
                body,
            },
        );
        self.memory.stack.push(key.clone());
    }

    /// A loop is done: forget it and anything started inside it.
    fn loop_end(&mut self, key: &(usize, String)) {
        let mem = &mut self.memory;
        if let Some(p) = mem.stack.iter().position(|k| k == key) {
            for k in mem.stack.drain(p..) {
                mem.loops.remove(&k);
            }
        }
        mem.loops.remove(key);
    }

    /// Steps reachable from the loop's body without passing the loop step.
    fn body_steps(&self, step: &Step) -> HashSet<String> {
        let mut seen = HashSet::new();
        let mut queue: Vec<String> = step.body.iter().cloned().collect();
        while let Some(id) = queue.pop() {
            if id == step.id || !seen.insert(id.clone()) {
                continue;
            }
            let Some(s) = self.scenario.steps.iter().find(|s| s.id == id) else {
                continue;
            };
            queue.extend(s.edges().map(|(_, t)| t.to_owned()));
            if let Some(goto) = s.params.get("goto").and_then(Value::as_str) {
                queue.push(goto.to_owned());
            }
            if let Some(Value::Object(cases)) = s.params.get("cases") {
                queue.extend(cases.values().filter_map(Value::as_str).map(str::to_owned));
            }
        }
        seen
    }

    fn flow_loop(&mut self, step: &Step) -> Result<Flow, StepError> {
        let (key, continuing) = self.loop_visit(step)?;
        if !continuing {
            self.loop_start(step, &key, None);
        }
        let times = match step.params.get("times") {
            None | Some(Value::Null) => None,
            Some(_) => Some(self.num(step, "times", 0)?),
        };
        let cond = match step.params.get("while") {
            None | Some(Value::Null) => None,
            Some(_) => Some(self.render_raw(step, "while")?),
        };
        if times.is_none() && cond.is_none() {
            return Err(StepError::Params(
                "flow.loop needs 'times' or 'while' (or both)".into(),
            ));
        }
        let max = self.num(step, "max", 100_000)?;
        let done = self.memory.loops.get(&key).map_or(0, |s| s.done);
        let mut go = times.is_none_or(|t| done < t);
        if go && let Some(cond) = &cond {
            go = expr::condition(cond, &self.scope()).map_err(StepError::Expr)?;
        }
        if !go {
            self.loop_end(&key);
            return Ok(Flow::Goto(step.next.clone()));
        }
        if done >= max {
            self.loop_end(&key);
            return Err(StepError::Params(format!(
                "loop stopped after {max} iterations ('max')"
            )));
        }
        if let Some(state) = self.memory.loops.get_mut(&key) {
            state.done += 1;
        }
        let counter = self
            .opt_render(step, "counter")?
            .unwrap_or_else(|| "loop".into());
        self.vars.insert(counter, json!(done + 1));
        Ok(Flow::Goto(step.body.clone()))
    }

    fn flow_for_each(&mut self, step: &Step) -> Result<Flow, StepError> {
        let (key, continuing) = self.loop_visit(step)?;
        if !continuing {
            let items = self.items(step)?;
            self.loop_start(step, &key, Some(items));
        }
        let state = self
            .memory
            .loops
            .get_mut(&key)
            .expect("loop state just set");
        let items = state.items.as_deref().unwrap_or_default();
        let Some(item) = items.get(state.done as usize).cloned() else {
            self.loop_end(&key);
            return Ok(Flow::Goto(step.next.clone()));
        };
        let index = state.done;
        state.done += 1;
        let name = self
            .opt_render(step, "as")?
            .unwrap_or_else(|| "item".into());
        let index_name = self
            .opt_render(step, "index")?
            .unwrap_or_else(|| "index".into());
        self.vars.insert(name, item);
        self.vars.insert(index_name, json!(index));
        Ok(Flow::Goto(step.body.clone()))
    }

    /// `flow.forEach` items: a JSON array; `"{{name}}"` naming a list (or an
    /// object, giving `{key, value}` items); other text is split into lines,
    /// or parsed when it is a JSON array.
    fn items(&self, step: &Step) -> Result<Vec<Value>, StepError> {
        let raw = step
            .params
            .get("items")
            .ok_or_else(|| StepError::Params("missing 'items'".into()))?;
        let value = data::typed(self, raw)?;
        Ok(match value {
            Value::Array(a) => a,
            Value::Object(m) => m
                .into_iter()
                .map(|(k, v)| json!({ "key": k, "value": v }))
                .collect(),
            Value::String(s) => match serde_json::from_str::<Value>(s.trim()) {
                Ok(Value::Array(a)) if s.trim_start().starts_with('[') => a,
                _ => s
                    .lines()
                    .map(str::trim)
                    .filter(|l| !l.is_empty())
                    .map(|l| Value::String(l.to_owned()))
                    .collect(),
            },
            Value::Null => Vec::new(),
            Value::Number(n) => {
                let n = n.as_u64().unwrap_or(0);
                (1..=n).map(|i| json!(i)).collect()
            }
            other => vec![other],
        })
    }

    /// An optional param, rendered.
    fn opt_render(&self, step: &Step, key: &str) -> Result<Option<String>, StepError> {
        match step.params.get(key) {
            None | Some(Value::Null) => Ok(None),
            Some(_) => self.render(step, key).map(Some),
        }
    }

    /// A numeric param (a number, or a template that renders to one).
    fn num(&self, step: &Step, key: &str, default: u64) -> Result<u64, StepError> {
        match step.params.get(key) {
            None | Some(Value::Null) => Ok(default),
            Some(Value::Number(n)) => n
                .as_u64()
                .ok_or_else(|| StepError::Params(format!("'{key}' must be a whole number"))),
            Some(_) => {
                let s = self.render(step, key)?;
                s.trim()
                    .parse()
                    .map_err(|_| StepError::Params(format!("'{key}' is not a number: {s}")))
            }
        }
    }

    /// A number that may be negative or fractional (pixels, offsets).
    fn signed(&self, step: &Step, key: &str, default: f64) -> Result<f64, StepError> {
        match step.params.get(key) {
            None | Some(Value::Null) => Ok(default),
            Some(Value::Number(n)) => n
                .as_f64()
                .ok_or_else(|| StepError::Params(format!("'{key}' must be a number"))),
            Some(_) => {
                let s = self.render(step, key)?;
                s.trim()
                    .parse()
                    .map_err(|_| StepError::Params(format!("'{key}' is not a number: {s}")))
            }
        }
    }

    fn render_value(&self, v: &Value) -> Result<String, StepError> {
        match v {
            Value::String(s) => expr::render(s, &self.scope()).map_err(StepError::Expr),
            other => Ok(other.to_string()),
        }
    }

    /// A script file: relative to the scenario folder when there is one.
    fn script_path(&self, p: &str) -> Result<PathBuf, StepError> {
        let path = weave_schema::paths::expand_tilde(p);
        if path.is_relative()
            && let Some(dir) = &self.env.scenario_dir
        {
            let candidate = self
                .files()
                .check(&dir.join(&path))
                .map_err(StepError::Params)?;
            if candidate.exists() {
                return Ok(candidate);
            }
        }
        self.resolve_path(p)
    }

    /// Only calls by name may cross scenario folders without a file grant.
    fn called_path(&self, name: &str) -> Result<PathBuf, StepError> {
        if name.ends_with(".json") {
            let path = weave_schema::paths::expand_tilde(name);
            let path = self
                .env
                .scenarios_dir
                .as_ref()
                .unwrap_or(&self.out_dir)
                .join(path);
            return self.files().check(&path).map_err(StepError::Params);
        }
        if name.contains(['\\', ':'])
            || name
                .split('/')
                .any(|part| part.is_empty() || part.starts_with('.'))
        {
            return Err(StepError::Params(format!("bad scenario name '{name}'")));
        }
        let dir = self.env.scenarios_dir.as_ref().ok_or_else(|| {
            StepError::Params("no scenario folder known here; give a path ending in .json".into())
        })?;
        files::within(dir, &dir.join(format!("{name}.scenario.json"))).map_err(StepError::Params)
    }

    /// Request params shared by `net.httpRequest` and `net.download`.
    fn request(&self, step: &Step) -> Result<net::Request, StepError> {
        let url = self.render(step, "url")?;
        let method = self
            .opt_render(step, "method")?
            .unwrap_or_else(|| "GET".into());
        let mut headers = Vec::new();
        if let Some(Value::Object(h)) = step.params.get("headers") {
            for (k, v) in h {
                headers.push((k.clone(), self.render_value(v)?));
            }
        }
        let body = match step.params.get("body") {
            None | Some(Value::Null) => None,
            Some(Value::String(s)) => Some(net::Body::Text(
                expr::render(s, &self.scope()).map_err(StepError::Expr)?,
            )),
            Some(v) => Some(net::Body::Json(self.render_json(v)?)),
        };
        let as_browser = step
            .params
            .get("asBrowser")
            .and_then(Value::as_bool)
            .unwrap_or(true);
        Ok(net::Request {
            url,
            method,
            headers,
            body,
            as_browser,
            timeout: Duration::from_millis(step.timeout_ms.unwrap_or(60_000)),
        })
    }

    /// Render templates inside every string of a JSON value.
    fn render_json(&self, v: &Value) -> Result<Value, StepError> {
        Ok(match v {
            Value::String(s) => {
                Value::String(expr::render(s, &self.scope()).map_err(StepError::Expr)?)
            }
            Value::Array(a) => Value::Array(
                a.iter()
                    .map(|x| self.render_json(x))
                    .collect::<Result<_, _>>()?,
            ),
            Value::Object(m) => Value::Object(
                m.iter()
                    .map(|(k, x)| Ok((k.clone(), self.render_json(x)?)))
                    .collect::<Result<_, StepError>>()?,
            ),
            other => other.clone(),
        })
    }

    /// A param read as written, without template rendering.
    fn render_raw(&self, step: &Step, key: &str) -> Result<String, StepError> {
        step.params
            .get(key)
            .and_then(Value::as_str)
            .map(str::to_owned)
            .ok_or_else(|| StepError::Params(format!("'{key}' must be a string")))
    }
}
