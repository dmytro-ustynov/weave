use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::process::ExitCode;
use std::time::Duration;

use anyhow::{Context, Result, bail};
use clap::builder::{PossibleValuesParser, TypedValueParser};
use clap::{Args, Parser, Subcommand, ValueEnum};
use serde_json::{Value, json};
use weave_browser::{BrowserDriver, ChromeDriver, LaunchOptions};
use weave_exec::{RunStatus, Runner};
use weave_profiles::{Holder, LockContext, ProfileStore};
use weave_sched::{BatchOptions, ChromeLauncher, Job, TaskControl, TaskPlan, run_task};
use weave_schema::profile::{BrowserSpec, Fingerprint, Proxy, Screen, Storage, StorageMode};
use weave_schema::{Profile, Scenario, Secrets, Severity, validate};

/// Weave: open-format browser automation.
#[derive(Parser)]
#[command(name = "weave", version = weave_server::VERSION)]
struct Cli {
    /// Folder that holds browser profiles.
    #[arg(
        long,
        global = true,
        env = "WEAVE_PROFILES",
        default_value = "profiles"
    )]
    profiles_dir: PathBuf,
    /// JSON file with secrets for `{{secret:name}}` (owner-only permissions).
    #[arg(
        long,
        global = true,
        env = "WEAVE_SECRETS",
        default_value = "secrets.json"
    )]
    secrets: PathBuf,
    /// JSON file with API keys for `serve` (only hashes are stored).
    #[arg(
        long,
        global = true,
        env = "WEAVE_API_KEYS",
        default_value = "api-keys.json"
    )]
    api_keys: PathBuf,
    /// Folder of pinned browser builds (default: `browsers` next to the
    /// profiles folder).
    #[arg(long, global = true, env = "WEAVE_BROWSERS")]
    browsers_dir: Option<PathBuf>,
    /// Let scenarios run programs and shell commands (`ext.exec`).
    #[arg(long, global = true, env = "WEAVE_ALLOW_EXEC")]
    allow_exec: bool,
    #[command(flatten)]
    files: FileArgs,
    #[command(subcommand)]
    command: Command,
}

#[derive(Args)]
struct FileArgs {
    /// Give scenarios unrestricted host file access. Only use with trusted scenarios.
    #[arg(long, global = true, env = "WEAVE_ALLOW_HOST_FILES")]
    allow_host_files: bool,
    /// Shared scenario data folder.
    #[arg(long, global = true, default_value = "data", env = "WEAVE_DATA")]
    data_dir: PathBuf,
}

#[derive(Subcommand)]
enum Command {
    /// Check a scenario file for schema and graph errors.
    Validate { file: PathBuf },
    /// Print the JSON Schema for scenario or profile files.
    Schema {
        #[arg(value_enum, default_value_t = SchemaKind::Scenario)]
        kind: SchemaKind,
    },
    /// Run a scenario once in a real browser and print a JSON report.
    Run {
        file: PathBuf,
        /// Scenario input, `name=value`. Values that parse as JSON are used as JSON.
        #[arg(short, long = "input", value_parser = parse_kv)]
        inputs: Vec<(String, Value)>,
        /// Run under this saved profile (cookies, fingerprint, proxy).
        #[arg(short, long)]
        profile: Option<String>,
        /// Leave the browser open until Enter is pressed.
        #[arg(long)]
        keep_open: bool,
        #[command(flatten)]
        common: RunArgs,
    },
    /// Run a scenario many times in parallel: once per CSV row, or N times.
    Batch {
        file: PathBuf,
        /// CSV file with a header row; each row becomes the inputs of one job.
        #[arg(long)]
        csv: Option<PathBuf>,
        /// Number of jobs when no CSV is given.
        #[arg(long, default_value_t = 1)]
        repeat: usize,
        /// Input shared by every job, `name=value`. CSV columns override it.
        #[arg(short, long = "input", value_parser = parse_kv)]
        inputs: Vec<(String, Value)>,
        /// Browsers running at once.
        #[arg(short = 'j', long, default_value_t = 4)]
        concurrency: usize,
        /// Profile ids to share between jobs, comma separated.
        #[arg(long, value_delimiter = ',')]
        profiles: Vec<String>,
        /// Use every profile with this tag.
        #[arg(long)]
        tag: Option<String>,
        /// Keep starting jobs, cycling through the rows, until this many succeed.
        #[arg(long)]
        until_ok: Option<usize>,
        /// Most jobs started in total (default with --until-ok: 10 per success).
        #[arg(long)]
        max_attempts: Option<usize>,
        /// Start a job only with this much free memory, in MB.
        #[arg(long)]
        min_free_mem: Option<u64>,
        /// Start a job only while CPU use is below this percentage.
        #[arg(long)]
        max_cpu: Option<f32>,
        #[command(flatten)]
        common: RunArgs,
    },
    /// Start the REST API (/api/v1) and MCP endpoint (/mcp) over HTTP.
    Serve {
        /// Address to listen on. Keep 127.0.0.1 unless you also set --token.
        #[arg(long, default_value = "127.0.0.1:7878")]
        addr: std::net::SocketAddr,
        /// Require `Authorization: Bearer <token>` on every request.
        #[arg(long, env = "WEAVE_TOKEN")]
        token: Option<String>,
        /// Serve HTTPS with this certificate chain (PEM), for access from
        /// other machines. Needs --tls-key.
        #[arg(long, env = "WEAVE_TLS_CERT", requires = "tls_key")]
        tls_cert: Option<PathBuf>,
        /// Private key (PEM) for --tls-cert.
        #[arg(long, env = "WEAVE_TLS_KEY", requires = "tls_cert")]
        tls_key: Option<PathBuf>,
        #[command(flatten)]
        server: ServerArgs,
    },
    /// Serve MCP over stdin/stdout, for Claude Desktop and other local MCP clients.
    Mcp {
        #[command(flatten)]
        server: ServerArgs,
    },
    /// Create, list, inspect and edit browser profiles.
    #[command(subcommand)]
    Profile(ProfileCmd),
    /// List fingerprint presets for `profile create --preset`.
    Fingerprints,
    /// Store passwords, API keys and proxy credentials outside your files.
    #[command(subcommand)]
    Secret(SecretCmd),
    /// API keys that let programs and AI agents use `weave serve`.
    #[command(subcommand)]
    Key(KeyCmd),
    /// Download fixed Chrome versions (Chrome for Testing) for profiles to pin.
    #[command(subcommand)]
    Browser(BrowserCmd),
}

#[derive(Subcommand)]
enum BrowserCmd {
    /// Download a build: stable, beta, dev, canary, a milestone (131) or a
    /// full version (131.0.6778.204).
    Install { version: String },
    /// Installed builds.
    List,
    /// Current version of each channel.
    Available,
    /// Delete an installed build (full version).
    Rm { version: String },
}

#[derive(Subcommand)]
enum SecretCmd {
    /// Set a secret. Without VALUE it is read from stdin, so it stays out of
    /// your shell history.
    Set { name: String, value: Option<String> },
    /// List secret names (never values).
    List,
    /// Delete a secret.
    Rm { name: String },
}

#[derive(Subcommand)]
enum KeyCmd {
    /// Make a key and print it once. Scopes: read, run, write, profileAdmin, admin.
    Create {
        name: String,
        #[arg(long, value_delimiter = ',', default_value = "read,run")]
        scopes: Vec<String>,
    },
    /// List keys (never the keys themselves).
    List,
    /// Revoke a key by its id.
    Rm { id: String },
}

#[derive(Args)]
struct RunArgs {
    /// Folder for screenshots and saved pages.
    #[arg(long, default_value = "out")]
    out: PathBuf,
    /// Show the browser window.
    #[arg(long)]
    headed: bool,
    /// Pause this many milliseconds after every step.
    #[arg(long, default_value_t = 0)]
    slow_mo: u64,
    /// Browser executable when no profile sets one; auto-detected when omitted.
    #[arg(long)]
    browser: Option<PathBuf>,
    /// Installed browser build when no profile is used (see `weave browser list`).
    #[arg(long, conflicts_with = "browser")]
    browser_version: Option<String>,
    /// Proxy URL when no profile is used, e.g. socks5://user:pass@host:1080.
    #[arg(long)]
    proxy: Option<String>,
    /// Fingerprint preset when no profile is used (see `weave fingerprints`).
    #[arg(long)]
    preset: Option<String>,
    /// Turn off the stealth patches, to check whether they cause a problem.
    #[arg(long)]
    no_stealth: bool,
    /// Instant mouse and typing instead of human-like movement and rhythm.
    #[arg(long)]
    no_human: bool,
}

#[derive(Args)]
struct ServerArgs {
    /// Folder with *.scenario.json files.
    #[arg(long, default_value = "scenarios")]
    scenarios_dir: PathBuf,
    /// Folder for run and session output.
    #[arg(long, default_value = "out")]
    out: PathBuf,
    /// Folder with *.schedule.json files (checked every 15 seconds by `serve`).
    #[arg(long, default_value = "schedules")]
    schedules_dir: PathBuf,
    /// Show browser windows by default.
    #[arg(long)]
    headed: bool,
    /// Browser executable; auto-detected when omitted.
    #[arg(long)]
    browser: Option<PathBuf>,
    /// Most browsers open at once across all runs (default: no limit).
    #[arg(long, env = "WEAVE_MAX_BROWSERS")]
    max_browsers: Option<usize>,
}

fn app_from(
    args: ServerArgs,
    profiles_dir: PathBuf,
    secrets_path: PathBuf,
    allow_exec: bool,
    files: FileArgs,
    browsers_dir: Option<PathBuf>,
    api_keys: PathBuf,
) -> weave_server::App {
    let abs = |p: PathBuf| std::path::absolute(&p).unwrap_or(p);
    weave_server::App::new(weave_server::AppConfig {
        scenarios_dir: abs(args.scenarios_dir),
        profiles_dir: abs(profiles_dir),
        out_dir: abs(args.out.clone()),
        secrets_path: Some(abs(secrets_path)),
        schedules_dir: abs(args.schedules_dir),
        allow_exec,
        allow_host_files: files.allow_host_files,
        settings_path: weave_server::settings::path(),
        browsers_dir: browsers_dir.map(abs),
        ui_state_path: Some(abs(args.out.join(".ui-state.json"))),
        data_dir: Some(abs(files.data_dir)),
        max_browsers: args.max_browsers,
        api_keys_path: Some(abs(api_keys)),
        default_launch: LaunchOptions {
            executable: args.browser,
            headless: !args.headed,
            ..Default::default()
        },
    })
}

/// `flow.call` names resolve next to the scenario file.
fn run_env(file: &Path, allow_exec: bool, files: FileArgs) -> weave_exec::RunEnv {
    let dir = std::path::absolute(file)
        .ok()
        .and_then(|p| p.parent().map(PathBuf::from));
    weave_exec::RunEnv {
        scenarios_dir: dir.clone(),
        scenario_dir: dir,
        data_dir: Some(files.data_dir),
        allow_host_files: files.allow_host_files,
        allowed_folders: weave_server::settings::Settings::grants(
            weave_server::settings::path().as_deref(),
        ),
        allow_exec,
    }
}

#[derive(Subcommand)]
enum ProfileCmd {
    /// Create a profile folder with a manifest and an empty browser data dir.
    Create {
        id: String,
        /// Login storage. Shareable folders may expose signed-in accounts.
        #[arg(long, value_parser = PossibleValuesParser::new(["private", "shareable"])
            .map(|mode| match mode.as_str() {
                "private" => StorageMode::Private,
                "shareable" => StorageMode::Shareable,
                _ => unreachable!(),
            }))]
        storage: Option<StorageMode>,
        /// Keep cross-site frames isolated in separate processes.
        #[arg(long, default_value_t = true, action = clap::ArgAction::Set)]
        site_isolation: bool,
        /// Fingerprint preset, e.g. mac-chrome (see `weave fingerprints`).
        #[arg(long)]
        preset: Option<String>,
        #[arg(long, value_delimiter = ',')]
        tags: Vec<String>,
        #[arg(long)]
        proxy: Option<String>,
        #[arg(long)]
        user_agent: Option<String>,
        /// e.g. en-US
        #[arg(long)]
        locale: Option<String>,
        /// IANA zone, e.g. Europe/Kyiv
        #[arg(long)]
        timezone: Option<String>,
        /// Window size, e.g. 1440x900
        #[arg(long, value_parser = parse_size)]
        screen: Option<(u32, u32)>,
        /// Open a visible window by default.
        #[arg(long)]
        headed: bool,
        /// Pin an installed browser build (see `weave browser list`).
        #[arg(long)]
        browser_version: Option<String>,
    },
    /// Preview or confirm manual cleanup of an idle profile.
    Clean {
        id: String,
        /// Comma-separated cookies, storage, cache, history, logins, autofill, permissions.
        #[arg(long, value_delimiter = ',', required = true)]
        categories: Vec<String>,
        /// Restrict to hostnames and their subdomains.
        #[arg(long, value_delimiter = ',')]
        sites: Vec<String>,
        /// Extra protected hosts, even when overriding keepSites.
        #[arg(long, value_delimiter = ',')]
        except_sites: Vec<String>,
        #[arg(long)]
        override_keep_sites: bool,
        /// Execute the reviewed cleanup.
        #[arg(long, requires = "preview_token")]
        confirm: bool,
        /// Copy previewToken from the preview of this exact cleanup.
        #[arg(long, requires = "confirm")]
        preview_token: Option<String>,
        /// Acknowledge overriding the saved keepSites list.
        #[arg(long, requires = "override_keep_sites")]
        confirm_override: bool,
    },
    /// Show offline browser data sizes and site metadata for an idle profile.
    Inspect { id: String },
    /// Open a visible browser, then run configured checks when you finish signing in.
    Signin { id: String },
    /// Run a named sign-in check, or all configured checks, headlessly.
    CheckSignin { id: String, name: Option<String> },
    /// Apply a JSON file of changed fields to an idle profile.
    Edit {
        id: String,
        /// Browser and fingerprint merge by field. Other settings replace the whole field.
        patch: PathBuf,
        /// Sites may notice changes. Changing preset regenerates the machine except locale and timezone.
        #[arg(long)]
        confirm_fingerprint: bool,
        /// Changing storage may require signing in again on every site.
        #[arg(long)]
        confirm_storage: bool,
    },
    /// Change site isolation on an idle profile.
    SetSiteIsolation {
        id: String,
        #[arg(action = clap::ArgAction::Set)]
        enabled: bool,
    },
    /// List profiles.
    List {
        #[arg(long)]
        tag: Option<String>,
    },
    /// Print a profile manifest.
    Show { id: String },
}

#[derive(Clone, Copy, ValueEnum)]
enum SchemaKind {
    Scenario,
    Profile,
}

fn parse_kv(s: &str) -> Result<(String, Value), String> {
    let (k, v) = s.split_once('=').ok_or("expected name=value")?;
    Ok((k.to_owned(), json_or_string(v)))
}

fn json_or_string(v: &str) -> Value {
    serde_json::from_str(v).unwrap_or_else(|_| Value::String(v.to_owned()))
}

fn parse_size(s: &str) -> Result<(u32, u32), String> {
    let (w, h) = s.split_once('x').ok_or("expected WIDTHxHEIGHT")?;
    Ok((
        w.parse().map_err(|_| "bad width")?,
        h.parse().map_err(|_| "bad height")?,
    ))
}

fn load(file: &Path) -> Result<Scenario> {
    let text =
        std::fs::read_to_string(file).with_context(|| format!("reading {}", file.display()))?;
    Scenario::from_json(&text).with_context(|| format!("parsing {}", file.display()))
}

/// Load and refuse to run a scenario with errors.
fn load_valid(file: &Path) -> Result<Scenario> {
    let scenario = load(file)?;
    let errors: Vec<_> = validate(&scenario)
        .into_iter()
        .filter(|i| i.severity == Severity::Error)
        .collect();
    for e in &errors {
        let at = e
            .step
            .as_ref()
            .map(|s| format!("step '{s}': "))
            .unwrap_or_default();
        eprintln!("error: {at}{}", e.message);
    }
    if !errors.is_empty() {
        bail!("scenario is invalid; run `weave validate` for details");
    }
    Ok(scenario)
}

fn default_launch(args: &RunArgs, browsers: &Path) -> Result<LaunchOptions> {
    let mut launch = match &args.preset {
        // A throwaway profile gives the same fingerprint mapping as a saved one.
        Some(preset) => {
            let p = Profile {
                id: "adhoc".into(),
                storage: None,
                site_isolation: None,
                data: Default::default(),
                sign_in_checks: Default::default(),
                tags: Vec::new(),
                browser: BrowserSpec::default(),
                fingerprint: Fingerprint {
                    preset: Some(preset.clone()),
                    ..Default::default()
                },
                proxy: None,
                variables: Default::default(),
            };
            let mut l =
                weave_profiles::ProfileStore::new(std::env::temp_dir()).launch_options(&p)?;
            l.user_data_dir = None;
            l
        }
        None => LaunchOptions::default(),
    };
    launch.executable = args.browser.clone();
    if let Some(v) = &args.browser_version {
        launch.executable = Some(weave_browser::install::find(browsers, v)?);
        launch.as_chrome = true;
    }
    launch.headless = !args.headed;
    launch.proxy = args.proxy.clone();
    launch.no_stealth = args.no_stealth;
    launch.no_human = args.no_human;
    Ok(launch)
}

fn read_csv(path: &Path) -> Result<Vec<BTreeMap<String, Value>>> {
    let mut reader =
        csv::Reader::from_path(path).with_context(|| format!("reading {}", path.display()))?;
    let headers = reader.headers()?.clone();
    let mut rows = Vec::new();
    for record in reader.records() {
        let record = record?;
        let row = headers
            .iter()
            .zip(record.iter())
            .map(|(h, v)| (h.to_owned(), Value::String(v.to_owned())))
            .collect();
        rows.push(row);
    }
    Ok(rows)
}

#[tokio::main]
async fn main() -> Result<ExitCode> {
    tracing_subscriber::fmt()
        .with_env_filter(tracing_subscriber::EnvFilter::from_env("WEAVE_LOG"))
        .with_writer(std::io::stderr)
        .init();

    // A launcher may pass the entire command as one argument. Keep valid
    // --option=values with spaces intact and never echo potential secrets.
    if let Some(first) = std::env::args_os().nth(1) {
        let first = first.to_string_lossy();
        let command_or_flag = first
            .strip_prefix("--")
            .and_then(|option| option.split_once('='))
            .map_or(first.as_ref(), |(name, _)| name);
        if command_or_flag.contains(' ') {
            eprintln!(
                r#"error: the first argument contains spaces. Pass the command, each flag and each value as separate entries. Keep each path in one entry, even if it contains spaces.

Example MCP configuration:
args = ["mcp", "--scenarios-dir", "My Scenarios", "--profiles-dir", "My Profiles", "--headed"]"#
            );
            return Ok(ExitCode::from(2));
        }
    }

    let cli = Cli::parse();
    let mut store = ProfileStore::new(&cli.profiles_dir);
    if let Some(d) = &cli.browsers_dir {
        store = store.with_browsers_dir(d);
    }
    let secrets_path = cli.secrets.clone();
    let load_secrets = || Secrets::load(&secrets_path).map(std::sync::Arc::new);

    match cli.command {
        Command::Schema { kind } => {
            println!(
                "{}",
                match kind {
                    SchemaKind::Scenario => weave_schema::scenario_json_schema(),
                    SchemaKind::Profile => weave_schema::profile_json_schema(),
                }
            );
            Ok(ExitCode::SUCCESS)
        }
        Command::Validate { file } => {
            let scenario = load(&file)?;
            let issues = validate(&scenario);
            for i in &issues {
                let sev = match i.severity {
                    Severity::Error => "error",
                    Severity::Warning => "warning",
                };
                match &i.step {
                    Some(step) => eprintln!("{sev}: step '{step}': {}", i.message),
                    None => eprintln!("{sev}: {}", i.message),
                }
            }
            if issues.iter().any(|i| i.severity == Severity::Error) {
                return Ok(ExitCode::FAILURE);
            }
            eprintln!("ok: {} ({} steps)", file.display(), scenario.steps.len());
            Ok(ExitCode::SUCCESS)
        }
        Command::Run {
            file,
            inputs,
            profile,
            keep_open,
            common,
        } => {
            let scenario = load_valid(&file)?;
            let (mut launch, _lock) = match &profile {
                Some(id) => {
                    let lock = store.lock_for(
                        id,
                        LockContext::default(),
                        Holder::Run,
                        &format!("cli-{}", std::process::id()),
                        Some(&scenario.name),
                    )?;
                    let p = store.load(id)?;
                    (store.launch_options(&p)?, Some(lock))
                }
                None => (default_launch(&common, store.browsers_dir())?, None),
            };
            if common.headed || keep_open {
                launch.headless = false;
            }
            launch.no_stealth |= common.no_stealth;
            launch.no_human |= common.no_human;
            let secrets = load_secrets()?;
            weave_profiles::apply_secrets(&mut launch, &secrets)?;
            let mut driver = ChromeDriver::launch(launch).await?;
            let mut runner = Runner::new(&scenario, &mut driver, inputs.into_iter().collect());
            weave_schema::private_fs::create_dir_all(&common.out)?;
            runner.out_dir = common.out;
            runner.secrets = secrets;
            runner.env = run_env(&file, cli.allow_exec, cli.files);
            runner.slow_mo = Duration::from_millis(common.slow_mo);
            let report = runner.run().await;
            println!("{}", serde_json::to_string_pretty(&report)?);
            if keep_open {
                eprintln!("Browser left open. Press Enter to close it.");
                let _ =
                    tokio::task::spawn_blocking(|| std::io::stdin().read_line(&mut String::new()))
                        .await;
            }
            driver.close().await?;
            Ok(if report.status == RunStatus::Ok {
                ExitCode::SUCCESS
            } else {
                ExitCode::FAILURE
            })
        }
        Command::Batch {
            file,
            csv,
            repeat,
            inputs,
            concurrency,
            mut profiles,
            tag,
            until_ok,
            max_attempts,
            min_free_mem,
            max_cpu,
            common,
        } => {
            let scenario = load_valid(&file)?;
            if let Some(tag) = &tag {
                profiles.extend(store.with_tag(tag)?.into_iter().map(|p| p.id));
                if profiles.is_empty() {
                    bail!("no profiles tagged '{tag}' in {}", store.root().display());
                }
            }
            let shared: BTreeMap<String, Value> = inputs.into_iter().collect();
            let rows = match &csv {
                Some(path) => read_csv(path)?,
                None => vec![BTreeMap::new(); repeat],
            };
            let jobs: Vec<Job> = rows
                .into_iter()
                .enumerate()
                .map(|(index, row)| {
                    let mut inputs = shared.clone();
                    inputs.extend(row);
                    Job { index, inputs }
                })
                .collect();
            let opts = BatchOptions {
                concurrency,
                out_root: common.out.clone(),
                profiles,
                default_launch: default_launch(&common, store.browsers_dir())?,
                headless: common.headed.then_some(false),
                slow_mo: Duration::from_millis(common.slow_mo),
                secrets: load_secrets()?,
                env: run_env(&file, cli.allow_exec, cli.files),
                limits: weave_sched::ResourceLimits {
                    min_free_mem_mb: min_free_mem,
                    max_cpu_percent: max_cpu,
                },
                ..Default::default()
            };
            let plan = TaskPlan {
                jobs,
                until_ok,
                max_attempts,
            };
            let total = plan.jobs.len();
            let mut done = 0;
            let mut ok = 0;
            let control = TaskControl::new("batch", concurrency);
            let (results, summary) = run_task(
                &ChromeLauncher,
                &scenario,
                Some(&store),
                plan,
                &opts,
                &control,
                |r| {
                    done += 1;
                    if r.status == RunStatus::Ok {
                        ok += 1;
                    }
                    let progress = match until_ok {
                        Some(n) => format!("{ok}/{n} ok, {done} run"),
                        None => format!("{done}/{total}"),
                    };
                    let profile = r
                        .profile
                        .as_deref()
                        .map(|p| format!(" [{p}]"))
                        .unwrap_or_default();
                    let status = if r.status == RunStatus::Ok {
                        "ok"
                    } else {
                        "FAILED"
                    };
                    let msg = r.message.as_deref().unwrap_or("");
                    eprintln!(
                        "[{progress}] job {}{profile}: {status} in {} ms  {msg}",
                        r.index, r.ms
                    );
                },
            )
            .await;
            weave_schema::private_fs::create_dir_all(&common.out)?;
            let report_path = common.out.join("batch-report.json");
            let report = json!({ "summary": summary, "jobs": results });
            weave_schema::private_fs::write(&report_path, serde_json::to_string_pretty(&report)?)?;
            println!("{}", serde_json::to_string_pretty(&summary)?);
            eprintln!("full report: {}", report_path.display());
            Ok(if summary.failed == 0 {
                ExitCode::SUCCESS
            } else {
                ExitCode::FAILURE
            })
        }
        Command::Serve {
            addr,
            token,
            tls_cert,
            tls_key,
            server,
        } => {
            let tls = match (&tls_cert, &tls_key) {
                (Some(c), Some(k)) => {
                    Some(weave_server::tls::load(c, k).map_err(|e| anyhow::anyhow!(e))?)
                }
                _ => None,
            };
            let keys = weave_server::auth::KeyStore::new(Some(cli.api_keys.clone()));
            if token.is_none() && !keys.any() && !addr.ip().is_loopback() {
                bail!(
                    "listening on {addr} without --token or an API key (`weave key create`) would let anyone on the network control your browsers"
                );
            }
            let app = app_from(
                server,
                cli.profiles_dir.clone(),
                cli.secrets.clone(),
                cli.allow_exec,
                cli.files,
                cli.browsers_dir.clone(),
                cli.api_keys.clone(),
            );
            app.start_scheduler();
            let schedules = app.list_schedules().map(|l| l.len()).unwrap_or(0);
            let router = weave_server::secured_router(app.clone(), token);
            let listener = tokio::net::TcpListener::bind(addr).await?;
            let scheme = if tls.is_some() { "https" } else { "http" };
            eprintln!("Weave API: {scheme}://{addr}/api/v1   MCP: {scheme}://{addr}/mcp");
            eprintln!("{schedules} schedule(s) loaded");
            let stop = async {
                let _ = tokio::signal::ctrl_c().await;
            };
            match tls {
                Some(config) => {
                    let listener = weave_server::tls::TlsListener::new(listener, config)?;
                    axum::serve(listener, router)
                        .with_graceful_shutdown(stop)
                        .await?;
                }
                None => {
                    axum::serve(listener, router)
                        .with_graceful_shutdown(stop)
                        .await?;
                }
            }
            app.shutdown().await;
            Ok(ExitCode::SUCCESS)
        }
        Command::Mcp { server } => {
            let app = app_from(
                server,
                cli.profiles_dir.clone(),
                cli.secrets.clone(),
                cli.allow_exec,
                cli.files,
                cli.browsers_dir.clone(),
                cli.api_keys.clone(),
            );
            weave_server::mcp::serve_stdio(app)
                .await
                .map_err(|e| anyhow::anyhow!(e))?;
            Ok(ExitCode::SUCCESS)
        }
        Command::Key(cmd) => {
            use weave_server::auth::{KeyStore, Scope};
            let store = KeyStore::new(Some(cli.api_keys.clone()));
            match cmd {
                KeyCmd::Create { name, scopes } => {
                    let scopes = scopes
                        .iter()
                        .map(|s| {
                            Scope::parse(s).ok_or_else(|| {
                                anyhow::anyhow!(
                                    "unknown scope '{s}' (read, run, write, profileAdmin, admin)"
                                )
                            })
                        })
                        .collect::<anyhow::Result<Vec<_>>>()?;
                    let (info, key) = store
                        .create(&name, &scopes)
                        .map_err(|e| anyhow::anyhow!(e))?;
                    let scopes: Vec<&str> = info.scopes.iter().map(|s| s.as_str()).collect();
                    eprintln!(
                        "key {} ({}) with scopes {}; it is shown only now:",
                        info.id,
                        info.name,
                        scopes.join(",")
                    );
                    println!("{key}");
                }
                KeyCmd::List => {
                    for k in store.list() {
                        let scopes: Vec<&str> = k.scopes.iter().map(|s| s.as_str()).collect();
                        println!("{}  {:<20} {}", k.id, k.name, scopes.join(","));
                    }
                }
                KeyCmd::Rm { id } => {
                    if !store.revoke(&id).map_err(|e| anyhow::anyhow!(e))? {
                        bail!("no key with id {id}");
                    }
                    eprintln!("revoked {id}");
                }
            }
            Ok(ExitCode::SUCCESS)
        }
        Command::Secret(cmd) => {
            let mut secrets = Secrets::load(&cli.secrets)?;
            match cmd {
                SecretCmd::Set { name, value } => {
                    let value = match value {
                        Some(v) => v,
                        None => {
                            eprint!("value for {name}: ");
                            let mut line = String::new();
                            std::io::stdin().read_line(&mut line)?;
                            line.trim_end_matches(['\r', '\n']).to_owned()
                        }
                    };
                    secrets.set(&name, &value);
                    secrets.save(&cli.secrets)?;
                    eprintln!("saved {name} in {}", cli.secrets.display());
                }
                SecretCmd::List => {
                    for n in secrets.names() {
                        println!("{n}");
                    }
                }
                SecretCmd::Rm { name } => {
                    if !secrets.remove(&name) {
                        bail!("no secret '{name}'");
                    }
                    secrets.save(&cli.secrets)?;
                }
            }
            Ok(ExitCode::SUCCESS)
        }
        Command::Browser(cmd) => {
            let dir = store.browsers_dir().to_path_buf();
            match cmd {
                BrowserCmd::Install { version } => {
                    use std::io::Write;
                    let mut last = 0u64;
                    let b = weave_browser::install::install(&dir, &version, |done, total| {
                        // One line, redrawn every few megabytes.
                        if done - last >= 4 << 20 || Some(done) == total {
                            last = done;
                            let mb = |b: u64| b as f64 / 1048576.0;
                            match total {
                                Some(t) => eprint!("\rdownloading {:.0}/{:.0} MB", mb(done), mb(t)),
                                None => eprint!("\rdownloading {:.0} MB", mb(done)),
                            }
                            let _ = std::io::stderr().flush();
                        }
                    })
                    .await?;
                    eprintln!();
                    eprintln!("installed {} at {}", b.version, b.dir.display());
                    eprintln!(
                        "pin it: weave profile create <id> --browser-version {}",
                        b.version
                    );
                    println!("{}", b.version);
                }
                BrowserCmd::List => {
                    let list = weave_browser::install::list(&dir);
                    if list.is_empty() {
                        eprintln!("no builds in {}", dir.display());
                    }
                    for b in list {
                        println!("{}\t{}", b.version, b.executable.display());
                    }
                }
                BrowserCmd::Available => {
                    for (channel, v) in weave_browser::install::channels().await? {
                        println!("{channel}\t{v}");
                    }
                }
                BrowserCmd::Rm { version } => {
                    if !weave_browser::install::remove(&dir, &version)? {
                        bail!("{version} is not installed in {}", dir.display());
                    }
                    eprintln!("removed {version}");
                }
            }
            Ok(ExitCode::SUCCESS)
        }
        Command::Fingerprints => {
            for p in weave_schema::builtin_presets() {
                println!("{}\t{}", p.name, p.description);
            }
            Ok(ExitCode::SUCCESS)
        }
        Command::Profile(cmd) => {
            match cmd {
                ProfileCmd::Clean {
                    id,
                    categories,
                    sites,
                    except_sites,
                    override_keep_sites,
                    confirm,
                    preview_token,
                    confirm_override,
                } => {
                    let spec = weave_schema::profile::CleanSpec {
                        categories: serde_json::from_value(json!(categories))?,
                        sites,
                        except_sites,
                        override_keep_sites,
                        confirm,
                        preview_token,
                        confirm_override,
                    };
                    let report = store
                        .clean(&id, spec, LockContext::default(), load_secrets()?)
                        .await?;
                    println!("{}", serde_json::to_string_pretty(&report)?);
                }
                ProfileCmd::Inspect { id } => {
                    let report = store.inspect(&id, LockContext::default()).await?;
                    println!("{}", serde_json::to_string_pretty(&report)?);
                }
                ProfileCmd::Signin { id } => {
                    let lock =
                        store.lock_for(&id, LockContext::default(), Holder::Login, &id, None)?;
                    let secrets = load_secrets()?;
                    let mut launch = store.launch_options(&store.load(&id)?)?;
                    launch.headless = false;
                    weave_profiles::apply_secrets(&mut launch, &secrets)?;
                    let mut driver = ChromeDriver::launch(launch).await?;
                    eprintln!(
                        "Sign in in Chrome. Close the window or press Ctrl+C here to close and save."
                    );
                    tokio::select! {
                        _ = tokio::signal::ctrl_c() => {},
                        _ = async {
                            while !driver.windows_closed().await {
                                tokio::time::sleep(std::time::Duration::from_millis(500)).await;
                            }
                        } => {}
                    }
                    driver.close().await?;
                    let checks = store.check_sign_in(&id, None, &secrets, &lock).await?;
                    println!("{}", serde_json::to_string_pretty(&checks)?);
                }
                ProfileCmd::CheckSignin { id, name } => {
                    let lock =
                        store.lock_for(&id, LockContext::default(), Holder::Check, &id, None)?;
                    let secrets = load_secrets()?;
                    let checks = store
                        .check_sign_in(&id, name.as_deref(), &secrets, &lock)
                        .await?;
                    println!("{}", serde_json::to_string_pretty(&checks)?);
                }
                ProfileCmd::Edit {
                    id,
                    patch,
                    confirm_fingerprint,
                    confirm_storage,
                } => {
                    let changes = serde_json::from_slice(&std::fs::read(patch)?)?;
                    let saved = store.update(
                        &id,
                        changes,
                        LockContext::default(),
                        weave_profiles::EditOptions {
                            admin: true,
                            profile_admin: true,
                            confirm_fingerprint,
                            confirm_storage,
                        },
                    )?;
                    println!("{}", serde_json::to_string_pretty(&saved)?);
                }
                ProfileCmd::SetSiteIsolation { id, enabled } => {
                    let saved = store.set_site_isolation(&id, enabled, LockContext::default())?;
                    println!("{}", serde_json::to_string_pretty(&saved)?);
                }
                ProfileCmd::Create {
                    storage,
                    site_isolation,
                    id,
                    preset,
                    tags,
                    proxy,
                    user_agent,
                    locale,
                    timezone,
                    screen,
                    headed,
                    browser_version,
                } => {
                    if let Some(v) = &browser_version {
                        weave_browser::install::find(store.browsers_dir(), v)?;
                    }
                    let profile = Profile {
                        id: id.clone(),
                        storage: storage.map(|mode| Storage {
                            mode,
                            keyring: None,
                        }),
                        site_isolation: Some(site_isolation),
                        data: Default::default(),
                        sign_in_checks: Default::default(),
                        tags,
                        browser: BrowserSpec {
                            headless: !headed,
                            version: browser_version,
                            ..Default::default()
                        },
                        fingerprint: Fingerprint {
                            preset,
                            user_agent,
                            locale,
                            timezone,
                            screen: screen.map(|(w, h)| Screen { w, h, dpr: 1.0 }),
                            ..Default::default()
                        },
                        proxy: proxy.map(|url| Proxy { url }),
                        variables: Default::default(),
                    };
                    let saved = store.create(&profile)?;
                    if let Some(warning) = weave_profiles::creation_warning(&profile, &saved) {
                        eprintln!("warning: {warning}");
                    }
                    eprintln!("created {}", store.root().join(&id).display());
                    println!("{}", serde_json::to_string_pretty(&saved)?);
                }
                ProfileCmd::List { tag } => {
                    let list = match tag {
                        Some(t) => store.with_tag(&t)?,
                        None => store.list()?,
                    };
                    for p in list {
                        let proxy = p.proxy.as_ref().map(|_| " proxy").unwrap_or("");
                        println!("{}\t{}{proxy}", p.id, p.tags.join(","));
                    }
                }
                ProfileCmd::Show { id } => {
                    println!("{}", serde_json::to_string_pretty(&store.load(&id)?)?);
                }
            }
            Ok(ExitCode::SUCCESS)
        }
    }
}
