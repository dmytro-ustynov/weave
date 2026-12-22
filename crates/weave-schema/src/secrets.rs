//! Secrets: passwords, API keys and proxy credentials kept out of scenario
//! and profile files. Files refer to them as `{{secret:name}}`.
//!
//! Values come from a JSON file (`{"name": "value"}`, readable only by the
//! owner) or from `WEAVE_SECRET_<NAME>` environment variables, which win.

use std::collections::BTreeMap;
use std::path::Path;

#[derive(Debug, Default)]
pub struct Secrets {
    values: BTreeMap<String, String>,
    /// Values handed out, including ones from the environment, so they can
    /// be masked too.
    used: std::sync::Mutex<Vec<String>>,
}

impl Clone for Secrets {
    fn clone(&self) -> Self {
        Self {
            values: self.values.clone(),
            used: std::sync::Mutex::new(self.used.lock().unwrap().clone()),
        }
    }
}

#[derive(Debug, thiserror::Error)]
pub enum SecretError {
    #[error("unknown secret '{0}' (add it with `weave secret set {0}` or WEAVE_SECRET_{1})")]
    Missing(String, String),
    #[error("secrets file {path}: {msg}")]
    File { path: String, msg: String },
}

fn env_name(name: &str) -> String {
    name.chars()
        .map(|c| {
            if c.is_ascii_alphanumeric() {
                c.to_ascii_uppercase()
            } else {
                '_'
            }
        })
        .collect()
}

impl Secrets {
    /// Read the file; a missing file means no secrets yet.
    pub fn load(path: &Path) -> Result<Self, SecretError> {
        let err = |msg: String| SecretError::File {
            path: path.display().to_string(),
            msg,
        };
        let text = match std::fs::read_to_string(path) {
            Ok(t) => t,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(Self::default()),
            Err(e) => return Err(err(e.to_string())),
        };
        let values = serde_json::from_str(&text).map_err(|e| err(e.to_string()))?;
        Ok(Self {
            values,
            used: Default::default(),
        })
    }

    /// Write the file with owner-only permissions.
    pub fn save(&self, path: &Path) -> Result<(), SecretError> {
        let err = |e: std::io::Error| SecretError::File {
            path: path.display().to_string(),
            msg: e.to_string(),
        };
        if let Some(dir) = path.parent().filter(|d| !d.as_os_str().is_empty()) {
            crate::private_fs::create_dir_all(dir).map_err(err)?;
        }
        let json = serde_json::to_string_pretty(&self.values).expect("serialises");
        crate::private_fs::write(path, json + "\n").map_err(err)?;
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            std::fs::set_permissions(path, std::fs::Permissions::from_mode(0o600)).map_err(err)?;
        }
        Ok(())
    }

    pub fn get(&self, name: &str) -> Option<String> {
        std::env::var(format!("WEAVE_SECRET_{}", env_name(name)))
            .ok()
            .or_else(|| self.values.get(name).cloned())
    }

    pub fn set(&mut self, name: &str, value: &str) {
        self.values.insert(name.to_owned(), value.to_owned());
    }

    pub fn remove(&mut self, name: &str) -> bool {
        self.values.remove(name).is_some()
    }

    /// Names in the file (environment secrets are not listed).
    pub fn names(&self) -> Vec<String> {
        self.values.keys().cloned().collect()
    }

    /// Value for a `secret:name` reference.
    pub fn lookup(&self, name: &str) -> Result<String, SecretError> {
        let v = self
            .get(name)
            .ok_or_else(|| SecretError::Missing(name.to_owned(), env_name(name)))?;
        self.used.lock().unwrap().push(v.clone());
        Ok(v)
    }

    /// Replace every `{{secret:name}}` in `text`; other templates stay.
    pub fn resolve(&self, text: &str) -> Result<String, SecretError> {
        let mut out = String::with_capacity(text.len());
        let mut rest = text;
        while let Some(start) = rest.find("{{") {
            let after = &rest[start + 2..];
            let Some(end) = after.find("}}") else { break };
            let inner = after[..end].trim();
            out.push_str(&rest[..start]);
            match inner.strip_prefix("secret:") {
                Some(name) => out.push_str(&self.lookup(name.trim())?),
                None => out.push_str(&rest[start..start + 2 + end + 2]),
            }
            rest = &after[end + 2..];
        }
        out.push_str(rest);
        Ok(out)
    }

    /// Hide secret values in text that leaves the engine (logs, reports).
    pub fn mask(&self, text: &str) -> String {
        let mut out = text.to_owned();
        let used = self.used.lock().unwrap();
        for v in self
            .values
            .values()
            .chain(used.iter())
            .filter(|v| v.len() >= 4)
        {
            out = out.replace(v.as_str(), "•••");
        }
        out
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn resolves_masks_and_round_trips() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("secrets.json");
        let mut s = Secrets::load(&path).unwrap();
        s.set("proxy-pass", "hunter22");
        s.save(&path).unwrap();
        let s = Secrets::load(&path).unwrap();
        assert_eq!(
            s.resolve("http://bob:{{secret:proxy-pass}}@h:1 {{inputs.x}}")
                .unwrap(),
            "http://bob:hunter22@h:1 {{inputs.x}}"
        );
        assert!(s.resolve("{{secret:nope}}").is_err());
        assert_eq!(s.mask("pw=hunter22"), "pw=•••");
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let mode = std::fs::metadata(&path).unwrap().permissions().mode();
            assert_eq!(mode & 0o777, 0o600);
        }
    }
}
