use std::collections::BTreeMap;

use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use serde_json::Value;

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct SignInCheck {
    /// HTTP or HTTPS page to open headlessly.
    pub url: String,
    /// Standard Weave element target, such as a CSS string or role object.
    pub target: Value,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "lowercase")]
pub enum Retention {
    #[default]
    Keep,
    Clear,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(default, rename_all = "camelCase", deny_unknown_fields)]
pub struct AfterRun {
    pub cookies: Retention,
    pub storage: Retention,
    pub cache: Retention,
    pub history: Retention,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(default, rename_all = "camelCase", deny_unknown_fields)]
pub struct ProfileData {
    /// Hostnames to keep, including their subdomains.
    pub keep_sites: Vec<String>,
    pub after_run: AfterRun,
}

impl ProfileData {
    fn is_default(&self) -> bool {
        self.keep_sites.is_empty() && self.after_run == AfterRun::default()
    }
}

#[derive(
    Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize, JsonSchema,
)]
#[serde(rename_all = "camelCase")]
pub enum CleanCategory {
    Cookies,
    Storage,
    Cache,
    History,
    Logins,
    Autofill,
    Permissions,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct CleanSpec {
    /// Explicit categories. An empty selection is rejected.
    pub categories: std::collections::BTreeSet<CleanCategory>,
    /// Only these hosts and their subdomains. Omit for all sites.
    #[serde(default)]
    pub sites: Vec<String>,
    /// Additional hosts to protect for this operation.
    #[serde(default)]
    pub except_sites: Vec<String>,
    /// Ignore saved keepSites for this operation only.
    #[serde(default)]
    pub override_keep_sites: bool,
    /// False returns a preview without cleaning.
    #[serde(default)]
    pub confirm: bool,
    /// Required with confirm=true. Copy previewToken from the matching preview.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub preview_token: Option<String>,
    /// Separate confirmation required when overriding keepSites.
    #[serde(default)]
    pub confirm_override: bool,
}

/// Manifest of a browser profile (`profile.json`). Chromium's own data
/// (cookies, storage, cache) lives next to it in `user-data/`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct Profile {
    pub id: String,
    /// Saved retention preferences. Automatic clearing is not active yet.
    #[serde(default, skip_serializing_if = "ProfileData::is_default")]
    pub data: ProfileData,
    /// Chosen at creation. Old manifests without storage keep their original login backend.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub storage: Option<Storage>,
    /// Defaults to true at creation and false for legacy manifests.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub site_isolation: Option<bool>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub tags: Vec<String>,
    /// Named, user-configured checks. Results live outside the manifest.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub sign_in_checks: BTreeMap<String, SignInCheck>,
    #[serde(default)]
    pub browser: BrowserSpec,
    #[serde(default)]
    pub fingerprint: Fingerprint,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub proxy: Option<Proxy>,
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub variables: BTreeMap<String, Value>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct Storage {
    pub mode: StorageMode,
    /// Linux private profiles must reopen with the same keyring.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub keyring: Option<Keyring>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "lowercase")]
pub enum StorageMode {
    Private,
    Shareable,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "lowercase")]
pub enum Keyring {
    Libsecret,
    Kwallet5,
    Kwallet6,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct BrowserSpec {
    #[serde(default = "default_engine")]
    pub engine: String,
    /// Explicit browser executable; auto-detected when absent.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub executable: Option<String>,
    /// Pinned Chrome for Testing build from the browsers folder, e.g.
    /// `131.0.6778.204` (or a milestone like `131` for the newest installed
    /// build of it). Install with `weave browser install`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub version: Option<String>,
    #[serde(default = "default_true")]
    pub headless: bool,
}

impl Default for BrowserSpec {
    fn default() -> Self {
        Self {
            engine: default_engine(),
            executable: None,
            version: None,
            headless: true,
        }
    }
}

fn default_engine() -> String {
    "chromium".into()
}
fn default_true() -> bool {
    true
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct Fingerprint {
    /// Built-in preset (`weave fingerprint list`). Fields left out here are
    /// filled from the preset, picked by `noiseSeed`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub preset: Option<String>,
    /// May contain `{chromeVersion}` or `{chromeMajor}`, filled in with the
    /// real browser's version at launch.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub user_agent: Option<String>,
    /// `navigator.platform`, e.g. `MacIntel`, `Win32`, `Linux x86_64`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub platform: Option<String>,
    /// Client-hints platform: `macOS`, `Windows` or `Linux`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub ua_platform: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub platform_version: Option<String>,
    /// `arm` or `x86`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub architecture: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub hardware_concurrency: Option<u32>,
    /// GiB, as `navigator.deviceMemory` reports it (0.25 to 8).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub device_memory: Option<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub webgl: Option<Webgl>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub screen: Option<Screen>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub locale: Option<String>,
    /// IANA zone, or `auto-from-proxy`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub timezone: Option<String>,
    /// Seed for canvas, audio and WebGL noise; stable per profile.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub noise_seed: Option<u64>,
}

/// What `WEBGL_debug_renderer_info` reports.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct Webgl {
    pub vendor: String,
    pub renderer: String,
}

#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct Screen {
    pub w: u32,
    pub h: u32,
    #[serde(default = "default_dpr")]
    pub dpr: f64,
}

fn default_dpr() -> f64 {
    1.0
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct Proxy {
    /// `http://`, `https://` or `socks5://` URL. Put passwords in
    /// `{{secret:name}}` references, never in plain text.
    pub url: String,
}
