use std::fs;
use std::io;
use std::path::{Path, PathBuf};
use tempfile::TempDir;
use weave_schema::private_fs;

use super::{ProfileReport, domain};

const DATABASES: &[(&str, &str)] = &[
    ("Cookies", "cookies"),
    ("Network/Cookies", "cookies"),
    ("History", "history"),
    ("Login Data", "logins"),
    ("Web Data", "logins"),
];

pub(crate) const FOLDERS: &[(&str, &[&str])] = &[
    (
        "storage",
        &[
            "Local Storage",
            "Session Storage",
            "IndexedDB",
            "Service Worker",
            "File System",
            "shared_proto_db",
        ],
    ),
    ("cache", &["Cache", "Code Cache", "GPUCache", "DawnCache"]),
    (
        "history",
        &["Visited Links", "Top Sites", "Favicons", "Shortcuts"],
    ),
    ("settings", &["Preferences"]),
];

pub(super) struct Snapshot {
    temp: TempDir,
    pub databases: Vec<(&'static str, PathBuf)>,
}

fn metadata(path: &Path) -> io::Result<Option<fs::Metadata>> {
    match path.symlink_metadata() {
        Ok(m) if m.is_symlink() => Err(io::Error::other("skipping link")),
        Ok(m) => Ok(Some(m)),
        Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(None),
        Err(e) => Err(e),
    }
}

// Chromium encodes an origin as scheme_host_port. Never guess an origin
// for shared directories, hashed cache names or opaque storage keys.
fn folder_domain(name: &str) -> Option<String> {
    let name = name
        .strip_suffix(".indexeddb.leveldb")
        .or_else(|| name.strip_suffix(".indexeddb.blob"))
        .unwrap_or(name);
    let rest = name
        .strip_prefix("https_")
        .or_else(|| name.strip_prefix("http_"))?;
    let (host, port) = rest.rsplit_once('_')?;
    port.parse::<u16>().ok()?;
    domain(host)
}

fn measure(path: &Path, origins: bool, report: &mut ProfileReport, incomplete: &mut bool) -> u64 {
    let mut stack = vec![(path.to_owned(), None::<String>)];
    let mut bytes = 0;
    while let Some((entry, site)) = stack.pop() {
        let meta = match metadata(&entry) {
            Ok(Some(meta)) => meta,
            Ok(None) if entry == path => continue,
            _ => {
                *incomplete = true;
                continue;
            }
        };
        if meta.is_file() {
            bytes += meta.len();
            if let Some(key) = site {
                report.sites.entry(key).or_default().storage_bytes += meta.len();
            }
        } else if meta.is_dir() {
            let Ok(children) = fs::read_dir(&entry) else {
                *incomplete = true;
                continue;
            };
            for child in children {
                let Ok(child) = child else {
                    *incomplete = true;
                    continue;
                };
                let key = if origins && entry == path {
                    child.file_name().to_str().and_then(folder_domain)
                } else {
                    site.clone()
                };
                stack.push((child.path(), key));
            }
        }
    }
    bytes
}

fn copy_database(source: &Path, dest: &Path, bytes: &mut u64) -> io::Result<bool> {
    let mut present = false;
    for suffix in ["", "-wal", "-journal", "-shm"] {
        let file = source.with_file_name(format!(
            "{}{suffix}",
            source.file_name().unwrap().to_string_lossy()
        ));
        let Some(meta) = metadata(&file)? else {
            continue;
        };
        if !meta.is_file() {
            return Err(io::Error::other("not a regular database"));
        }
        *bytes += meta.len();
        if suffix.is_empty() {
            present = true;
        }
        // SQLite rebuilds the shared memory index in the private copy.
        if present && suffix != "-shm" {
            let out = dest.with_file_name(format!(
                "{}{suffix}",
                dest.file_name().unwrap().to_string_lossy()
            ));
            io::copy(
                &mut fs::File::open(file)?,
                &mut private_fs::create_new(&out)?,
            )?;
        }
    }
    Ok(present)
}

pub(super) fn snapshot(dir: &Path, report: &mut ProfileReport) -> io::Result<Snapshot> {
    let mut builder = tempfile::Builder::new();
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        builder.permissions(fs::Permissions::from_mode(0o700));
    }
    let temp = builder.prefix("weave-inspect-").tempdir()?;
    let mut snapshot = Snapshot {
        temp,
        databases: Vec::new(),
    };
    let data = dir.join(crate::USER_DATA);
    let root = data.join("Default");
    for key in [
        "storage", "cache", "history", "logins", "cookies", "settings",
    ] {
        report.category_bytes.insert(key, 0);
    }
    for path in [data.as_path(), root.as_path()] {
        match metadata(path) {
            Ok(Some(meta)) if meta.is_dir() => (),
            Ok(None) => return Ok(snapshot),
            _ => {
                report
                    .warnings
                    .push("Browser data directory is inaccessible or linked.".into());
                report.saved_logins = None;
                report.autofill = None;
                return Ok(snapshot);
            }
        }
    }
    for &(key, names) in FOLDERS {
        let mut incomplete = false;
        for name in names {
            let origins = matches!(*name, "IndexedDB" | "Service Worker");
            let size = measure(&root.join(name), origins, report, &mut incomplete);
            *report.category_bytes.entry(key).or_default() += size;
        }
        if incomplete {
            report
                .warnings
                .push(format!("Skipped linked or unreadable entries in {key}."));
        }
    }
    for (i, &(name, key)) in DATABASES.iter().enumerate() {
        if name == "Network/Cookies" && metadata(&root.join("Network")).is_err() {
            report
                .warnings
                .push("Skipped linked or unreadable Network folder.".into());
            continue;
        }
        let dest = snapshot.temp.path().join(format!("db{i}"));
        match copy_database(
            &root.join(name),
            &dest,
            report.category_bytes.entry(key).or_default(),
        ) {
            Ok(true) => snapshot.databases.push((name, dest)),
            Ok(false) => (),
            Err(_) => report.database_warning(name),
        }
    }
    report.total_bytes = report.category_bytes.values().sum();
    Ok(snapshot)
}
