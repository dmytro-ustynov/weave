//! MCP server: the same capabilities as the REST API, as tools an AI agent
//! can call, plus resources (schemas, scenarios, runs and their logs,
//! files). Served over stdio (`weave mcp`) and Streamable HTTP (`/mcp`).
//!
//! Tool results are structured: `structuredContent` holds a JSON object that
//! follows the tool's output schema, and the text content repeats it.
//! Over HTTP, an API key's scopes decide which tools a client sees and may
//! call; stdio is local and may do everything.

use std::sync::Arc;
use std::time::Duration;

use base64::Engine;
use rmcp::handler::server::router::tool::ToolRouter;
use rmcp::handler::server::tool::ToolCallContext;
use rmcp::handler::server::wrapper::Parameters;
use rmcp::model::{
    CallToolRequestParams, CallToolResponse, CallToolResult, ContentBlock, Implementation,
    JsonObject, ListResourceTemplatesResult, ListResourcesResult, ListToolsResult,
    PaginatedRequestParams, ReadResourceRequestParams, ReadResourceResponse, ReadResourceResult,
    Resource, ResourceContents, ResourceTemplate, ServerCapabilities, ServerConfig,
};
use rmcp::service::RequestContext;
use rmcp::transport::streamable_http_server::session::local::LocalSessionManager;
use rmcp::transport::streamable_http_server::{StreamableHttpServerConfig, StreamableHttpService};
use rmcp::{
    ErrorData, RoleServer, ServerHandler, ServiceExt, schemars, tool, tool_handler, tool_router,
};
use serde::Deserialize;
use serde_json::{Value, json};
use weave_schema::Profile;

use crate::app::{App, AppError, DebugControl, DebugRequest, FileRoot, RunRequest, SessionRequest};
use crate::auth::{Grant, Scope};

const INSTRUCTIONS: &str = "Weave runs browser automation scenarios stored as JSON files. \
Typical flow: call get_scenario_schema and list_step_types, explore a site live with \
open_session + session_step (each step returns a page snapshot with CSS selectors for \
clickable elements), then save what worked with write_scenario and execute it with \
run_scenario. Read results with get_run or the weave://runs/{id}/log resource. \
Scenarios are deterministic and run without an LLM once saved.";

#[derive(Clone)]
pub struct WeaveMcp {
    app: App,
    tool_router: ToolRouter<Self>,
}

/// A structured result: objects as they are, anything else under `key`.
fn ok_as(key: &str, v: impl serde::Serialize) -> Result<CallToolResult, ErrorData> {
    let v = serde_json::to_value(v).unwrap_or_else(|e| json!({ "error": e.to_string() }));
    Ok(CallToolResult::structured(if v.is_object() {
        v
    } else {
        json!({ key: v })
    }))
}

fn ok_json(v: impl serde::Serialize) -> Result<CallToolResult, ErrorData> {
    ok_as("result", v)
}

/// App errors become tool errors the agent can read and react to.
fn tool_err(e: AppError) -> Result<CallToolResult, ErrorData> {
    let body = match &e {
        AppError::Invalid(issues) => json!({ "error": e.to_string(), "issues": issues }),
        _ => json!({ "error": e.to_string() }),
    };
    Ok(CallToolResult::structured_error(body))
}

macro_rules! try_app {
    ($e:expr) => {
        match $e {
            Ok(v) => v,
            Err(e) => return tool_err(e),
        }
    };
}

/// Output schemas: the main fields of each result. Results may carry more.
mod out {
    use super::*;

    fn obj(props: Value, required: &[&str]) -> Arc<JsonObject> {
        let v = json!({
            "type": "object",
            "properties": props,
            "required": required,
            "additionalProperties": true,
        });
        match v {
            Value::Object(m) => Arc::new(m),
            _ => unreachable!(),
        }
    }

    fn list_of(key: &str, item: Value) -> Arc<JsonObject> {
        obj(json!({ key: { "type": "array", "items": item } }), &[key])
    }

    fn any_obj() -> Value {
        json!({ "type": "object" })
    }

    pub fn run_props() -> Value {
        json!({
            "id": { "type": "string" },
            "scenario": { "type": "string" },
            "state": { "type": "string", "enum": ["running", "finished", "cancelled"] },
            "startedAt": { "type": "integer", "description": "Unix seconds" },
            "finishedAt": { "type": "integer" },
            "jobsTotal": { "type": "integer" },
            "jobsDone": { "type": "integer" },
            "threads": { "type": "integer" },
            "paused": { "type": "boolean" },
            "stats": { "type": "object", "description": "started, running, ok, failed" },
            "summary": { "type": "object", "description": "jobs, ok, failed, ms" },
            "results": {
                "type": "array",
                "description": "One entry per job: index, status (ok/error), message, ms, outDir, report {status, message, variables, events}",
                "items": { "type": "object" }
            },
            "outDir": { "type": "string" }
        })
    }

    pub fn run() -> Arc<JsonObject> {
        obj(run_props(), &["id", "scenario", "state"])
    }

    pub fn runs() -> Arc<JsonObject> {
        list_of("runs", any_obj())
    }

    pub fn scenarios() -> Arc<JsonObject> {
        list_of(
            "scenarios",
            json!({ "type": "object", "properties": { "name": { "type": "string" }, "title": { "type": "string" } } }),
        )
    }

    pub fn scenario() -> Arc<JsonObject> {
        obj(
            json!({
                "formatVersion": { "type": "integer" },
                "name": { "type": "string" },
                "start": { "type": "string" },
                "steps": { "type": "array", "items": any_obj() },
            }),
            &["formatVersion", "name", "start", "steps"],
        )
    }

    pub fn schema() -> Arc<JsonObject> {
        obj(json!({ "$schema": { "type": "string" } }), &[])
    }

    pub fn step_types() -> Arc<JsonObject> {
        obj(
            json!({
                "stepTypes": { "type": "array", "items": { "type": "object", "properties": {
                    "type": { "type": "string" }, "summary": { "type": "string" },
                    "params": { "type": "array", "items": any_obj() },
                    "branches": { "type": "array", "items": { "type": "string" } },
                    "terminal": { "type": "boolean" } } } },
                "targets": { "type": "string" },
                "templates": { "type": "string" },
                "conditions": { "type": "string" },
            }),
            &["stepTypes"],
        )
    }

    pub fn saved() -> Arc<JsonObject> {
        obj(
            json!({ "saved": { "type": "string" }, "warnings": { "type": "array", "items": any_obj() } }),
            &["saved"],
        )
    }

    pub fn validation() -> Arc<JsonObject> {
        obj(
            json!({ "valid": { "type": "boolean" }, "issues": { "type": "array", "items": any_obj() } }),
            &["valid", "issues"],
        )
    }

    pub fn done(key: &str) -> Arc<JsonObject> {
        obj(json!({ key: { "type": "string" } }), &[key])
    }

    pub fn profiles() -> Arc<JsonObject> {
        list_of("profiles", any_obj())
    }

    pub fn profile() -> Arc<JsonObject> {
        obj(json!({ "id": { "type": "string" } }), &["id"])
    }

    pub fn presets() -> Arc<JsonObject> {
        list_of("presets", any_obj())
    }

    pub fn schedules() -> Arc<JsonObject> {
        list_of("schedules", any_obj())
    }

    pub fn names(key: &str) -> Arc<JsonObject> {
        list_of(key, json!({ "type": "string" }))
    }

    pub fn files() -> Arc<JsonObject> {
        list_of(
            "files",
            json!({ "type": "object", "properties": {
                "name": { "type": "string" }, "path": { "type": "string" },
                "dir": { "type": "boolean" }, "size": { "type": "integer" } } }),
        )
    }

    pub fn file() -> Arc<JsonObject> {
        obj(
            json!({
                "root": { "type": "string" }, "path": { "type": "string" },
                "size": { "type": "integer" },
                "text": { "type": "string", "description": "The file as text, when it is text" },
                "base64": { "type": "string", "description": "The bytes, for small binary files" },
            }),
            &["root", "path", "size"],
        )
    }

    pub fn system() -> Arc<JsonObject> {
        obj(
            json!({ "maxBrowsers": { "type": ["integer", "null"] }, "browsersInUse": { "type": "integer" } }),
            &[],
        )
    }

    pub fn previews() -> Arc<JsonObject> {
        list_of("jobs", any_obj())
    }

    pub fn session() -> Arc<JsonObject> {
        obj(
            json!({ "sessionId": { "type": "string" }, "snapshot": any_obj(), "variables": any_obj() }),
            &[],
        )
    }

    pub fn debug() -> Arc<JsonObject> {
        obj(
            json!({ "id": { "type": "string" }, "state": { "type": "string" }, "current": { "type": "string" }, "variables": any_obj() }),
            &[],
        )
    }

    pub fn object() -> Arc<JsonObject> {
        obj(json!({}), &[])
    }
}

/// The scope each tool needs over HTTP.
fn tool_scope(name: &str) -> Scope {
    match name {
        "run_scenario" | "cancel_run" | "control_run" | "run_schedule_now" | "open_session"
        | "session_step" | "session_snapshot" | "start_recording" | "stop_recording"
        | "test_target" | "debug_start" | "debug_step" | "debug_continue" | "debug_goto"
        | "close_session" => Scope::Run,
        "write_scenario" | "delete_scenario" | "write_schedule" | "delete_schedule"
        | "create_profile" | "install_browser" | "remove_browser" | "write_file" => Scope::Write,
        "set_secret" | "delete_secret" => Scope::Admin,
        _ => Scope::Read,
    }
}

/// Who is calling: the grant the HTTP layer found, or everything over stdio.
fn grant_of(ctx: &RequestContext<RoleServer>) -> Grant {
    match ctx.extensions.get::<axum::http::request::Parts>() {
        Some(parts) => parts
            .extensions
            .get::<Grant>()
            .cloned()
            .unwrap_or_else(|| Grant {
                scopes: Default::default(),
                key: None,
            }),
        None => Grant::full(),
    }
}

#[derive(Debug, Deserialize, schemars::JsonSchema)]
pub struct NameArg {
    /// Scenario or schedule name (file name without the extension).
    pub name: String,
}

#[derive(Debug, Deserialize, schemars::JsonSchema)]
pub struct WriteScenarioArgs {
    /// Scenario name to save under (letters, digits, '-', '_', '.').
    pub name: String,
    /// The whole scenario object, following get_scenario_schema.
    pub scenario: Value,
}

#[derive(Debug, Deserialize, schemars::JsonSchema)]
pub struct ValidateArgs {
    /// The scenario object to check.
    pub scenario: Value,
}

#[derive(Debug, Deserialize, schemars::JsonSchema)]
#[serde(rename_all = "camelCase")]
pub struct RunArgs {
    #[serde(flatten)]
    pub request: RunRequest,
    /// Seconds to wait for the run to finish before returning (default 60, max 600).
    /// Use get_run to check on longer runs.
    #[serde(default)]
    pub wait_seconds: Option<u64>,
}

#[derive(Debug, Deserialize, schemars::JsonSchema)]
#[serde(rename_all = "camelCase")]
pub struct RunIdArg {
    pub run_id: String,
    /// Seconds to wait for the run to finish (default 0).
    #[serde(default)]
    pub wait_seconds: Option<u64>,
}

#[derive(Debug, Deserialize, schemars::JsonSchema)]
#[serde(rename_all = "camelCase")]
pub struct ListRunsArgs {
    /// Only runs of this scenario.
    #[serde(default)]
    pub scenario: Option<String>,
    /// Most runs to return (default 50).
    #[serde(default)]
    pub limit: Option<usize>,
}

#[derive(Debug, Deserialize, schemars::JsonSchema)]
#[serde(rename_all = "camelCase")]
pub struct ControlRunArgs {
    pub run_id: String,
    /// pause (no new jobs start), resume, stop (end once running jobs finish),
    /// cancel (close browsers now), or update (threads / priority only).
    pub action: String,
    /// New number of browsers at once.
    #[serde(default)]
    pub threads: Option<usize>,
    /// New priority; higher runs get free browsers first.
    #[serde(default)]
    pub priority: Option<i64>,
}

#[derive(Debug, Deserialize, schemars::JsonSchema)]
#[serde(rename_all = "camelCase")]
pub struct SystemArgs {
    /// Set the most browsers open at once across all runs (0: no limit).
    /// Leave out to only read.
    #[serde(default)]
    pub max_browsers: Option<usize>,
}

#[derive(Debug, Deserialize, schemars::JsonSchema)]
#[serde(rename_all = "camelCase")]
pub struct SessionStepArgs {
    pub session_id: String,
    /// One scenario step, e.g. {"type":"input.click","params":{"target":{"css":"#submit"}}}.
    /// `id` is optional. Results of page.extract / page.evaluate land in variables.
    pub step: Value,
}

#[derive(Debug, Deserialize, schemars::JsonSchema)]
#[serde(rename_all = "camelCase")]
pub struct TestTargetArgs {
    pub session_id: String,
    /// A step target: "#css", "xpath=//a", {"text": "Sign in"}, {"role": "button", "name": "Save"},
    /// {"label": "Email"}, {"any": [..fallbacks..]}, plus "frame" (an iframe target) and "nth".
    pub target: Value,
}

#[derive(Debug, Deserialize, schemars::JsonSchema)]
#[serde(rename_all = "camelCase")]
pub struct SessionIdArg {
    pub session_id: String,
}

#[derive(Debug, Deserialize, schemars::JsonSchema)]
#[serde(rename_all = "camelCase")]
pub struct DebugArgs {
    /// Id returned by debug_start.
    pub session_id: String,
    #[serde(flatten)]
    pub control: DebugControl,
}

#[derive(Debug, Deserialize, schemars::JsonSchema)]
pub struct InstallBrowserArgs {
    /// stable, beta, dev, canary, a milestone like 131, or a full version.
    pub version: String,
}

#[derive(Debug, Deserialize, schemars::JsonSchema)]
pub struct WriteScheduleArgs {
    /// Schedule name (letters, digits, '-', '_', '.').
    pub name: String,
    pub schedule: Value,
}

#[derive(Debug, Deserialize, schemars::JsonSchema)]
pub struct CreateProfileArgs {
    /// Full profile manifest: {"id": "...", "tags": [...], "fingerprint": {...}, "proxy": {"url": "..."}}.
    pub profile: Value,
}

#[derive(Debug, Deserialize, schemars::JsonSchema)]
pub struct IdArg {
    /// Profile id.
    pub id: String,
}

#[derive(Debug, Deserialize, schemars::JsonSchema)]
pub struct ListFilesArgs {
    /// scenarios (scenarios with their scripts and data), data (your data files) or out (run output, read-only).
    pub root: FileRoot,
    /// Folder inside the root, e.g. "shop" or "run-123/job-0"; empty for the top.
    #[serde(default)]
    pub dir: String,
}

#[derive(Debug, Deserialize, schemars::JsonSchema)]
pub struct FileArgs {
    pub root: FileRoot,
    /// Path inside the root, e.g. "run-123/job-0/result.csv".
    pub path: String,
}

#[derive(Debug, Deserialize, schemars::JsonSchema)]
pub struct WriteFileArgs {
    /// scenarios or data (out is read-only).
    pub root: FileRoot,
    /// Path inside the root; scripts (.js), data (.csv, .txt, .json, .md) and the like.
    pub path: String,
    /// The whole new content.
    pub text: String,
    /// Replace an existing file (default false).
    #[serde(default)]
    pub overwrite: bool,
}

#[derive(Debug, Deserialize, schemars::JsonSchema)]
#[serde(rename_all = "camelCase")]
pub struct JobPreviewArgs {
    pub run_id: String,
    /// Job number, from run_previews.
    pub job: usize,
}

#[derive(Debug, Deserialize, schemars::JsonSchema)]
pub struct VersionArg {
    /// Installed version, e.g. 131.0.6778.204.
    pub version: String,
}

#[derive(Debug, Deserialize, schemars::JsonSchema)]
pub struct SetSecretArgs {
    /// Secret name, used as {{secret:name}}.
    pub name: String,
    pub value: String,
}

#[derive(Debug, Deserialize, schemars::JsonSchema)]
pub struct SecretNameArg {
    pub name: String,
}

/// Largest file read_file returns.
const MAX_READ: usize = 2 << 20;

#[tool_router]
impl WeaveMcp {
    pub fn new(app: App) -> Self {
        Self {
            app,
            tool_router: Self::tool_router(),
        }
    }

    // ---- scenarios ----

    #[tool(
        description = "JSON Schema of scenario files. Read this before writing a scenario.",
        output_schema = out::schema()
    )]
    async fn get_scenario_schema(&self) -> Result<CallToolResult, ErrorData> {
        ok_json(
            serde_json::from_str::<Value>(&weave_schema::scenario_json_schema())
                .unwrap_or_default(),
        )
    }

    #[tool(
        description = "JSON Schema of browser profile manifests (create_profile).",
        output_schema = out::schema()
    )]
    async fn get_profile_schema(&self) -> Result<CallToolResult, ErrorData> {
        ok_json(
            serde_json::from_str::<Value>(&weave_schema::profile_json_schema()).unwrap_or_default(),
        )
    }

    #[tool(
        description = "Every step type: what it does, its params (required or not, with help) and extra branch edges.",
        output_schema = out::step_types()
    )]
    async fn list_step_types(&self) -> Result<CallToolResult, ErrorData> {
        ok_json(json!({
            "stepTypes": weave_schema::steps::catalogue_json(),
            "targets": "Element targets: a CSS string, \"xpath=//...\", {\"text\": \"Sign in\"}, {\"role\": \"button\", \"name\": \"Save\"}, {\"label\": \"Email\"}, {\"any\": [fallbacks]}, plus \"frame\" and \"nth\". Element steps wait up to 10 s (timeoutMs) for their target.",
            "templates": "Use {{inputs.name}}, {{vars.name}} or {{name}} inside string params; built-ins: {{run.job}}, {{run.attempt}}, {{run.id}}, {{run.profile}}, {{now}}, {{today}}, {{lastError}}.",
            "conditions": "flow.if condition: `a == b`, `a != b`, `a contains 'x'`, `n > 3`, or a single name for truthiness.",
        }))
    }

    #[tool(
        description = "List saved scenarios with their titles, step counts and inputs.",
        output_schema = out::scenarios()
    )]
    async fn list_scenarios(&self) -> Result<CallToolResult, ErrorData> {
        ok_as("scenarios", try_app!(self.app.list_scenarios()))
    }

    #[tool(description = "Read one saved scenario.", output_schema = out::scenario())]
    async fn get_scenario(
        &self,
        Parameters(a): Parameters<NameArg>,
    ) -> Result<CallToolResult, ErrorData> {
        ok_json(try_app!(self.app.get_scenario(&a.name)))
    }

    #[tool(
        description = "What belongs to a scenario: script files, scenarios it calls, inputs, its files, result files and recent runs, schedules.",
        output_schema = out::object()
    )]
    async fn scenario_overview(
        &self,
        Parameters(a): Parameters<NameArg>,
    ) -> Result<CallToolResult, ErrorData> {
        ok_json(try_app!(self.app.scenario_overview(&a.name)))
    }

    #[tool(
        description = "Validate and save a scenario. Refused with a list of issues if it has errors.",
        output_schema = out::saved()
    )]
    async fn write_scenario(
        &self,
        Parameters(a): Parameters<WriteScenarioArgs>,
    ) -> Result<CallToolResult, ErrorData> {
        let warnings = try_app!(self.app.put_scenario(&a.name, a.scenario));
        ok_json(json!({ "saved": a.name, "warnings": warnings }))
    }

    #[tool(description = "Delete a saved scenario file.", output_schema = out::done("deleted"))]
    async fn delete_scenario(
        &self,
        Parameters(a): Parameters<NameArg>,
    ) -> Result<CallToolResult, ErrorData> {
        try_app!(self.app.delete_scenario(&a.name));
        ok_json(json!({ "deleted": a.name }))
    }

    #[tool(
        description = "Check a scenario without saving it. Returns errors and warnings per step.",
        output_schema = out::validation()
    )]
    async fn validate_scenario(
        &self,
        Parameters(a): Parameters<ValidateArgs>,
    ) -> Result<CallToolResult, ErrorData> {
        // A scenario that doesn't even parse is invalid, not a failed call.
        let issues = match self.app.validate_json(a.scenario) {
            Ok(issues) => serde_json::to_value(issues).unwrap_or_default(),
            Err(AppError::Invalid(issues)) => serde_json::to_value(issues).unwrap_or_default(),
            Err(e) => json!([{ "severity": "error", "message": e.to_string() }]),
        };
        let valid = !issues
            .as_array()
            .is_some_and(|a| a.iter().any(|i| i["severity"] == "error"));
        ok_json(json!({ "valid": valid, "issues": issues }))
    }

    // ---- runs ----

    #[tool(
        description = "Run a saved (scenario) or inline (scenarioJson) scenario in real browsers. \
        `jobs` runs it once per entry in parallel; `profiles` or `tag` choose browser identities; \
        untilOk keeps starting jobs until that many succeed. Waits up to waitSeconds, then returns \
        the run record with per-job variables and errors. The weave://runs/{id}/log resource has a readable log.",
        output_schema = out::run()
    )]
    async fn run_scenario(
        &self,
        Parameters(a): Parameters<RunArgs>,
    ) -> Result<CallToolResult, ErrorData> {
        let rec = try_app!(self.app.start_run(a.request));
        let wait = Duration::from_secs(a.wait_seconds.unwrap_or(60).min(600));
        ok_json(try_app!(self.app.wait_run(&rec.id, wait).await))
    }

    #[tool(
        description = "Status and results of a run, also of earlier runs from the run history. waitSeconds waits for a running one to finish.",
        output_schema = out::run()
    )]
    async fn get_run(
        &self,
        Parameters(a): Parameters<RunIdArg>,
    ) -> Result<CallToolResult, ErrorData> {
        let wait = Duration::from_secs(a.wait_seconds.unwrap_or(0).min(600));
        if wait.is_zero() || self.app.get_run(&a.run_id).is_err() {
            return ok_json(try_app!(self.app.find_run(&a.run_id).await));
        }
        ok_json(try_app!(self.app.wait_run(&a.run_id, wait).await))
    }

    #[tool(
        description = "Recent runs, newest first, without per-job details: running ones with live counters \
        (started, running, ok, failed), then finished ones from the run history.",
        output_schema = out::runs()
    )]
    async fn list_runs(
        &self,
        Parameters(a): Parameters<ListRunsArgs>,
    ) -> Result<CallToolResult, ErrorData> {
        ok_as(
            "runs",
            self.app
                .list_runs(a.scenario.as_deref(), a.limit.unwrap_or(50).min(1000))
                .await,
        )
    }

    #[tool(description = "Stop a running run at once, closing its browsers.", output_schema = out::run())]
    async fn cancel_run(
        &self,
        Parameters(a): Parameters<RunIdArg>,
    ) -> Result<CallToolResult, ErrorData> {
        ok_json(try_app!(self.app.cancel_run(&a.run_id)))
    }

    #[tool(
        description = "Control a running run: pause, resume, stop (after running jobs), cancel (now), \
        or update its threads and priority. Returns the run with live counters.",
        output_schema = out::run()
    )]
    async fn control_run(
        &self,
        Parameters(a): Parameters<ControlRunArgs>,
    ) -> Result<CallToolResult, ErrorData> {
        let id = &a.run_id;
        let res = match a.action.as_str() {
            "pause" => self.app.pause_run(id),
            "resume" => self.app.resume_run(id),
            "stop" => self.app.stop_run(id),
            "cancel" => self.app.cancel_run(id),
            "update" => self.app.update_run(
                id,
                crate::app::RunUpdate {
                    threads: a.threads,
                    priority: a.priority,
                },
            ),
            other => Err(AppError::BadRequest(format!(
                "unknown action '{other}' (pause, resume, stop, cancel, update)"
            ))),
        };
        ok_json(try_app!(res))
    }

    #[tool(
        description = "Running jobs of a run, each with the step it is on and whether a preview picture is ready (job_preview).",
        output_schema = out::previews()
    )]
    async fn run_previews(
        &self,
        Parameters(a): Parameters<RunIdArg>,
    ) -> Result<CallToolResult, ErrorData> {
        ok_as("jobs", try_app!(self.app.run_previews(&a.run_id)))
    }

    #[tool(description = "A small JPEG of what a running job's browser shows now.")]
    async fn job_preview(
        &self,
        Parameters(a): Parameters<JobPreviewArgs>,
    ) -> Result<CallToolResult, ErrorData> {
        let jpeg = try_app!(self.app.job_preview(&a.run_id, a.job));
        let data = base64::engine::general_purpose::STANDARD.encode(jpeg);
        Ok(CallToolResult::success(vec![ContentBlock::image(
            data,
            "image/jpeg",
        )]))
    }

    #[tool(
        description = "Machine load (free memory, CPU) and the browser limit shared by all runs. \
        Pass maxBrowsers to change the limit (0: none; needs the admin scope).",
        output_schema = out::system()
    )]
    async fn system(
        &self,
        Parameters(a): Parameters<SystemArgs>,
    ) -> Result<CallToolResult, ErrorData> {
        ok_json(match a.max_browsers {
            Some(n) => self.app.set_max_browsers(Some(n)),
            None => self.app.system(),
        })
    }

    // ---- profiles, schedules, secrets, browsers ----

    #[tool(description = "List browser profiles (identity: cookies, fingerprint, proxy).", output_schema = out::profiles())]
    async fn list_profiles(&self) -> Result<CallToolResult, ErrorData> {
        ok_as("profiles", try_app!(self.app.list_profiles()))
    }

    #[tool(description = "Read one profile's manifest.", output_schema = out::profile())]
    async fn get_profile(
        &self,
        Parameters(a): Parameters<IdArg>,
    ) -> Result<CallToolResult, ErrorData> {
        ok_json(try_app!(self.app.get_profile(&a.id)))
    }

    #[tool(
        description = "List fingerprint presets (believable Mac, Windows and Linux Chrome machines). \
        Use one in create_profile as fingerprint.preset; the rest of the fingerprint is filled in.",
        output_schema = out::presets()
    )]
    async fn list_fingerprint_presets(&self) -> Result<CallToolResult, ErrorData> {
        ok_as("presets", self.app.fingerprint_presets())
    }

    #[tool(
        description = "Create a browser profile. Pass the manifest, e.g. \
        {\"id\":\"acc-1\",\"fingerprint\":{\"preset\":\"mac-chrome\",\"locale\":\"en-US\",\"timezone\":\"America/New_York\"},\"proxy\":{\"url\":\"http://user:pass@host:port\"}}. \
        Returns the saved manifest with the preset expanded.",
        output_schema = out::profile()
    )]
    async fn create_profile(
        &self,
        Parameters(a): Parameters<CreateProfileArgs>,
    ) -> Result<CallToolResult, ErrorData> {
        let profile: Profile = match serde_json::from_value(a.profile) {
            Ok(p) => p,
            Err(e) => return tool_err(AppError::BadRequest(e.to_string())),
        };
        ok_json(try_app!(self.app.create_profile(profile)))
    }

    #[tool(description = "List schedules with their timing, next and last run.", output_schema = out::schedules())]
    async fn list_schedules(&self) -> Result<CallToolResult, ErrorData> {
        ok_as("schedules", try_app!(self.app.list_schedules()))
    }

    #[tool(description = "Read one schedule.", output_schema = out::object())]
    async fn get_schedule(
        &self,
        Parameters(a): Parameters<NameArg>,
    ) -> Result<CallToolResult, ErrorData> {
        ok_json(try_app!(self.app.get_schedule(&a.name)))
    }

    #[tool(
        description = "Create or replace a schedule. `schedule` is e.g. \
        {\"cron\":\"0 9 * * 1-5\",\"run\":{\"scenario\":\"form\",\"tag\":\"shop\",\"inputs\":{}}} \
        or {\"everyMinutes\":30,\"run\":{...}}; optional jobsCsv, enabled, skipIfRunning. Cron is local time. \
        Returns the next start times.",
        output_schema = out::names("nextRuns")
    )]
    async fn write_schedule(
        &self,
        Parameters(a): Parameters<WriteScheduleArgs>,
    ) -> Result<CallToolResult, ErrorData> {
        ok_as(
            "nextRuns",
            try_app!(self.app.put_schedule(&a.name, a.schedule)),
        )
    }

    #[tool(description = "Delete a schedule.", output_schema = out::done("deleted"))]
    async fn delete_schedule(
        &self,
        Parameters(a): Parameters<NameArg>,
    ) -> Result<CallToolResult, ErrorData> {
        try_app!(self.app.delete_schedule(&a.name));
        ok_json(json!({ "deleted": a.name }))
    }

    #[tool(description = "Start a schedule's run right now. Returns the run (see get_run).", output_schema = out::run())]
    async fn run_schedule_now(
        &self,
        Parameters(a): Parameters<NameArg>,
    ) -> Result<CallToolResult, ErrorData> {
        ok_json(try_app!(self.app.run_schedule(&a.name)))
    }

    #[tool(
        description = "Names of stored secrets. Use them in scenarios and profile proxies as {{secret:name}}; values are never shown.",
        output_schema = out::names("secrets")
    )]
    async fn list_secret_names(&self) -> Result<CallToolResult, ErrorData> {
        ok_as("secrets", try_app!(self.app.secret_names()))
    }

    #[tool(description = "Store a secret (admin scope). The value is never returned by any tool.", output_schema = out::done("saved"))]
    async fn set_secret(
        &self,
        Parameters(a): Parameters<SetSecretArgs>,
    ) -> Result<CallToolResult, ErrorData> {
        try_app!(self.app.set_secret(&a.name, &a.value));
        ok_json(json!({ "saved": a.name }))
    }

    #[tool(description = "Delete a secret (admin scope).", output_schema = out::done("deleted"))]
    async fn delete_secret(
        &self,
        Parameters(a): Parameters<SecretNameArg>,
    ) -> Result<CallToolResult, ErrorData> {
        try_app!(self.app.delete_secret(&a.name));
        ok_json(json!({ "deleted": a.name }))
    }

    #[tool(
        description = "Installed pinned browser builds (Chrome for Testing) that profiles can use via browser.version, and downloads in progress.",
        output_schema = out::object()
    )]
    async fn list_browsers(&self) -> Result<CallToolResult, ErrorData> {
        ok_json(self.app.browsers())
    }

    #[tool(
        description = "Download a Chrome for Testing build so profiles can pin it (browser.version in the profile manifest). About 150 MB; waits until done.",
        output_schema = out::object()
    )]
    async fn install_browser(
        &self,
        Parameters(args): Parameters<InstallBrowserArgs>,
    ) -> Result<CallToolResult, ErrorData> {
        let started = try_app!(self.app.install_browser(&args.version));
        ok_json(try_app!(self.app.wait_install(&started.requested).await))
    }

    #[tool(description = "Remove an installed browser build.", output_schema = out::done("removed"))]
    async fn remove_browser(
        &self,
        Parameters(a): Parameters<VersionArg>,
    ) -> Result<CallToolResult, ErrorData> {
        try_app!(self.app.remove_browser(&a.version));
        ok_json(json!({ "removed": a.version }))
    }

    // ---- files ----

    #[tool(
        description = "List a folder: scenarios (scenario files, scripts, data), data (your data files) or out (what runs wrote: run-<id>/job-<n>/...).",
        output_schema = out::files()
    )]
    async fn list_files(
        &self,
        Parameters(a): Parameters<ListFilesArgs>,
    ) -> Result<CallToolResult, ErrorData> {
        ok_as("files", try_app!(self.app.list_files(a.root, &a.dir)))
    }

    #[tool(
        description = "Read a file from scenarios, data or out: text as text, small pictures as images, other small files as base64 (up to 2 MB).",
        output_schema = out::file()
    )]
    async fn read_file(
        &self,
        Parameters(a): Parameters<FileArgs>,
    ) -> Result<CallToolResult, ErrorData> {
        let bytes = try_app!(self.app.read_file(a.root, &a.path));
        let root = serde_json::to_value(a.root).unwrap_or_default();
        let size = bytes.len();
        if size > MAX_READ {
            return tool_err(AppError::BadRequest(format!(
                "{} is {size} bytes; read_file returns at most {MAX_READ}",
                a.path
            )));
        }
        let mime = mime_guess::from_path(&a.path).first_or_octet_stream();
        if mime.type_() == "image" {
            let data = base64::engine::general_purpose::STANDARD.encode(&bytes);
            let mut r = CallToolResult::structured(
                json!({ "root": root, "path": a.path, "size": size, "base64": data }),
            );
            r.content = vec![ContentBlock::image(data, mime.essence_str().to_owned())];
            return Ok(r);
        }
        match String::from_utf8(bytes) {
            Ok(text) => {
                ok_json(json!({ "root": root, "path": a.path, "size": size, "text": text }))
            }
            Err(e) => {
                let data = base64::engine::general_purpose::STANDARD.encode(e.into_bytes());
                ok_json(json!({ "root": root, "path": a.path, "size": size, "base64": data }))
            }
        }
    }

    #[tool(
        description = "Write a text file into scenarios (scripts next to a scenario) or data. Refuses to replace a file unless overwrite is true.",
        output_schema = out::done("saved")
    )]
    async fn write_file(
        &self,
        Parameters(a): Parameters<WriteFileArgs>,
    ) -> Result<CallToolResult, ErrorData> {
        try_app!(
            self.app
                .write_file(a.root, &a.path, a.text.as_bytes(), a.overwrite)
        );
        ok_json(json!({ "saved": a.path }))
    }

    // ---- live sessions, recorder, debugger ----

    #[tool(
        description = "Open a live browser to explore a site step by step. Optional profile, url, headed. \
        Returns a session id (and a page snapshot when url is given). Close it with close_session.",
        output_schema = out::session()
    )]
    async fn open_session(
        &self,
        Parameters(req): Parameters<SessionRequest>,
    ) -> Result<CallToolResult, ErrorData> {
        ok_json(try_app!(self.app.open_session(req).await))
    }

    #[tool(description = "Ids of open live sessions and debuggers.", output_schema = out::names("sessions"))]
    async fn list_sessions(&self) -> Result<CallToolResult, ErrorData> {
        ok_as("sessions", self.app.list_sessions())
    }

    #[tool(
        description = "Execute one step in a live session and get variables plus a page snapshot \
        (url, title, visible text, clickable elements with CSS selectors).",
        output_schema = out::session()
    )]
    async fn session_step(
        &self,
        Parameters(a): Parameters<SessionStepArgs>,
    ) -> Result<CallToolResult, ErrorData> {
        ok_json(try_app!(self.app.session_step(&a.session_id, a.step).await))
    }

    #[tool(description = "Snapshot of the current page in a live session.", output_schema = out::object())]
    async fn session_snapshot(
        &self,
        Parameters(a): Parameters<SessionIdArg>,
    ) -> Result<CallToolResult, ErrorData> {
        ok_json(try_app!(self.app.session_snapshot(&a.session_id).await))
    }

    #[tool(
        description = "Record what a person does in a live session's browser window (open it with headed: true). \
        Call stop_recording to get the actions as scenario steps.",
        output_schema = out::object()
    )]
    async fn start_recording(
        &self,
        Parameters(a): Parameters<SessionIdArg>,
    ) -> Result<CallToolResult, ErrorData> {
        ok_json(try_app!(self.app.record_start(&a.session_id).await))
    }

    #[tool(description = "Stop recording and return the recorded actions as scenario steps.", output_schema = out::object())]
    async fn stop_recording(
        &self,
        Parameters(a): Parameters<SessionIdArg>,
    ) -> Result<CallToolResult, ErrorData> {
        ok_json(try_app!(self.app.record_stop(&a.session_id).await))
    }

    #[tool(
        description = "Check a target in a live session's current page before using it in a step: \
        returns how many elements each entry matches (-1 = invalid selector) and which entry a step would use.",
        output_schema = out::object()
    )]
    async fn test_target(
        &self,
        Parameters(a): Parameters<TestTargetArgs>,
    ) -> Result<CallToolResult, ErrorData> {
        ok_json(try_app!(
            self.app.test_target(&a.session_id, a.target).await
        ))
    }

    #[tool(
        description = "Start a scenario in the step debugger: a browser opens paused before the first step. \
        Then use debug_step, debug_continue (with breakpoints) and debug_goto. Close it with close_session.",
        output_schema = out::debug()
    )]
    async fn debug_start(
        &self,
        Parameters(req): Parameters<DebugRequest>,
    ) -> Result<CallToolResult, ErrorData> {
        ok_json(try_app!(self.app.debug_start(req).await))
    }

    #[tool(description = "Where a debugger is paused, with its variables.", output_schema = out::debug())]
    async fn debug_state(
        &self,
        Parameters(a): Parameters<SessionIdArg>,
    ) -> Result<CallToolResult, ErrorData> {
        ok_json(try_app!(self.app.debug_state(&a.session_id).await))
    }

    #[tool(
        description = "Run the paused step and pause at the next. Optional scenarioJson replaces the scenario first.",
        output_schema = out::debug()
    )]
    async fn debug_step(
        &self,
        Parameters(a): Parameters<DebugArgs>,
    ) -> Result<CallToolResult, ErrorData> {
        ok_json(try_app!(
            self.app.debug_step(&a.session_id, a.control).await
        ))
    }

    #[tool(
        description = "Run until a step listed in breakpoints, the end, or an unhandled error.",
        output_schema = out::debug()
    )]
    async fn debug_continue(
        &self,
        Parameters(a): Parameters<DebugArgs>,
    ) -> Result<CallToolResult, ErrorData> {
        ok_json(try_app!(
            self.app.debug_continue(&a.session_id, a.control).await
        ))
    }

    #[tool(
        description = "Move the pause point to `step`, e.g. to retry a step after fixing it.",
        output_schema = out::debug()
    )]
    async fn debug_goto(
        &self,
        Parameters(a): Parameters<DebugArgs>,
    ) -> Result<CallToolResult, ErrorData> {
        ok_json(try_app!(
            self.app.debug_goto(&a.session_id, a.control).await
        ))
    }

    #[tool(description = "Close a live session or debugger and its browser.", output_schema = out::done("closed"))]
    async fn close_session(
        &self,
        Parameters(a): Parameters<SessionIdArg>,
    ) -> Result<CallToolResult, ErrorData> {
        try_app!(self.app.close_session(&a.session_id).await);
        ok_json(json!({ "closed": a.session_id }))
    }
}

#[tool_handler(router = self.tool_router)]
impl ServerHandler for WeaveMcp {
    fn get_info(&self) -> ServerConfig {
        ServerConfig::new(
            ServerCapabilities::builder()
                .enable_tools()
                .enable_resources()
                .build(),
        )
        .with_server_info(Implementation::new("weave", env!("CARGO_PKG_VERSION")))
        .with_instructions(INSTRUCTIONS)
    }

    /// Only the tools the caller's key may use.
    async fn list_tools(
        &self,
        _request: Option<PaginatedRequestParams>,
        context: RequestContext<RoleServer>,
    ) -> Result<ListToolsResult, ErrorData> {
        let grant = grant_of(&context);
        let tools = self
            .tool_router
            .list_all()
            .into_iter()
            .filter(|t| grant.allows(tool_scope(&t.name)))
            .collect();
        Ok(ListToolsResult::with_all_items(tools))
    }

    async fn call_tool(
        &self,
        request: CallToolRequestParams,
        context: RequestContext<RoleServer>,
    ) -> Result<CallToolResponse, ErrorData> {
        let grant = grant_of(&context);
        let mut need = tool_scope(&request.name);
        if request.name == "system"
            && request
                .arguments
                .as_ref()
                .is_some_and(|a| a.get("maxBrowsers").is_some_and(|v| !v.is_null()))
        {
            need = Scope::Admin;
        }
        if !grant.allows(need) {
            return Ok(CallToolResult::structured_error(json!({
                "error": format!("this API key lacks the '{}' scope that {} needs", need.as_str(), request.name)
            }))
            .into());
        }
        let tcc = ToolCallContext::new(self, request, context);
        self.tool_router.call(tcc).await
    }

    async fn list_resources(
        &self,
        _request: Option<PaginatedRequestParams>,
        context: RequestContext<RoleServer>,
    ) -> Result<ListResourcesResult, ErrorData> {
        if !grant_of(&context).allows(Scope::Read) {
            return Ok(ListResourcesResult::with_all_items(vec![]));
        }
        let mut list = vec![
            Resource::new("weave://schema/scenario", "scenario-schema")
                .with_description("JSON Schema of scenario files")
                .with_mime_type("application/schema+json"),
            Resource::new("weave://schema/profile", "profile-schema")
                .with_description("JSON Schema of browser profile manifests")
                .with_mime_type("application/schema+json"),
            Resource::new("weave://steps", "step-types")
                .with_description("Every step type with its help and params")
                .with_mime_type("application/json"),
        ];
        for s in self.app.list_scenarios().unwrap_or_default() {
            if let Some(name) = s.get("name").and_then(Value::as_str) {
                let mut r = Resource::new(
                    format!("weave://scenarios/{name}"),
                    format!("scenario {name}"),
                )
                .with_mime_type("application/json");
                if let Some(t) = s.get("title").and_then(Value::as_str) {
                    r = r.with_description(t.to_owned());
                }
                list.push(r);
            }
        }
        for run in self.app.list_runs(None, 20).await {
            if let Some(id) = run.get("id").and_then(Value::as_str) {
                let scenario = run.get("scenario").and_then(Value::as_str).unwrap_or("");
                list.push(
                    Resource::new(format!("weave://runs/{id}/log"), format!("log of {id}"))
                        .with_description(format!("Readable log of a {scenario} run"))
                        .with_mime_type("text/plain"),
                );
            }
        }
        Ok(ListResourcesResult::with_all_items(list))
    }

    async fn list_resource_templates(
        &self,
        _request: Option<PaginatedRequestParams>,
        _context: RequestContext<RoleServer>,
    ) -> Result<ListResourceTemplatesResult, ErrorData> {
        Ok(ListResourceTemplatesResult::with_all_items(vec![
            ResourceTemplate::new("weave://scenarios/{name}", "scenario")
                .with_description("A saved scenario; names may contain folders (shop/login)")
                .with_mime_type("application/json"),
            ResourceTemplate::new("weave://runs/{id}", "run")
                .with_description("A run record with per-job results")
                .with_mime_type("application/json"),
            ResourceTemplate::new("weave://runs/{id}/log", "run-log")
                .with_description(
                    "A run as a readable log: each job, each step, errors and log lines",
                )
                .with_mime_type("text/plain"),
            ResourceTemplate::new("weave://files/{root}/{path}", "file")
                .with_description("A file; root is scenarios, data or out (run output)"),
        ]))
    }

    async fn read_resource(
        &self,
        request: ReadResourceRequestParams,
        context: RequestContext<RoleServer>,
    ) -> Result<ReadResourceResponse, ErrorData> {
        if !grant_of(&context).allows(Scope::Read) {
            return Err(ErrorData::invalid_request(
                "this API key lacks the 'read' scope",
                None,
            ));
        }
        let uri = request.uri;
        let contents = self.resource(&uri).await.map_err(|e| match e {
            AppError::NotFound(m) => ErrorData::resource_not_found(m, Some(json!({ "uri": uri }))),
            other => ErrorData::invalid_params(other.to_string(), Some(json!({ "uri": uri }))),
        })?;
        Ok(ReadResourceResult::new(vec![contents]).into())
    }
}

impl WeaveMcp {
    async fn resource(&self, uri: &str) -> Result<ResourceContents, AppError> {
        let json_of = |v: Value| {
            ResourceContents::text(serde_json::to_string_pretty(&v).unwrap_or_default(), uri)
                .with_mime_type("application/json")
        };
        let rest = uri
            .strip_prefix("weave://")
            .ok_or_else(|| AppError::NotFound(format!("{uri}: not a weave:// address")))?;
        let (kind, tail) = rest.split_once('/').unwrap_or((rest, ""));
        match (kind, tail) {
            ("schema", "scenario") => Ok(ResourceContents::text(
                weave_schema::scenario_json_schema(),
                uri,
            )
            .with_mime_type("application/schema+json")),
            ("schema", "profile") => Ok(ResourceContents::text(
                weave_schema::profile_json_schema(),
                uri,
            )
            .with_mime_type("application/schema+json")),
            ("steps", "") => Ok(json_of(weave_schema::steps::catalogue_json())),
            ("scenarios", name) if !name.is_empty() => {
                let sc = self.app.get_scenario(name)?;
                Ok(json_of(serde_json::to_value(sc).unwrap_or_default()))
            }
            ("runs", tail) if !tail.is_empty() => {
                let (id, log) = match tail.strip_suffix("/log") {
                    Some(id) => (id, true),
                    None => (tail, false),
                };
                let run = self.app.find_run(id).await?;
                Ok(if log {
                    ResourceContents::text(run_log(&run), uri)
                } else {
                    json_of(run)
                })
            }
            ("files", tail) => {
                let (root, path) = tail.split_once('/').ok_or_else(|| {
                    AppError::NotFound(format!("{uri}: use weave://files/<root>/<path>"))
                })?;
                let root: FileRoot = serde_json::from_value(json!(root)).map_err(|_| {
                    AppError::BadRequest(format!("root '{root}': use scenarios, data or out"))
                })?;
                let bytes = self.app.read_file(root, path)?;
                let mime = mime_guess::from_path(path).first_or_octet_stream();
                Ok(match String::from_utf8(bytes) {
                    Ok(text) if mime.type_() != "image" => ResourceContents::text(text, uri)
                        .with_mime_type(mime.essence_str().to_owned()),
                    Ok(text) => blob(text.into_bytes(), uri, mime.essence_str()),
                    Err(e) => blob(e.into_bytes(), uri, mime.essence_str()),
                })
            }
            _ => Err(AppError::NotFound(format!("no resource {uri}"))),
        }
    }
}

fn blob(bytes: Vec<u8>, uri: &str, mime: &str) -> ResourceContents {
    ResourceContents::blob(base64::engine::general_purpose::STANDARD.encode(bytes), uri)
        .with_mime_type(mime.to_owned())
}

/// A run as plain text: the summary, then each job with its steps.
pub fn run_log(run: &Value) -> String {
    use std::fmt::Write;
    let s = |v: &Value, k: &str| v.get(k).and_then(Value::as_str).unwrap_or("").to_owned();
    let n = |v: &Value, k: &str| v.get(k).and_then(Value::as_u64).unwrap_or(0);
    let mut out = String::new();
    let _ = writeln!(
        out,
        "run {} of {}: {}",
        s(run, "id"),
        s(run, "scenario"),
        s(run, "state")
    );
    if let Some(sum) = run.get("summary") {
        let _ = writeln!(
            out,
            "{} jobs, {} ok, {} failed, {:.1} s",
            n(sum, "jobs"),
            n(sum, "ok"),
            n(sum, "failed"),
            n(sum, "ms") as f64 / 1000.0
        );
    }
    for job in run
        .get("results")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
    {
        let _ = write!(
            out,
            "\njob {} [{}] {} ms",
            n(job, "index"),
            s(job, "status"),
            n(job, "ms")
        );
        if let Some(p) = job.get("profile").and_then(Value::as_str) {
            let _ = write!(out, " profile {p}");
        }
        let msg = s(job, "message");
        if !msg.is_empty() {
            let _ = write!(out, ": {msg}");
        }
        out.push('\n');
        let report = job.get("report");
        for e in report
            .and_then(|r| r.get("events"))
            .and_then(Value::as_array)
            .into_iter()
            .flatten()
        {
            let ok = e.get("ok").and_then(Value::as_bool).unwrap_or(false);
            let _ = write!(
                out,
                "  {} {} ({}) {} ms",
                if ok { "ok  " } else { "FAIL" },
                s(e, "step"),
                s(e, "type"),
                n(e, "ms")
            );
            let err = s(e, "error");
            if !err.is_empty() {
                let _ = write!(out, ": {err}");
            }
            out.push('\n');
            let log = s(e, "log");
            if !log.is_empty() {
                let _ = writeln!(out, "       log: {log}");
            }
        }
        if let Some(vars) = report
            .and_then(|r| r.get("variables"))
            .and_then(Value::as_object)
            && !vars.is_empty()
        {
            let _ = writeln!(out, "  variables: {}", Value::Object(vars.clone()));
        }
    }
    out
}

/// Streamable HTTP endpoint, mounted at `/mcp` by [`crate::router`].
///
/// With `any_host` false only loopback `Host` names are answered (rmcp's
/// guard against DNS rebinding); [`crate::secured_router`] sets it because
/// keys guard the endpoint there and other machines must reach it.
pub fn http_service(
    app: App,
    any_host: bool,
) -> StreamableHttpService<WeaveMcp, LocalSessionManager> {
    let mut config = StreamableHttpServerConfig::default();
    if any_host {
        config = config.disable_allowed_hosts();
    }
    StreamableHttpService::new(
        move || Ok(WeaveMcp::new(app.clone())),
        Arc::new(LocalSessionManager::default()),
        config,
    )
}

/// Serve MCP over stdin/stdout until the client disconnects.
pub async fn serve_stdio(app: App) -> Result<(), Box<dyn std::error::Error + Send + Sync>> {
    let service = WeaveMcp::new(app.clone())
        .serve(rmcp::transport::stdio())
        .await?;
    service.waiting().await?;
    app.shutdown().await;
    Ok(())
}
