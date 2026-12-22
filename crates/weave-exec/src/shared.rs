//! Data shared by every run in this process: list and table files that
//! many jobs take lines from at once, and global values and counters.
//!
//! Each file gets its own lock, so two jobs never take the same line and an
//! `add` is never lost. Files are rewritten through a temporary file and a
//! rename, so a crash leaves either the old or the new content.

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, OnceLock};

use serde_json::Value;

#[derive(Default)]
struct Shared {
    files: Mutex<HashMap<PathBuf, Arc<tokio::sync::Mutex<()>>>>,
    globals: Mutex<HashMap<String, Value>>,
}

fn shared() -> &'static Shared {
    static SHARED: OnceLock<Shared> = OnceLock::new();
    SHARED.get_or_init(Shared::default)
}

/// The lock for one file. Paths are made absolute first, so `a.txt` and
/// `./a.txt` share a lock.
pub(crate) fn file_lock(path: &Path) -> Arc<tokio::sync::Mutex<()>> {
    let key = std::path::absolute(path).unwrap_or_else(|_| path.to_owned());
    let mut files = shared().files.lock().expect("shared files lock");
    files.entry(key).or_default().clone()
}

/// Run `f` on the global values with the lock held.
pub fn with_globals<T>(f: impl FnOnce(&mut HashMap<String, Value>) -> T) -> T {
    let mut globals = shared().globals.lock().expect("globals lock");
    f(&mut globals)
}

/// Write `content` to `path` through a temporary file in the same folder.
pub async fn write_atomic(path: &Path, content: &[u8]) -> std::io::Result<()> {
    if let Some(dir) = path.parent().filter(|d| !d.as_os_str().is_empty()) {
        weave_schema::private_fs::create_dir_all(dir)?;
    }
    let tmp = tempfile::NamedTempFile::new_in(path.parent().unwrap_or(Path::new(".")))?;
    let (file, tmp) = tmp.into_parts();
    let mut file = tokio::fs::File::from_std(file);
    use tokio::io::AsyncWriteExt;
    file.write_all(content).await?;
    file.flush().await?;
    #[cfg(unix)]
    file.set_permissions(weave_schema::private_fs::replacement_permissions(path)?)
        .await?;
    drop(file);
    tmp.persist(path).map_err(|e| e.error)
}

/// File content, or empty text when the file does not exist yet.
pub(crate) async fn read_or_empty(path: &Path) -> std::io::Result<String> {
    match tokio::fs::read_to_string(path).await {
        Ok(s) => Ok(s),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(String::new()),
        Err(e) => Err(e),
    }
}
