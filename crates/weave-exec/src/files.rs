//! The same path checks apply to runner steps and QuickJS helpers.
use crate::RunEnv;
use std::io::ErrorKind;
use std::path::{Path, PathBuf};

/// Resolve existing ancestors even for a write to a new, nested directory.
/// A dangling symlink is an error, never a missing output file.
fn real(path: &Path) -> Result<PathBuf, String> {
    let absolute = std::path::absolute(path).map_err(|e| e.to_string())?;
    let mut cursor = absolute.as_path();
    let mut missing = Vec::new();
    loop {
        match cursor.symlink_metadata() {
            Ok(_) => {
                let mut resolved = cursor
                    .canonicalize()
                    .map_err(|e| format!("{}: {e}", cursor.display()))?;
                for name in missing.into_iter().rev() {
                    resolved.push(name);
                }
                return Ok(resolved);
            }
            Err(e) if e.kind() == ErrorKind::NotFound => {
                let Some(name) = cursor.file_name() else {
                    return Err(format!("Cannot resolve {}", path.display()));
                };
                missing.push(name);
                cursor = cursor.parent().ok_or_else(|| e.to_string())?;
            }
            Err(e) => return Err(format!("{}: {e}", path.display())),
        }
    }
}

pub fn within(root: &Path, path: &Path) -> Result<PathBuf, String> {
    let target = real(path)?;
    if target.starts_with(real(root)?) {
        Ok(target)
    } else {
        Err(format!("'{}' is outside the folder", path.display()))
    }
}

#[derive(Clone)]
pub(crate) struct Files {
    pub base: PathBuf,
    roots: Vec<PathBuf>,
    unrestricted: bool,
}

impl Files {
    pub fn new(out: &Path, env: &RunEnv) -> Self {
        let roots = std::iter::once(out)
            .chain(env.scenario_dir.as_deref())
            .chain(env.data_dir.as_deref())
            .chain(env.allowed_folders.iter().map(PathBuf::as_path))
            .filter_map(|root| real(root).ok())
            .collect();
        Self {
            base: out.to_owned(),
            roots,
            unrestricted: env.allow_host_files,
        }
    }

    pub fn resolve(&self, name: &str) -> Result<PathBuf, String> {
        self.check(&self.base.join(weave_schema::paths::expand_tilde(name)))
    }

    /// Validate the target but keep the directory entry for unlink and rename.
    pub fn entry(&self, name: &str) -> Result<PathBuf, String> {
        self.checked_entry(&self.base.join(weave_schema::paths::expand_tilde(name)))
    }

    pub fn checked_entry(&self, path: &Path) -> Result<PathBuf, String> {
        let target = self.check(path)?;
        if path.is_symlink() {
            if let Some(parent) = path.parent() {
                self.check(parent)?;
            }
            return Ok(path.to_owned());
        }
        Ok(target)
    }

    pub fn check(&self, path: &Path) -> Result<PathBuf, String> {
        if self.unrestricted {
            return Ok(path.to_owned());
        }
        #[cfg(windows)]
        if path.components().any(
            |c| matches!(c, std::path::Component::Normal(n) if n.to_string_lossy().contains(':')),
        ) {
            return Err("NTFS alternate streams are not allowed".into());
        }
        let target = real(path)?;
        // A grant containing the home folder must not let a scenario
        // change its own permissions or move the settings directory.
        if let Some(home) = weave_schema::paths::user_home()
            && let Ok(config) = real(&home.join(".weave"))
            && (target.starts_with(&config) || config.starts_with(&target))
        {
            return Err("Weave settings are protected".into());
        }
        if self.roots.iter().any(|root| target.starts_with(root)) {
            Ok(target)
        } else {
            Err(format!(
                "'{}' is outside the allowed folders. Add its folder in Settings or use --allow-host-files.",
                path.display()
            ))
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn roots_and_overrides() {
        let tmp = tempfile::tempdir().unwrap();
        let root = tmp.path();
        let env = RunEnv {
            scenario_dir: Some(root.join("scenarios/shop")),
            data_dir: Some(root.join("data")),
            allowed_folders: vec![root.join("shared")],
            ..Default::default()
        };
        let files = Files::new(&root.join("out"), &env);
        assert!(files.resolve("nested/report.csv").is_ok());
        for p in ["data/input", "scenarios/shop/f.js", "shared/report"] {
            assert!(files.check(&root.join(p)).is_ok());
        }
        for p in ["scenarios/other", "data2/input", "private"] {
            assert!(files.check(&root.join(p)).is_err());
        }
        assert!(files.resolve("../private").is_err());
        if let Some(home) = weave_schema::paths::user_home() {
            assert!(files.resolve("~/outside").is_err());
            let allowed = Files::new(&home, &RunEnv::default());
            assert!(allowed.resolve("~/inside").is_ok());
        }
        let open = Files::new(
            root,
            &RunEnv {
                allow_host_files: true,
                ..env
            },
        );
        assert!(open.resolve("../private").is_ok());
    }

    #[cfg(unix)]
    #[test]
    fn rejects_symlink_escapes_even_for_new_files() {
        use std::os::unix::fs::symlink;
        let tmp = tempfile::tempdir().unwrap();
        let out = tmp.path().join("out");
        std::fs::create_dir(&out).unwrap();
        symlink(tmp.path(), out.join("escape")).unwrap();
        symlink(tmp.path().join("missing"), out.join("dangling")).unwrap();
        let files = Files::new(&out, &RunEnv::default());
        for name in ["escape", "escape/new/file", "dangling", "dangling/new"] {
            assert!(files.resolve(name).is_err(), "{name}");
        }
    }
}
