use std::path::PathBuf;

use schemars::JsonSchema;
use serde::Serialize;
use weave_profiles::Process;

use crate::App;
use crate::auth::{Grant, Scope};

#[derive(Serialize, JsonSchema)]
#[serde(rename_all = "camelCase")]
pub(super) struct Capabilities {
    version: &'static str,
    build_commit: &'static str,
    schema_version: u32,
    server_mode: ServerMode,
    directories: Directories,
    /// Effective permissions for this request, including those implied by admin.
    scopes: Vec<Scope>,
    /// Server support and configuration, independent of the caller's scopes.
    features: Features,
    documentation_version: &'static str,
}

#[derive(Serialize, JsonSchema)]
#[serde(rename_all = "kebab-case")]
enum ServerMode {
    Desktop,
    Serve,
    StdioStandalone,
}

#[derive(Serialize, JsonSchema)]
#[serde(rename_all = "camelCase")]
struct Directories {
    scenarios: PathBuf,
    profiles: PathBuf,
    out: PathBuf,
    data: Option<PathBuf>,
    schedules: PathBuf,
    browsers: PathBuf,
    /// Additional Settings grants are visible only to administrators.
    #[serde(skip_serializing_if = "Option::is_none")]
    allowed_folders: Option<Vec<PathBuf>>,
}

#[derive(Serialize, JsonSchema)]
#[serde(rename_all = "camelCase")]
struct Features {
    exec: bool,
    /// Unrestricted host file access, independent of individual folder grants.
    host_files: bool,
    outputs: bool,
    flow_loop: bool,
    live_progress: bool,
    profile_management: bool,
}

impl Capabilities {
    pub(super) fn new(app: &App, grant: &Grant) -> Self {
        let cfg = app.config();
        let version = env!("CARGO_PKG_VERSION");
        Self {
            version,
            build_commit: env!("WEAVE_COMMIT"),
            schema_version: weave_schema::FORMAT_VERSION,
            server_mode: match app.lock_context.process {
                Process::Desktop => ServerMode::Desktop,
                Process::McpStdio => ServerMode::StdioStandalone,
                Process::Server | Process::Cli => ServerMode::Serve,
            },
            directories: Directories {
                scenarios: cfg.scenarios_dir.clone(),
                profiles: cfg.profiles_dir.clone(),
                out: cfg.out_dir.clone(),
                data: cfg.data_dir.clone(),
                schedules: cfg.schedules_dir.clone(),
                browsers: cfg.profile_store().browsers_dir().to_owned(),
                allowed_folders: grant
                    .allows(Scope::Admin)
                    .then(|| app.run_env().allowed_folders),
            },
            scopes: Scope::ALL
                .into_iter()
                .filter(|&scope| grant.allows(scope))
                .collect(),
            features: Features {
                exec: cfg.allow_exec,
                host_files: cfg.allow_host_files,
                outputs: true,
                flow_loop: true,
                live_progress: false,
                profile_management: true,
            },
            documentation_version: version,
        }
    }
}
