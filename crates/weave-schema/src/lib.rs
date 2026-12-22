//! Open, shareable file formats for Weave.
//!
//! A scenario is a directed graph of typed steps stored as JSON. This crate
//! defines the Rust types, generates the published JSON Schema and checks the
//! graph rules that a schema alone cannot express.

pub mod fingerprint;
pub mod paths;
pub mod private_fs;
pub mod profile;
pub mod scenario;
pub mod secrets;
pub mod step_docs;
pub mod steps;
pub mod validate;

pub use fingerprint::{FingerprintPreset, builtin_presets, find_preset};
pub use profile::Profile;
pub use scenario::{Scenario, Step};
pub use secrets::Secrets;
pub use validate::{Issue, Severity, validate};

/// Current version of the scenario file format.
pub const FORMAT_VERSION: u32 = 1;

/// JSON Schema for scenario files, as a pretty-printed string.
pub fn scenario_json_schema() -> String {
    let schema = schemars::schema_for!(Scenario);
    serde_json::to_string_pretty(&schema).expect("schema serialises")
}

/// JSON Schema for profile manifests, as a pretty-printed string.
pub fn profile_json_schema() -> String {
    let schema = schemars::schema_for!(Profile);
    serde_json::to_string_pretty(&schema).expect("schema serialises")
}

/// Errors when loading a file.
#[derive(Debug, thiserror::Error)]
pub enum LoadError {
    #[error("invalid JSON: {0}")]
    Json(#[from] serde_json::Error),
    #[error("unsupported formatVersion {found}; this build reads up to {FORMAT_VERSION}")]
    Version { found: u32 },
}

impl Scenario {
    /// Parse a scenario from JSON text and check its format version.
    pub fn from_json(text: &str) -> Result<Self, LoadError> {
        let s: Scenario = serde_json::from_str(text)?;
        if s.format_version > FORMAT_VERSION {
            return Err(LoadError::Version {
                found: s.format_version,
            });
        }
        Ok(s)
    }

    /// Serialise as pretty JSON with stable field order.
    pub fn to_json(&self) -> String {
        serde_json::to_string_pretty(self).expect("scenario serialises")
    }
}
