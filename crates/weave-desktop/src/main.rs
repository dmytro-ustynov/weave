//! Weave desktop: starts the engine (REST API, MCP endpoint and web UI) on a
//! private localhost port inside the app, then opens a window on it.
//!
//! Data lives in `WEAVE_HOME` (default `~/Weave`, which is
//! `%USERPROFILE%\Weave` on Windows): `scenarios/`, `profiles/`, `out/`.
#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

use std::net::SocketAddr;
use std::path::PathBuf;

use tauri::{Manager, WebviewUrl, WebviewWindowBuilder, WindowEvent};
use weave_browser::LaunchOptions;
use weave_server::{App, AppConfig};

fn home_dir() -> PathBuf {
    if let Some(h) = std::env::var_os("WEAVE_HOME") {
        return PathBuf::from(h);
    }
    let user_home = weave_schema::paths::user_home().unwrap_or_else(|| PathBuf::from("."));
    user_home.join("Weave")
}

/// Start the engine on 127.0.0.1 with a free port; returns its address.
fn start_engine(rt: &tokio::runtime::Runtime) -> std::io::Result<(SocketAddr, App)> {
    let home = home_dir();
    for sub in ["scenarios", "profiles", "out"] {
        weave_schema::private_fs::create_dir_all(home.join(sub))?;
    }
    let app = App::new_desktop(AppConfig {
        scenarios_dir: home.join("scenarios"),
        profiles_dir: home.join("profiles"),
        out_dir: home.join("out"),
        secrets_path: Some(home.join("secrets.json")),
        schedules_dir: home.join("schedules"),
        // Programs from scenarios only when asked for: WEAVE_ALLOW_EXEC=1
        // or an empty `allow-exec` file in the Weave folder.
        browsers_dir: None,
        ui_state_path: Some(home.join("ui-state.json")),
        api_keys_path: Some(home.join("api-keys.json")),
        data_dir: Some(home.join("data")),
        max_browsers: std::env::var("WEAVE_MAX_BROWSERS")
            .ok()
            .and_then(|v| v.parse().ok()),
        settings_path: weave_server::settings::path(),
        allow_host_files: std::env::var("WEAVE_ALLOW_HOST_FILES").is_ok_and(|v| v == "1"),
        allow_exec: std::env::var("WEAVE_ALLOW_EXEC").is_ok_and(|v| v == "1")
            || home.join("allow-exec").exists(),
        // The desktop app shows browsers by default so you can watch runs.
        default_launch: LaunchOptions {
            headless: false,
            ..Default::default()
        },
    });
    let listener = rt.block_on(tokio::net::TcpListener::bind("127.0.0.1:0"))?;
    let addr = listener.local_addr()?;
    let router = weave_server::router(app.clone());
    {
        let app = app.clone();
        rt.spawn(async move { app.start_scheduler() });
    }
    rt.spawn(async move {
        if let Err(e) = axum::serve(listener, router).await {
            tracing::error!("engine stopped: {e}");
        }
    });
    tracing::info!("engine on http://{addr} (data in {})", home.display());
    Ok((addr, app))
}

/// Id of the Help menu's "Weave Guide" item.
const GUIDE_MENU_ID: &str = "weave-guide";

/// The standard macOS menu, with the guide in its Help menu. Other systems
/// have no menu bar; there the sidebar's Help button and F1 open the guide.
#[cfg(target_os = "macos")]
fn app_menu(handle: &tauri::AppHandle) -> tauri::Result<tauri::menu::Menu<tauri::Wry>> {
    use tauri::menu::{HELP_SUBMENU_ID, Menu, MenuItem, MenuItemKind};
    let menu = Menu::default(handle)?;
    if let Some(MenuItemKind::Submenu(help)) = menu.get(HELP_SUBMENU_ID) {
        help.append(&MenuItem::with_id(
            handle,
            GUIDE_MENU_ID,
            "Weave Guide",
            true,
            Some("CmdOrCtrl+?"),
        )?)?;
    }
    Ok(menu)
}

/// Show the how-to guide in the main window.
fn open_guide(app: &tauri::AppHandle) {
    if let Some(w) = app.get_webview_window("main") {
        let _ = w.set_focus();
        let _ = w.eval("window.__weaveOpenHelp && window.__weaveOpenHelp()");
    }
}

/// Run the editor's close check in the main window.
fn ask_ui_to_close(app: &tauri::AppHandle) {
    if let Some(w) = app.get_webview_window("main") {
        let _ = w.eval("window.__weaveRequestClose && window.__weaveRequestClose()");
    }
}

fn main() {
    tracing_subscriber::fmt()
        .with_env_filter(tracing_subscriber::EnvFilter::from_env("WEAVE_LOG"))
        .init();
    if !weave_server::has_ui() {
        eprintln!(
            "This build has no web UI. Run `npm --prefix ui ci && npm --prefix ui run build`, then rebuild."
        );
    }
    let rt = tokio::runtime::Builder::new_multi_thread()
        .enable_all()
        .build()
        .expect("tokio runtime");
    let (addr, engine) = start_engine(&rt).expect("start engine");
    let url = format!("http://{addr}/").parse().expect("valid url");

    let setup_engine = engine.clone();
    let window_engine = engine.clone();
    let builder = tauri::Builder::default();
    #[cfg(target_os = "macos")]
    let builder = builder.menu(app_menu);
    builder
        .on_menu_event(|app, event| {
            if event.id() == GUIDE_MENU_ID {
                open_guide(app);
            }
        })
        .setup(move |app| {
            WebviewWindowBuilder::new(app, "main", WebviewUrl::External(url))
                .title("Weave")
                .inner_size(1400.0, 900.0)
                .min_inner_size(960.0, 600.0)
                // Let the page receive dropped files (scenario JSON, folders).
                .disable_drag_drop_handler()
                .build()?;
            let handle = app.handle().clone();
            setup_engine.set_desktop(weave_server::DesktopHooks {
                quit: Box::new(move || handle.exit(0)),
            });
            Ok(())
        })
        .on_window_event(move |window, event| {
            // Ask the editor first: it may have unsaved scenarios. It calls
            // the engine's quit endpoint when it is fine to close.
            if let WindowEvent::CloseRequested { api, .. } = event
                && window_engine.ui_ready()
                && !window_engine.quit_confirmed()
            {
                api.prevent_close();
                ask_ui_to_close(window.app_handle());
            }
        })
        .build(tauri::generate_context!())
        .expect("build Tauri app")
        .run(move |app, event| match event {
            // Cmd+Q and the menu's Quit.
            tauri::RunEvent::ExitRequested {
                api, code: None, ..
            } if engine.ui_ready() && !engine.quit_confirmed() => {
                api.prevent_exit();
                ask_ui_to_close(app);
            }
            tauri::RunEvent::Exit => {
                // Close live browser sessions before quitting.
                rt.block_on(engine.shutdown());
            }
            _ => {}
        });
}
