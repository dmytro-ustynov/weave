//! REST API under `/api/v1`.

use std::time::Duration;

use axum::extract::{Path, Query, State};
use axum::http::{StatusCode, header};
use axum::response::{IntoResponse, Response};
use axum::routing::{get, post};
use axum::{Json, Router};
use serde::Deserialize;
use serde_json::{Value, json};
use weave_schema::Profile;

use crate::app::{
    App, AppError, DebugControl, DebugRequest, DebugView, FileRoot, RunRequest, SessionRequest,
};

impl IntoResponse for AppError {
    fn into_response(self) -> Response {
        let (status, body) = match &self {
            AppError::NotFound(_) => (StatusCode::NOT_FOUND, json!({ "error": self.to_string() })),
            AppError::BadRequest(_) => (
                StatusCode::BAD_REQUEST,
                json!({ "error": self.to_string() }),
            ),
            AppError::Conflict(_) => (StatusCode::CONFLICT, json!({ "error": self.to_string() })),
            AppError::Invalid(issues) => (
                StatusCode::UNPROCESSABLE_ENTITY,
                json!({ "error": self.to_string(), "issues": issues }),
            ),
            AppError::Profile(e) => {
                use weave_profiles::ProfileError as P;
                let status = match e {
                    P::NotFound(_) => StatusCode::NOT_FOUND,
                    P::Exists(_) | P::Locked(..) => StatusCode::CONFLICT,
                    P::CleanDenied | P::WriteDenied | P::RetentionDenied | P::RestrictedEdit => {
                        StatusCode::FORBIDDEN
                    }
                    P::Edit(_)
                    | P::Storage(_)
                    | P::BadId(_)
                    | P::Manifest { .. }
                    | P::Preset(_)
                    | P::Secret(_)
                    | P::Browser(..) => StatusCode::BAD_REQUEST,
                    P::Io(_) => StatusCode::INTERNAL_SERVER_ERROR,
                };
                (status, json!({ "error": self.to_string() }))
            }
            AppError::Internal(_) => (
                StatusCode::INTERNAL_SERVER_ERROR,
                json!({ "error": self.to_string() }),
            ),
        };
        (status, Json(body)).into_response()
    }
}

type ApiResult<T> = Result<Json<T>, AppError>;

/// REST routes. Wrap with [`crate::secured_router`] to require a token or key.
pub fn router(app: App) -> Router {
    let api = Router::new()
        .route(
            "/health",
            get(|| async {
                Json(json!({
                    "ok": true,
                    "version": env!("CARGO_PKG_VERSION"),
                    "build": crate::BUILD,
                }))
            }),
        )
        .route(
            "/openapi.json",
            get(|| async { Json(crate::openapi::document()) }),
        )
        .route("/schema/{kind}", get(schema))
        .route("/steps", get(step_types))
        .route("/steps/{type}", get(step_help))
        .route("/scenarios", get(list_scenarios))
        .route(
            // Names can contain folders: /scenarios/shop/login.
            "/scenarios/{*name}",
            get(get_scenario).put(put_scenario).delete(delete_scenario),
        )
        .route("/validate", post(validate_body))
        .route("/runs", get(list_runs).post(start_run))
        .route("/runs/{id}", get(get_run).patch(update_run))
        .route("/runs/{id}/cancel", post(cancel_run))
        .route("/runs/{id}/pause", post(pause_run))
        .route("/runs/{id}/resume", post(resume_run))
        .route("/runs/{id}/stop", post(stop_run))
        .route("/runs/{id}/previews", get(run_previews))
        .route("/runs/{id}/jobs/{job}/preview", get(job_preview))
        .route("/system", get(system).put(put_system))
        .route("/events", get(events))
        .route("/profiles", get(list_profiles).post(create_profile))
        .route("/profiles/{id}/clean", post(clean_profile))
        .route("/profiles/{id}/inspect", get(inspect_profile))
        .route("/profiles/{id}/signin", post(open_login))
        .route(
            "/profiles/{id}/check-signin",
            get(sign_in_results).post(check_sign_in),
        )
        .route("/profiles/{id}", get(get_profile).patch(update_profile))
        .route(
            "/profiles/{id}/site-isolation",
            axum::routing::put(set_site_isolation),
        )
        .route(
            "/profile-storage",
            get(|| async { Json(weave_profiles::StorageOptions::detect()) }),
        )
        .route("/fingerprints", get(list_fingerprints))
        .route("/schedules", get(list_schedules))
        .route(
            "/schedules/{name}",
            get(get_schedule).put(put_schedule).delete(delete_schedule),
        )
        .route("/schedules/{name}/run", post(run_schedule))
        .route("/app/info", get(app_info))
        .route("/app/settings", get(get_settings).put(put_settings))
        .route("/app/state", get(get_ui_state).put(put_ui_state))
        .route("/app/ready", post(ui_ready))
        .route("/app/quit", post(quit_app))
        .route("/app/reveal", post(reveal))
        .route("/files", get(list_files))
        .route("/overview/{*name}", get(scenario_overview))
        .route("/files/{*path}", get(get_file).put(put_file))
        .route("/browsers", get(list_browsers).post(install_browser))
        .route("/browsers/{version}", axum::routing::delete(remove_browser))
        .route("/keys", get(list_keys).post(create_key))
        .route("/keys/{id}", axum::routing::delete(revoke_key))
        .route("/secrets", get(list_secrets))
        .route(
            "/secrets/{name}",
            axum::routing::put(set_secret).delete(delete_secret),
        )
        .route("/sessions", get(list_sessions).post(open_session))
        .route("/sessions/{id}", get(snapshot).delete(close_session))
        .route("/sessions/{id}/steps", post(session_step))
        .route(
            "/sessions/{id}/record",
            get(record_peek).post(record_start).delete(record_stop),
        )
        .route(
            "/sessions/{id}/pick",
            get(pick_poll).post(pick_start).delete(pick_stop),
        )
        .route("/sessions/{id}/test-target", post(test_target))
        .route("/debug", post(debug_start))
        .route("/debug/{id}", get(debug_state).delete(close_session))
        .route("/debug/{id}/{command}", post(debug_command))
        .with_state(app);
    Router::new().nest("/api/v1", api)
}

async fn list_keys(State(app): State<App>) -> Json<Vec<crate::auth::KeyInfo>> {
    Json(app.keys().list())
}

#[derive(Deserialize)]
struct NewKey {
    name: String,
    scopes: Vec<crate::auth::Scope>,
}

/// Make a key; the answer is the only time the key itself is shown.
async fn create_key(State(app): State<App>, Json(k): Json<NewKey>) -> ApiResult<Value> {
    let (info, key) = app
        .keys()
        .create(&k.name, &k.scopes)
        .map_err(AppError::BadRequest)?;
    Ok(Json(json!({ "key": key, "info": info })))
}

async fn revoke_key(State(app): State<App>, Path(id): Path<String>) -> ApiResult<Value> {
    if !app.keys().revoke(&id).map_err(AppError::Internal)? {
        return Err(AppError::NotFound(format!("key '{id}'")));
    }
    Ok(Json(json!({ "revoked": id })))
}

async fn schema(Path(kind): Path<String>) -> Result<Response, AppError> {
    let text = match kind.as_str() {
        "scenario" => weave_schema::scenario_json_schema(),
        "profile" => weave_schema::profile_json_schema(),
        _ => return Err(AppError::NotFound(format!("schema '{kind}'"))),
    };
    Ok(([(header::CONTENT_TYPE, "application/schema+json")], text).into_response())
}

async fn step_help(Path(kind): Path<String>) -> ApiResult<crate::step_help::StepHelp> {
    Ok(Json(crate::step_help::lookup(&kind)?))
}

async fn step_types() -> Json<Value> {
    Json(weave_schema::steps::catalogue_json())
}

async fn list_scenarios(State(app): State<App>) -> ApiResult<Vec<Value>> {
    Ok(Json(app.list_scenarios()?))
}

async fn get_scenario(
    State(app): State<App>,
    Path(name): Path<String>,
) -> ApiResult<weave_schema::Scenario> {
    Ok(Json(app.get_scenario(&name)?))
}

async fn put_scenario(
    State(app): State<App>,
    Path(name): Path<String>,
    Json(body): Json<Value>,
) -> ApiResult<Value> {
    let warnings = app.put_scenario(&name, body)?;
    Ok(Json(json!({ "saved": name, "warnings": warnings })))
}

async fn delete_scenario(
    State(app): State<App>,
    Path(name): Path<String>,
) -> Result<StatusCode, AppError> {
    app.delete_scenario(&name)?;
    Ok(StatusCode::NO_CONTENT)
}

async fn validate_body(State(app): State<App>, Json(body): Json<Value>) -> ApiResult<Value> {
    let issues = app.validate_json(body)?;
    let valid = !issues
        .iter()
        .any(|i| i.severity == weave_schema::Severity::Error);
    Ok(Json(json!({ "valid": valid, "issues": issues })))
}

#[derive(Deserialize)]
struct WaitQuery {
    /// Seconds to wait for the run to finish before answering.
    wait: Option<u64>,
}

async fn start_run(
    State(app): State<App>,
    Query(q): Query<WaitQuery>,
    Json(req): Json<RunRequest>,
) -> Result<(StatusCode, Json<Value>), AppError> {
    let rec = app.start_run(req)?;
    let rec = match q.wait {
        Some(secs) => {
            app.wait_run(&rec.id, Duration::from_secs(secs.min(600)))
                .await?
        }
        None => rec,
    };
    Ok((
        StatusCode::ACCEPTED,
        Json(serde_json::to_value(rec).expect("serialises")),
    ))
}

#[derive(Deserialize)]
struct RunsQuery {
    scenario: Option<String>,
    limit: Option<usize>,
}

async fn list_runs(State(app): State<App>, Query(q): Query<RunsQuery>) -> Json<Value> {
    let runs = app
        .list_runs(q.scenario.as_deref(), q.limit.unwrap_or(100).min(5000))
        .await;
    Json(Value::Array(runs))
}

async fn get_run(
    State(app): State<App>,
    Path(id): Path<String>,
    Query(q): Query<WaitQuery>,
) -> ApiResult<Value> {
    let rec = match q.wait {
        Some(secs) => {
            app.wait_run(&id, Duration::from_secs(secs.min(600)))
                .await?
        }
        None => return Ok(Json(app.find_run(&id).await?)),
    };
    Ok(Json(serde_json::to_value(rec).expect("serialises")))
}

fn run_json(rec: crate::app::RunRecord) -> ApiResult<Value> {
    Ok(Json(serde_json::to_value(rec).expect("serialises")))
}

async fn pause_run(State(app): State<App>, Path(id): Path<String>) -> ApiResult<Value> {
    run_json(app.pause_run(&id)?)
}

async fn resume_run(State(app): State<App>, Path(id): Path<String>) -> ApiResult<Value> {
    run_json(app.resume_run(&id)?)
}

async fn stop_run(State(app): State<App>, Path(id): Path<String>) -> ApiResult<Value> {
    run_json(app.stop_run(&id)?)
}

async fn update_run(
    State(app): State<App>,
    Path(id): Path<String>,
    Json(upd): Json<crate::app::RunUpdate>,
) -> ApiResult<Value> {
    run_json(app.update_run(&id, upd)?)
}

async fn run_previews(State(app): State<App>, Path(id): Path<String>) -> ApiResult<Value> {
    Ok(Json(Value::Array(app.run_previews(&id)?)))
}

async fn job_preview(
    State(app): State<App>,
    Path((id, job)): Path<(String, usize)>,
) -> Result<Response, AppError> {
    let jpeg = app.job_preview(&id, job)?;
    Ok((
        [
            (header::CONTENT_TYPE, "image/jpeg"),
            (header::CACHE_CONTROL, "no-store"),
        ],
        jpeg,
    )
        .into_response())
}

async fn system(State(app): State<App>) -> Json<Value> {
    Json(app.system())
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct SystemUpdate {
    /// `null` or 0: no limit.
    max_browsers: Option<usize>,
}

async fn put_system(State(app): State<App>, Json(u): Json<SystemUpdate>) -> Json<Value> {
    Json(app.set_max_browsers(u.max_browsers))
}

#[derive(Deserialize)]
struct EventsQuery {
    /// Only events of this run.
    run: Option<String>,
    /// Include every finished step (default true).
    steps: Option<bool>,
}

/// Server-sent events: `run` (a run started, changed or finished) and
/// `step` (a step of a job finished).
async fn events(
    State(app): State<App>,
    Query(q): Query<EventsQuery>,
) -> axum::response::sse::Sse<
    impl futures::Stream<Item = Result<axum::response::sse::Event, std::convert::Infallible>>,
> {
    use axum::response::sse::{Event, KeepAlive, Sse};
    use tokio::sync::broadcast::error::RecvError;
    let rx = app.subscribe();
    let steps = q.steps.unwrap_or(true);
    let stream = futures::stream::unfold((rx, q.run), move |(mut rx, run)| async move {
        loop {
            match rx.recv().await {
                Ok(v) => {
                    let kind = v["type"].as_str().unwrap_or("message").to_owned();
                    if kind == "step" && !steps {
                        continue;
                    }
                    if let Some(r) = &run {
                        let id = v["run"]["id"].as_str().or(v["run"].as_str());
                        if id != Some(r.as_str()) {
                            continue;
                        }
                    }
                    let ev = Event::default().event(kind).data(v.to_string());
                    return Some((Ok(ev), (rx, run)));
                }
                Err(RecvError::Lagged(n)) => {
                    let ev = Event::default()
                        .event("lagged")
                        .data(json!({ "missed": n }).to_string());
                    return Some((Ok(ev), (rx, run)));
                }
                Err(RecvError::Closed) => return None,
            }
        }
    });
    Sse::new(stream).keep_alive(KeepAlive::default())
}

async fn cancel_run(State(app): State<App>, Path(id): Path<String>) -> ApiResult<Value> {
    Ok(Json(
        serde_json::to_value(app.cancel_run(&id)?).expect("serialises"),
    ))
}

async fn list_fingerprints(
    State(app): State<App>,
) -> ApiResult<Vec<weave_schema::FingerprintPreset>> {
    Ok(Json(app.fingerprint_presets()))
}

async fn list_schedules(State(app): State<App>) -> ApiResult<Vec<crate::schedule::ScheduleInfo>> {
    Ok(Json(app.list_schedules()?))
}

async fn get_schedule(
    State(app): State<App>,
    Path(name): Path<String>,
) -> ApiResult<crate::schedule::Schedule> {
    Ok(Json(app.get_schedule(&name)?))
}

async fn put_schedule(
    State(app): State<App>,
    Path(name): Path<String>,
    Json(body): Json<Value>,
) -> ApiResult<Value> {
    let next = app.put_schedule(&name, body)?;
    Ok(Json(json!({ "saved": name, "nextRuns": next })))
}

async fn delete_schedule(
    State(app): State<App>,
    Path(name): Path<String>,
) -> Result<StatusCode, AppError> {
    app.delete_schedule(&name)?;
    Ok(StatusCode::NO_CONTENT)
}

async fn run_schedule(
    State(app): State<App>,
    Path(name): Path<String>,
) -> ApiResult<crate::app::RunRecord> {
    Ok(Json(app.run_schedule(&name)?))
}

async fn app_info(State(app): State<App>) -> Json<Value> {
    Json(json!({
        "desktop": app.is_desktop(),
        "scenariosDir": app.config().scenarios_dir,
        "dataDir": app.config().data_dir,
        "outDir": app.config().out_dir,
        "version": env!("CARGO_PKG_VERSION"),
        "build": crate::BUILD,
    }))
}

async fn get_settings(State(app): State<App>) -> ApiResult<Value> {
    let cfg = app.config();
    let settings = crate::settings::Settings::load(cfg.settings_path.as_deref())?;
    Ok(Json(
        json!({"allowedFolders": settings.allowed_folders, "allowHostFiles": cfg.allow_host_files}),
    ))
}

async fn put_settings(
    State(app): State<App>,
    Json(settings): Json<crate::settings::Settings>,
) -> Result<StatusCode, AppError> {
    settings.save(app.config().settings_path.as_deref()).await?;
    Ok(StatusCode::NO_CONTENT)
}

async fn get_ui_state(State(app): State<App>) -> ApiResult<Value> {
    Ok(Json(app.ui_state()?))
}

async fn put_ui_state(
    State(app): State<App>,
    Json(state): Json<Value>,
) -> Result<StatusCode, AppError> {
    app.put_ui_state(&state)?;
    Ok(StatusCode::NO_CONTENT)
}

async fn ui_ready(State(app): State<App>) -> StatusCode {
    app.set_ui_ready();
    StatusCode::NO_CONTENT
}

async fn quit_app(State(app): State<App>) -> Result<StatusCode, AppError> {
    app.quit()?;
    Ok(StatusCode::NO_CONTENT)
}

#[derive(serde::Deserialize, Default)]
struct RevealBody {
    #[serde(default)]
    root: FileRoot,
    #[serde(default)]
    path: Option<String>,
}

async fn reveal(
    State(app): State<App>,
    body: Option<Json<RevealBody>>,
) -> Result<StatusCode, AppError> {
    let body = body.map(|Json(b)| b).unwrap_or_default();
    app.reveal(body.root, body.path.as_deref())?;
    Ok(StatusCode::NO_CONTENT)
}

#[derive(serde::Deserialize)]
struct FileQuery {
    #[serde(default)]
    root: FileRoot,
    #[serde(default)]
    overwrite: bool,
    #[serde(default)]
    dir: String,
}

async fn scenario_overview(
    State(app): State<App>,
    Path(name): Path<String>,
) -> ApiResult<crate::app::ScenarioOverview> {
    Ok(Json(app.scenario_overview(&name)?))
}

async fn list_files(
    State(app): State<App>,
    Query(q): Query<FileQuery>,
) -> ApiResult<Vec<crate::app::FileEntry>> {
    Ok(Json(app.list_files(q.root, &q.dir)?))
}

async fn get_file(
    State(app): State<App>,
    Path(path): Path<String>,
    Query(q): Query<FileQuery>,
) -> Result<axum::response::Response, AppError> {
    let bytes = app.read_file(q.root, &path)?;
    let kind = match path.rsplit('.').next().unwrap_or("") {
        "json" => "application/json",
        "csv" => "text/csv; charset=utf-8",
        "html" | "htm" => "text/plain; charset=utf-8",
        "png" => "image/png",
        "jpg" | "jpeg" => "image/jpeg",
        "webp" => "image/webp",
        "gif" => "image/gif",
        "pdf" => "application/pdf",
        _ => "text/plain; charset=utf-8",
    };
    Ok((
        [
            (axum::http::header::CONTENT_TYPE, kind),
            (axum::http::header::X_CONTENT_TYPE_OPTIONS, "nosniff"),
            (axum::http::header::CONTENT_SECURITY_POLICY, "sandbox"),
        ],
        bytes,
    )
        .into_response())
}

async fn put_file(
    State(app): State<App>,
    Path(path): Path<String>,
    Query(q): Query<FileQuery>,
    body: axum::body::Bytes,
) -> Result<StatusCode, AppError> {
    app.write_file(q.root, &path, &body, q.overwrite)?;
    Ok(StatusCode::CREATED)
}

async fn list_browsers(State(app): State<App>) -> ApiResult<crate::app::BrowsersView> {
    Ok(Json(app.browsers()))
}

#[derive(serde::Deserialize)]
struct InstallBody {
    version: String,
    /// Block until the download finishes.
    #[serde(default)]
    wait: bool,
}

async fn install_browser(
    State(app): State<App>,
    Json(body): Json<InstallBody>,
) -> ApiResult<crate::app::InstallState> {
    let started = app.install_browser(&body.version)?;
    if body.wait {
        return Ok(Json(app.wait_install(&started.requested).await?));
    }
    Ok(Json(started))
}

async fn remove_browser(
    State(app): State<App>,
    Path(version): Path<String>,
) -> Result<StatusCode, AppError> {
    app.remove_browser(&version)?;
    Ok(StatusCode::NO_CONTENT)
}

async fn list_secrets(State(app): State<App>) -> ApiResult<Vec<String>> {
    Ok(Json(app.secret_names()?))
}

#[derive(serde::Deserialize)]
struct SecretBody {
    value: String,
}

async fn set_secret(
    State(app): State<App>,
    Path(name): Path<String>,
    Json(body): Json<SecretBody>,
) -> Result<StatusCode, AppError> {
    app.set_secret(&name, &body.value)?;
    Ok(StatusCode::NO_CONTENT)
}

async fn delete_secret(
    State(app): State<App>,
    Path(name): Path<String>,
) -> Result<StatusCode, AppError> {
    app.delete_secret(&name)?;
    Ok(StatusCode::NO_CONTENT)
}

async fn list_profiles(State(app): State<App>) -> ApiResult<Vec<Profile>> {
    Ok(Json(app.list_profiles()?))
}

#[derive(Deserialize, Default)]
#[serde(default, rename_all = "camelCase")]
struct ConfirmChanges {
    confirm_storage: bool,
    confirm_fingerprint: bool,
}

async fn update_profile(
    State(app): State<App>,
    Path(id): Path<String>,
    grant: Option<axum::Extension<crate::auth::Grant>>,
    Query(confirm): Query<ConfirmChanges>,
    Json(patch): Json<Value>,
) -> ApiResult<Value> {
    // The unsecured local router has no auth middleware.
    let grant = grant.map(|g| g.0).unwrap_or_else(crate::auth::Grant::full);
    Ok(Json(app.edit_profile_for(
        &id,
        patch,
        &grant,
        weave_profiles::EditOptions {
            admin: grant.allows(crate::auth::Scope::Admin),
            confirm_storage: confirm.confirm_storage,
            confirm_fingerprint: confirm.confirm_fingerprint,
            ..Default::default()
        },
    )?))
}

async fn open_login(State(app): State<App>, Path(id): Path<String>) -> ApiResult<Value> {
    Ok(Json(app.open_profile_for_login(id).await?))
}

async fn sign_in_results(
    State(app): State<App>,
    Path(id): Path<String>,
) -> ApiResult<weave_profiles::CheckResults> {
    Ok(Json(app.sign_in_results(&id)?))
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct CheckSelection {
    name: Option<String>,
}

async fn check_sign_in(
    State(app): State<App>,
    Path(id): Path<String>,
    selection: Option<Json<CheckSelection>>,
) -> ApiResult<weave_profiles::CheckResults> {
    let name = selection.and_then(|Json(s)| s.name);
    Ok(Json(app.check_profile_signin(&id, name.as_deref()).await?))
}

async fn clean_profile(
    State(app): State<App>,
    Path(id): Path<String>,
    grant: Option<axum::Extension<crate::auth::Grant>>,
    Json(spec): Json<weave_schema::profile::CleanSpec>,
) -> ApiResult<weave_profiles::CleanReport> {
    let grant = grant.map(|g| g.0).unwrap_or_else(crate::auth::Grant::full);
    Ok(Json(app.clean_profile(&id, spec, &grant).await?))
}

async fn inspect_profile(
    State(app): State<App>,
    Path(id): Path<String>,
) -> ApiResult<weave_profiles::ProfileReport> {
    Ok(Json(app.inspect_profile(&id).await?))
}

async fn get_profile(State(app): State<App>, Path(id): Path<String>) -> ApiResult<Profile> {
    Ok(Json(app.get_profile(&id)?))
}

async fn create_profile(
    State(app): State<App>,
    grant: Option<axum::Extension<crate::auth::Grant>>,
    Json(p): Json<Profile>,
) -> Result<impl IntoResponse, AppError> {
    let grant = grant.map(|g| g.0).unwrap_or_else(crate::auth::Grant::full);
    let saved = app.create_profile_for(&p, &grant)?;
    let mut response = (StatusCode::CREATED, Json(&saved)).into_response();
    if let Some(warning) = weave_profiles::creation_warning(&p, &saved) {
        response.headers_mut().insert(
            "x-weave-warning",
            axum::http::HeaderValue::from_static(warning),
        );
    }
    Ok(response)
}

#[derive(Deserialize, schemars::JsonSchema)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub(crate) struct SiteIsolation {
    site_isolation: bool,
}

async fn set_site_isolation(
    State(app): State<App>,
    Path(id): Path<String>,
    Json(change): Json<SiteIsolation>,
) -> ApiResult<Profile> {
    Ok(Json(app.set_site_isolation(&id, change.site_isolation)?))
}

async fn list_sessions(State(app): State<App>) -> Json<Vec<String>> {
    Json(app.list_sessions())
}

async fn open_session(
    State(app): State<App>,
    body: Option<Json<SessionRequest>>,
) -> Result<(StatusCode, Json<Value>), AppError> {
    let req = body.map(|Json(r)| r).unwrap_or_default();
    Ok((StatusCode::CREATED, Json(app.open_session(req).await?)))
}

async fn session_step(
    State(app): State<App>,
    Path(id): Path<String>,
    Json(step): Json<Value>,
) -> ApiResult<Value> {
    let res = app.session_step(&id, step).await?;
    Ok(Json(serde_json::to_value(res).expect("serialises")))
}

async fn record_start(State(app): State<App>, Path(id): Path<String>) -> ApiResult<Value> {
    Ok(Json(json!(app.record_start(&id).await?)))
}

async fn record_peek(State(app): State<App>, Path(id): Path<String>) -> ApiResult<Value> {
    Ok(Json(app.record_peek(&id).await?))
}

async fn record_stop(State(app): State<App>, Path(id): Path<String>) -> ApiResult<Value> {
    Ok(Json(json!(app.record_stop(&id).await?)))
}

async fn pick_start(State(app): State<App>, Path(id): Path<String>) -> ApiResult<Value> {
    Ok(Json(app.pick_start(&id).await?))
}

async fn pick_poll(State(app): State<App>, Path(id): Path<String>) -> ApiResult<Value> {
    Ok(Json(app.pick_poll(&id).await?))
}

async fn pick_stop(State(app): State<App>, Path(id): Path<String>) -> ApiResult<Value> {
    app.pick_stop(&id).await?;
    Ok(Json(json!({ "status": "stopped" })))
}

/// Body: `{"target": ...}`.
async fn test_target(
    State(app): State<App>,
    Path(id): Path<String>,
    Json(body): Json<Value>,
) -> ApiResult<Value> {
    let target = body
        .get("target")
        .cloned()
        .ok_or_else(|| crate::app::AppError::BadRequest("missing 'target'".into()))?;
    Ok(Json(app.test_target(&id, target).await?))
}

async fn debug_start(
    State(app): State<App>,
    Json(req): Json<DebugRequest>,
) -> ApiResult<DebugView> {
    Ok(Json(app.debug_start(req).await?))
}

async fn debug_state(State(app): State<App>, Path(id): Path<String>) -> ApiResult<DebugView> {
    Ok(Json(app.debug_state(&id).await?))
}

/// `step`, `continue` or `goto`, with an optional [`DebugControl`] body.
async fn debug_command(
    State(app): State<App>,
    Path((id, command)): Path<(String, String)>,
    body: Option<Json<DebugControl>>,
) -> ApiResult<DebugView> {
    let ctl = body.map(|Json(c)| c).unwrap_or_default();
    let view = match command.as_str() {
        "step" => app.debug_step(&id, ctl).await?,
        "continue" => app.debug_continue(&id, ctl).await?,
        "goto" => app.debug_goto(&id, ctl).await?,
        other => return Err(AppError::NotFound(format!("debugger command '{other}'"))),
    };
    Ok(Json(view))
}

async fn snapshot(State(app): State<App>, Path(id): Path<String>) -> ApiResult<Value> {
    Ok(Json(app.session_snapshot(&id).await?))
}

async fn close_session(
    State(app): State<App>,
    Path(id): Path<String>,
) -> Result<Response, AppError> {
    match app.close_session(&id).await? {
        Some(checks) => Ok(Json(checks).into_response()),
        None => Ok(StatusCode::NO_CONTENT.into_response()),
    }
}
