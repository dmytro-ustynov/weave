//! Per-user file grants shared by the desktop app, server and CLI.
use std::path::{Path, PathBuf};

use crate::AppError;
use serde::{Deserialize, Serialize};

#[derive(Debug, Default, Deserialize, Serialize, schemars::JsonSchema)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct Settings {
    pub allowed_folders: Vec<PathBuf>,
}

pub fn path() -> Option<PathBuf> {
    weave_schema::paths::user_home().map(|home| home.join(".weave/settings.json"))
}

impl Settings {
    pub fn load(path: Option<&Path>) -> Result<Self, AppError> {
        let Some(path) = path else {
            return Ok(Self::default());
        };
        match std::fs::read(path) {
            Ok(bytes) => serde_json::from_slice(&bytes)
                .map_err(|e| AppError::Internal(format!("{}: {e}", path.display()))),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(Self::default()),
            Err(e) => Err(e.into()),
        }
    }

    pub fn grants(path: Option<&Path>) -> Vec<PathBuf> {
        match Self::load(path) {
            Ok(settings) => settings
                .allowed_folders
                .into_iter()
                .filter(|p| p.is_absolute() && p.is_dir())
                .collect(),
            Err(e) => {
                tracing::warn!("Ignoring file grants: {e}");
                Vec::new()
            }
        }
    }

    pub async fn save(&self, path: Option<&Path>) -> Result<(), AppError> {
        let path = path.ok_or_else(|| AppError::Internal("No home folder configured".into()))?;
        let mut folders = Vec::new();
        for entry in &self.allowed_folders {
            let folder = weave_schema::paths::expand_tilde(&entry.to_string_lossy());
            if !folder.is_absolute() || !folder.is_dir() {
                return Err(AppError::BadRequest(format!(
                    "Enter an existing absolute folder: {}",
                    entry.display()
                )));
            }
            let folder = folder.canonicalize()?;
            if !folders.contains(&folder) {
                folders.push(folder);
            }
        }
        let bytes = serde_json::to_vec_pretty(&Self {
            allowed_folders: folders,
        })
        .map_err(|e| AppError::Internal(e.to_string()))?;
        weave_exec::shared::write_atomic(path, &bytes).await?;
        Ok(())
    }
}
