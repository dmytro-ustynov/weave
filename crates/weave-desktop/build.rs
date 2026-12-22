use std::path::Path;
use std::process::Command;
use std::time::SystemTime;

/// Newest modification time of any file under `path`.
fn newest(path: &Path) -> Option<SystemTime> {
    let meta = std::fs::metadata(path).ok()?;
    if meta.is_file() {
        return meta.modified().ok();
    }
    std::fs::read_dir(path)
        .ok()?
        .filter_map(|e| e.ok())
        .filter_map(|e| newest(&e.path()))
        .max()
}

/// Build the web UI (`ui/dist`) when it is missing or older than its
/// sources, so a plain `cargo run -p weave-desktop` always shows the
/// current UI.
fn ensure_ui() {
    let ui = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../ui");
    let sources = [
        "src",
        "public",
        "index.html",
        "package.json",
        "package-lock.json",
        "tsconfig.json",
        "vite.config.ts",
    ]
    .map(|f| ui.join(f));
    for s in &sources {
        println!("cargo:rerun-if-changed={}", s.display());
    }
    println!(
        "cargo:rerun-if-changed={}",
        ui.join("dist/index.html").display()
    );
    // CI jobs that get `ui/dist` from an earlier job set WEAVE_UI_PREBUILT=1.
    // A fresh checkout makes every source look newer than the downloaded
    // build, and those images have no Node.js, so trust the build as it is.
    println!("cargo:rerun-if-env-changed=WEAVE_UI_PREBUILT");
    if std::env::var_os("WEAVE_UI_PREBUILT").is_some_and(|v| v == "1") {
        assert!(
            ui.join("dist/index.html").is_file(),
            "WEAVE_UI_PREBUILT=1 but {} is missing; build the UI first with \
             `npm --prefix ui ci && npm --prefix ui run build`.",
            ui.join("dist/index.html").display()
        );
        return;
    }
    let built = newest(&ui.join("dist/index.html"));
    let changed = sources.iter().filter_map(|s| newest(s)).max();
    if built.is_some() && built >= changed {
        return;
    }
    let npm = if cfg!(windows) { "npm.cmd" } else { "npm" };
    let run = |args: &[&str]| {
        let ok = Command::new(npm)
            .args(args)
            .current_dir(&ui)
            .status()
            .map(|s| s.success())
            .unwrap_or(false);
        if !ok {
            panic!(
                "Could not build the web UI with `{npm} {}` in {}. Install Node.js 20+ \
                 (https://nodejs.org) or run `npm --prefix ui ci && npm --prefix ui run build` yourself.",
                args.join(" "),
                ui.display()
            );
        }
    };
    // A branch switch can leave npm's hidden lockfile newer than the
    // checkout even when direct dependencies are missing or incompatible.
    let deps_stale =
        newest(&ui.join("node_modules/.package-lock.json")) < newest(&ui.join("package-lock.json"));
    if deps_stale
        || !Command::new(npm)
            .args(["ls", "--depth=0", "--include=dev"])
            .current_dir(&ui)
            .output()
            .is_ok_and(|output| output.status.success())
    {
        run(&[
            "ci",
            "--include=dev",
            "--prefer-offline",
            "--no-audit",
            "--no-fund",
        ]);
    }
    run(&["run", "build"]);
}

fn main() {
    ensure_ui();
    tauri_build::build()
}
