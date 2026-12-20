//! Pinned browser builds: download Chrome for Testing into a folder and
//! launch a fixed version instead of the installed, auto-updating Chrome.
//!
//! Builds live in `<browsers dir>/chrome-<version>-<platform>/`. Versions
//! come from Google's Chrome for Testing feed; `stable`, `beta`, `dev`,
//! `canary` or a milestone like `131` resolve to a full version.

use std::path::{Path, PathBuf};
use std::time::Duration;

use futures::StreamExt;
use serde::Serialize;
use serde_json::Value;
use tokio::io::AsyncWriteExt;

const FEED: &str = "https://googlechromelabs.github.io/chrome-for-testing";
const DOWNLOADS: &str = "https://storage.googleapis.com/chrome-for-testing-public";

#[derive(Debug, thiserror::Error)]
pub enum InstallError {
    #[error("{0}")]
    Net(String),
    #[error("{0}")]
    Io(#[from] std::io::Error),
    #[error("{0}")]
    BadArchive(String),
    #[error("{0}")]
    Invalid(String),
}

type Result<T> = std::result::Result<T, InstallError>;

fn net(e: impl std::fmt::Display) -> InstallError {
    InstallError::Net(e.to_string())
}

/// Chrome for Testing's name for this machine.
pub fn platform() -> &'static str {
    match (std::env::consts::OS, std::env::consts::ARCH) {
        ("macos", "aarch64") => "mac-arm64",
        ("macos", _) => "mac-x64",
        ("windows", "x86") => "win32",
        ("windows", _) => "win64",
        _ => "linux64",
    }
}

/// An installed build.
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Installed {
    pub version: String,
    pub platform: String,
    pub executable: PathBuf,
    pub dir: PathBuf,
}

fn is_full_version(s: &str) -> bool {
    let parts: Vec<_> = s.split('.').collect();
    parts.len() == 4
        && parts
            .iter()
            .all(|p| !p.is_empty() && p.bytes().all(|b| b.is_ascii_digit()))
}

fn build_dir(root: &Path, version: &str) -> PathBuf {
    root.join(format!("chrome-{version}-{}", platform()))
}

/// The browser binary inside an unpacked build.
fn executable_in(dir: &Path) -> PathBuf {
    let p = platform();
    let base = dir.join(format!("chrome-{p}"));
    if p.starts_with("mac") {
        base.join("Google Chrome for Testing.app/Contents/MacOS/Google Chrome for Testing")
    } else if p.starts_with("win") {
        base.join("chrome.exe")
    } else {
        base.join("chrome")
    }
}

/// Installed builds for this platform, newest first.
pub fn list(root: &Path) -> Vec<Installed> {
    let suffix = format!("-{}", platform());
    let mut out: Vec<Installed> = std::fs::read_dir(root)
        .into_iter()
        .flatten()
        .flatten()
        .filter_map(|e| {
            let name = e.file_name().to_string_lossy().into_owned();
            let version = name
                .strip_prefix("chrome-")?
                .strip_suffix(&suffix)?
                .to_owned();
            let dir = e.path();
            let executable = executable_in(&dir);
            (is_full_version(&version) && executable.exists()).then(|| Installed {
                version,
                platform: platform().to_owned(),
                executable,
                dir,
            })
        })
        .collect();
    out.sort_by_key(|b| std::cmp::Reverse(version_key(&b.version)));
    out
}

fn version_key(v: &str) -> Vec<u32> {
    v.split('.').map(|p| p.parse().unwrap_or(0)).collect()
}

/// The executable of an installed version, or a helpful error.
pub fn find(root: &Path, version: &str) -> Result<PathBuf> {
    let builds = list(root);
    // A milestone ("131") picks the newest installed build of it.
    let hit = if is_full_version(version) {
        builds.iter().find(|b| b.version == version)
    } else {
        builds
            .iter()
            .find(|b| b.version.split('.').next() == Some(version))
    };
    match hit {
        Some(b) => Ok(b.executable.clone()),
        None => Err(InstallError::Invalid(format!(
            "browser {version} is not installed in {}; run `weave browser install {version}`{}",
            root.display(),
            if builds.is_empty() {
                String::new()
            } else {
                format!(
                    " (installed: {})",
                    builds
                        .iter()
                        .map(|b| b.version.as_str())
                        .collect::<Vec<_>>()
                        .join(", ")
                )
            }
        ))),
    }
}

fn client() -> Result<reqwest::Client> {
    reqwest::Client::builder()
        .connect_timeout(Duration::from_secs(20))
        .build()
        .map_err(net)
}

async fn feed(name: &str) -> Result<Value> {
    let res = client()?
        .get(format!("{FEED}/{name}"))
        .send()
        .await
        .map_err(net)?;
    if !res.status().is_success() {
        return Err(net(format!("{name}: {}", res.status())));
    }
    res.json().await.map_err(net)
}

/// Full version for `stable`/`beta`/`dev`/`canary`, a milestone, or a full
/// version (returned as is).
pub async fn resolve(spec: &str) -> Result<String> {
    let spec = spec.trim();
    if is_full_version(spec) {
        return Ok(spec.to_owned());
    }
    let lower = spec.to_ascii_lowercase();
    if matches!(lower.as_str(), "stable" | "beta" | "dev" | "canary") {
        let v = feed("last-known-good-versions.json").await?;
        let mut channel = lower.clone();
        channel[..1].make_ascii_uppercase();
        return v["channels"][&channel]["version"]
            .as_str()
            .map(str::to_owned)
            .ok_or_else(|| InstallError::Invalid(format!("no {lower} version in the feed")));
    }
    if !spec.is_empty() && spec.bytes().all(|b| b.is_ascii_digit()) {
        let v = feed("latest-versions-per-milestone.json").await?;
        return v["milestones"][spec]["version"]
            .as_str()
            .map(str::to_owned)
            .ok_or_else(|| {
                InstallError::Invalid(format!(
                    "Chrome for Testing has no build for milestone {spec}"
                ))
            });
    }
    Err(InstallError::Invalid(format!(
        "'{spec}' is not a version: use stable, beta, dev, canary, a milestone like 131, or a full version like 131.0.6778.204"
    )))
}

/// Channel versions for `weave browser available`.
pub async fn channels() -> Result<Vec<(String, String)>> {
    let v = feed("last-known-good-versions.json").await?;
    Ok(["Stable", "Beta", "Dev", "Canary"]
        .iter()
        .filter_map(|c| {
            v["channels"][*c]["version"]
                .as_str()
                .map(|ver| (c.to_ascii_lowercase(), ver.to_owned()))
        })
        .collect())
}

/// Download and unpack a build. `progress(done, total)` gets byte counts.
pub async fn install(
    root: &Path,
    spec: &str,
    mut progress: impl FnMut(u64, Option<u64>),
) -> Result<Installed> {
    let version = resolve(spec).await?;
    let dir = build_dir(root, &version);
    if executable_in(&dir).exists() {
        return Ok(installed(&version, dir));
    }
    tokio::fs::create_dir_all(root).await?;
    let p = platform();
    let url = format!("{DOWNLOADS}/{version}/{p}/chrome-{p}.zip");
    let res = client()?.get(&url).send().await.map_err(net)?;
    if res.status() == reqwest::StatusCode::NOT_FOUND {
        return Err(InstallError::Invalid(format!(
            "Chrome for Testing has no {version} build for {p}"
        )));
    }
    if !res.status().is_success() {
        return Err(net(format!("download: {}", res.status())));
    }
    let total = res.content_length();
    let zip_path = root.join(format!(".chrome-{version}-{p}.zip.part"));
    let mut file = tokio::fs::File::create(&zip_path).await?;
    let mut done = 0u64;
    let mut stream = res.bytes_stream();
    while let Some(chunk) = stream.next().await {
        let chunk = chunk.map_err(net)?;
        file.write_all(&chunk).await?;
        done += chunk.len() as u64;
        progress(done, total);
    }
    file.flush().await?;
    drop(file);

    // Unpack next to the final folder, then move it in place, so a broken
    // download never looks installed.
    let tmp = root.join(format!(".chrome-{version}-{p}.tmp"));
    let _ = tokio::fs::remove_dir_all(&tmp).await;
    let (zp, tp) = (zip_path.clone(), tmp.clone());
    tokio::task::spawn_blocking(move || unpack(&zp, &tp))
        .await
        .map_err(|e| InstallError::BadArchive(e.to_string()))??;
    let _ = tokio::fs::remove_file(&zip_path).await;
    if !executable_in(&tmp).exists() {
        let _ = tokio::fs::remove_dir_all(&tmp).await;
        return Err(InstallError::BadArchive(
            "the archive does not contain the browser where expected".into(),
        ));
    }
    let _ = tokio::fs::remove_dir_all(&dir).await;
    tokio::fs::rename(&tmp, &dir).await?;
    Ok(installed(&version, dir))
}

fn installed(version: &str, dir: PathBuf) -> Installed {
    Installed {
        version: version.to_owned(),
        platform: platform().to_owned(),
        executable: executable_in(&dir),
        dir,
    }
}

/// Unzip keeping Unix permissions and symlinks (macOS app bundles need both).
fn unpack(zip_path: &Path, into: &Path) -> Result<()> {
    let bad = |e: zip::result::ZipError| InstallError::BadArchive(e.to_string());
    let mut archive = zip::ZipArchive::new(std::fs::File::open(zip_path)?).map_err(bad)?;
    std::fs::create_dir_all(into)?;
    for i in 0..archive.len() {
        let mut entry = archive.by_index(i).map_err(bad)?;
        let Some(rel) = entry.enclosed_name() else {
            return Err(InstallError::BadArchive(format!(
                "unsafe path in archive: {}",
                entry.name()
            )));
        };
        let out = into.join(rel);
        #[cfg(unix)]
        let mode = entry.unix_mode();
        if entry.is_dir() {
            std::fs::create_dir_all(&out)?;
            continue;
        }
        if let Some(parent) = out.parent() {
            std::fs::create_dir_all(parent)?;
        }
        #[cfg(unix)]
        if mode.is_some_and(|m| m & 0o170000 == 0o120000) {
            let mut target = String::new();
            std::io::Read::read_to_string(&mut entry, &mut target)?;
            let _ = std::fs::remove_file(&out);
            std::os::unix::fs::symlink(&target, &out)?;
            continue;
        }
        let mut f = std::fs::File::create(&out)?;
        std::io::copy(&mut entry, &mut f)?;
        #[cfg(unix)]
        if let Some(m) = mode {
            use std::os::unix::fs::PermissionsExt;
            std::fs::set_permissions(&out, std::fs::Permissions::from_mode(m & 0o777))?;
        }
    }
    Ok(())
}

/// Delete an installed build. Returns false if it was not there.
pub fn remove(root: &Path, version: &str) -> Result<bool> {
    if !is_full_version(version) {
        return Err(InstallError::Invalid(format!(
            "give the full version to remove, e.g. one from `weave browser list`, not '{version}'"
        )));
    }
    let dir = build_dir(root, version);
    if !dir.exists() {
        return Ok(false);
    }
    std::fs::remove_dir_all(&dir)?;
    Ok(true)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn versions_and_listing() {
        assert!(is_full_version("131.0.6778.204"));
        assert!(!is_full_version("131"));
        assert!(!is_full_version("131.0.x.1"));
        let tmp = tempfile::tempdir().unwrap();
        for v in ["131.0.6778.204", "133.0.6943.53"] {
            let exe = executable_in(&build_dir(tmp.path(), v));
            std::fs::create_dir_all(exe.parent().unwrap()).unwrap();
            std::fs::write(&exe, "").unwrap();
        }
        std::fs::create_dir_all(tmp.path().join("chrome-1.2.3.4-other")).unwrap();
        let l = list(tmp.path());
        assert_eq!(
            l.iter().map(|b| b.version.as_str()).collect::<Vec<_>>(),
            ["133.0.6943.53", "131.0.6778.204"]
        );
        assert!(
            find(tmp.path(), "131")
                .unwrap()
                .ends_with(executable_in(Path::new("")).file_name().unwrap())
        );
        let e = find(tmp.path(), "120").unwrap_err().to_string();
        assert!(
            e.contains("installed: 133.0.6943.53, 131.0.6778.204"),
            "{e}"
        );
        assert!(remove(tmp.path(), "131.0.6778.204").unwrap());
        assert!(!remove(tmp.path(), "131.0.6778.204").unwrap());
        assert!(remove(tmp.path(), "131").is_err());
    }
}
