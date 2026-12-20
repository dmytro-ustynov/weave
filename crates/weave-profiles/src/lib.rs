//! Browser profiles on disk.
//!
//! ```text
//! profiles/
//!   acc-0042/
//!     profile.json   manifest (fingerprint, proxy, variables)
//!     user-data/     Chromium's own data: cookies, storage, cache
//!     .lock          present while a run uses the profile
//! ```

use std::fs::{self, OpenOptions};
use std::io::Write;
use std::path::{Path, PathBuf};

use weave_browser::{LaunchOptions, Spoof};
use weave_schema::Profile;
use weave_schema::fingerprint::stable_hash;

const MANIFEST: &str = "profile.json";
const USER_DATA: &str = "user-data";
const LOCK: &str = ".lock";

#[derive(Debug, thiserror::Error)]
pub enum ProfileError {
    #[error("profile '{0}' not found")]
    NotFound(String),
    #[error("profile '{0}' already exists")]
    Exists(String),
    #[error("profile '{0}' is in use by another run (remove {1} if that run crashed)")]
    Locked(String, PathBuf),
    #[error("invalid profile id '{0}': use letters, digits, '-' and '_'")]
    BadId(String),
    #[error("profile '{0}': {1}")]
    Browser(String, String),
    #[error("profile '{id}': {source}")]
    Manifest {
        id: String,
        source: serde_json::Error,
    },
    #[error(transparent)]
    Secret(#[from] weave_schema::secrets::SecretError),
    #[error(transparent)]
    Preset(#[from] weave_schema::fingerprint::UnknownPreset),
    #[error(transparent)]
    Io(#[from] std::io::Error),
}

pub type Result<T> = std::result::Result<T, ProfileError>;

/// `WEAVE_BROWSERS`, or `browsers` next to the profiles folder.
pub fn default_browsers_dir(profiles: &Path) -> PathBuf {
    if let Some(d) = std::env::var_os("WEAVE_BROWSERS") {
        return PathBuf::from(d);
    }
    let abs = std::path::absolute(profiles).unwrap_or_else(|_| profiles.to_path_buf());
    abs.parent()
        .map(|p| p.join("browsers"))
        .unwrap_or_else(|| PathBuf::from("browsers"))
}

/// A folder of profiles.
#[derive(Debug, Clone)]
pub struct ProfileStore {
    root: PathBuf,
    browsers: PathBuf,
}

impl ProfileStore {
    /// Pinned browser builds default to a `browsers` folder next to the
    /// profiles folder (or `WEAVE_BROWSERS`).
    pub fn new(root: impl Into<PathBuf>) -> Self {
        let root = root.into();
        let browsers = default_browsers_dir(&root);
        Self { root, browsers }
    }

    pub fn with_browsers_dir(mut self, dir: impl Into<PathBuf>) -> Self {
        self.browsers = dir.into();
        self
    }

    pub fn browsers_dir(&self) -> &Path {
        &self.browsers
    }

    pub fn root(&self) -> &Path {
        &self.root
    }

    fn dir(&self, id: &str) -> Result<PathBuf> {
        let ok = !id.is_empty()
            && id
                .chars()
                .all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_');
        if !ok {
            return Err(ProfileError::BadId(id.to_owned()));
        }
        Ok(self.root.join(id))
    }

    /// Write a new profile. Fails if the id is taken.
    ///
    /// A fingerprint preset is expanded into explicit values with a fresh
    /// random seed, so the manifest shows exactly what sites will see and
    /// stays the same machine for the life of the profile.
    pub fn create(&self, profile: &Profile) -> Result<Profile> {
        let dir = self.dir(&profile.id)?;
        if dir.join(MANIFEST).exists() {
            return Err(ProfileError::Exists(profile.id.clone()));
        }
        let mut profile = profile.clone();
        profile.fingerprint = profile.fingerprint.resolve(random_seed())?;
        fs::create_dir_all(dir.join(USER_DATA))?;
        self.save(&profile)?;
        Ok(profile)
    }

    /// Overwrite the manifest of an existing or new profile.
    pub fn save(&self, profile: &Profile) -> Result<()> {
        let dir = self.dir(&profile.id)?;
        fs::create_dir_all(&dir)?;
        let json = serde_json::to_string_pretty(profile).expect("profile serialises");
        fs::write(dir.join(MANIFEST), json + "\n")?;
        Ok(())
    }

    pub fn load(&self, id: &str) -> Result<Profile> {
        let path = self.dir(id)?.join(MANIFEST);
        let text = fs::read_to_string(&path).map_err(|e| match e.kind() {
            std::io::ErrorKind::NotFound => ProfileError::NotFound(id.to_owned()),
            _ => e.into(),
        })?;
        serde_json::from_str(&text).map_err(|source| ProfileError::Manifest {
            id: id.to_owned(),
            source,
        })
    }

    /// All profiles, sorted by id. Folders without a manifest are skipped.
    pub fn list(&self) -> Result<Vec<Profile>> {
        let mut out = Vec::new();
        let entries = match fs::read_dir(&self.root) {
            Ok(e) => e,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(out),
            Err(e) => return Err(e.into()),
        };
        for entry in entries {
            let entry = entry?;
            if entry.path().join(MANIFEST).is_file() {
                let id = entry.file_name().to_string_lossy().into_owned();
                out.push(self.load(&id)?);
            }
        }
        out.sort_by(|a, b| a.id.cmp(&b.id));
        Ok(out)
    }

    /// Profiles that carry `tag`.
    pub fn with_tag(&self, tag: &str) -> Result<Vec<Profile>> {
        Ok(self
            .list()?
            .into_iter()
            .filter(|p| p.tags.iter().any(|t| t == tag))
            .collect())
    }

    /// Take the profile for one run. Chromium also locks its user-data
    /// directory, but failing early here gives a clear message.
    pub fn lock(&self, id: &str) -> Result<ProfileLock> {
        let dir = self.dir(id)?;
        if !dir.join(MANIFEST).exists() {
            return Err(ProfileError::NotFound(id.to_owned()));
        }
        let path = dir.join(LOCK);
        match OpenOptions::new().write(true).create_new(true).open(&path) {
            Ok(mut f) => {
                let _ = writeln!(f, "{}", std::process::id());
                Ok(ProfileLock { path })
            }
            Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => {
                Err(ProfileError::Locked(id.to_owned(), path))
            }
            Err(e) => Err(e.into()),
        }
    }

    /// Browser launch settings for a profile.
    pub fn launch_options(&self, profile: &Profile) -> Result<LaunchOptions> {
        let dir = self.dir(&profile.id)?;
        // Hand-written manifests may only name a preset; the id keeps the
        // machine stable between launches.
        let fp = &profile.fingerprint.resolve(stable_hash(&profile.id))?;
        Ok(LaunchOptions {
            executable: match (&profile.browser.version, &profile.browser.executable) {
                (Some(v), _) => Some(
                    weave_browser::install::find(&self.browsers, v)
                        .map_err(|e| ProfileError::Browser(profile.id.clone(), e.to_string()))?,
                ),
                (None, exe) => exe.as_ref().map(PathBuf::from),
            },
            user_data_dir: Some(dir.join(USER_DATA)),
            headless: profile.browser.headless,
            proxy: profile.proxy.as_ref().map(|p| p.url.clone()),
            user_agent: fp.user_agent.clone(),
            window_size: fp.screen.map(|s| (s.w, s.h)),
            device_scale_factor: fp.screen.map(|s| s.dpr),
            locale: fp.locale.clone(),
            timezone: fp.timezone.clone(),
            geolocation: None,
            args: Vec::new(),
            spoof: Spoof {
                platform: fp.platform.clone(),
                ua_platform: fp.ua_platform.clone(),
                platform_version: fp.platform_version.clone(),
                architecture: fp.architecture.clone(),
                hardware_concurrency: fp.hardware_concurrency,
                device_memory: fp.device_memory,
                webgl_vendor: fp.webgl.as_ref().map(|w| w.vendor.clone()),
                webgl_renderer: fp.webgl.as_ref().map(|w| w.renderer.clone()),
                noise_seed: fp.noise_seed,
            },
            no_stealth: false,
            no_human: false,
            as_chrome: profile.browser.version.is_some(),
        })
    }
}

/// Fill `{{secret:name}}` references in the proxy URL and user agent.
pub fn apply_secrets(launch: &mut LaunchOptions, secrets: &weave_schema::Secrets) -> Result<()> {
    if let Some(p) = &launch.proxy {
        launch.proxy = Some(secrets.resolve(p)?);
    }
    if let Some(ua) = &launch.user_agent {
        launch.user_agent = Some(secrets.resolve(ua)?);
    }
    Ok(())
}

/// A seed that differs between profiles created in the same second.
fn random_seed() -> u64 {
    use std::hash::{BuildHasher, Hasher};
    let mut h = std::collections::hash_map::RandomState::new().build_hasher();
    h.write_u128(
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|d| d.as_nanos())
            .unwrap_or_default(),
    );
    h.finish()
}

/// Held while a run uses a profile; released on drop.
#[derive(Debug)]
pub struct ProfileLock {
    path: PathBuf,
}

impl Drop for ProfileLock {
    fn drop(&mut self) {
        let _ = fs::remove_file(&self.path);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use weave_schema::profile::{Fingerprint, Screen};

    fn profile(id: &str, tags: &[&str]) -> Profile {
        Profile {
            id: id.into(),
            tags: tags.iter().map(|t| t.to_string()).collect(),
            browser: Default::default(),
            fingerprint: Fingerprint {
                locale: Some("uk-UA".into()),
                timezone: Some("Europe/Kyiv".into()),
                screen: Some(Screen {
                    w: 1440,
                    h: 900,
                    dpr: 2.0,
                }),
                ..Default::default()
            },
            proxy: None,
            variables: Default::default(),
        }
    }

    #[test]
    fn create_list_load_and_tags() {
        let tmp = tempfile::tempdir().unwrap();
        let store = ProfileStore::new(tmp.path());
        store.create(&profile("b", &["shop"])).unwrap();
        store.create(&profile("a", &[])).unwrap();
        assert!(matches!(
            store.create(&profile("a", &[])),
            Err(ProfileError::Exists(_))
        ));
        let ids: Vec<_> = store.list().unwrap().into_iter().map(|p| p.id).collect();
        assert_eq!(ids, ["a", "b"]);
        assert_eq!(store.with_tag("shop").unwrap().len(), 1);
        let b = store.load("b").unwrap();
        assert_eq!(b.tags, ["shop"]);
        assert!(b.fingerprint.noise_seed.is_some());
        assert!(tmp.path().join("a/user-data").is_dir());
        assert!(matches!(store.load("zz"), Err(ProfileError::NotFound(_))));
        assert!(matches!(store.load("../x"), Err(ProfileError::BadId(_))));
    }

    #[test]
    fn lock_is_exclusive_and_released_on_drop() {
        let tmp = tempfile::tempdir().unwrap();
        let store = ProfileStore::new(tmp.path());
        store.create(&profile("a", &[])).unwrap();
        let held = store.lock("a").unwrap();
        assert!(matches!(store.lock("a"), Err(ProfileError::Locked(..))));
        drop(held);
        store.lock("a").unwrap();
    }

    #[test]
    fn maps_fingerprint_to_launch_options() {
        let tmp = tempfile::tempdir().unwrap();
        let store = ProfileStore::new(tmp.path());
        let p = profile("a", &[]);
        let o = store.launch_options(&p).unwrap();
        assert_eq!(o.window_size, Some((1440, 900)));
        assert_eq!(o.locale.as_deref(), Some("uk-UA"));
        assert_eq!(o.timezone.as_deref(), Some("Europe/Kyiv"));
        assert_eq!(o.user_data_dir.unwrap(), tmp.path().join("a/user-data"));
    }

    #[test]
    fn create_expands_a_preset() {
        let tmp = tempfile::tempdir().unwrap();
        let store = ProfileStore::new(tmp.path());
        let mut p = profile("m", &[]);
        p.fingerprint.screen = None;
        p.fingerprint.preset = Some("mac-chrome".into());
        let saved = store.create(&p).unwrap();
        assert_eq!(saved.fingerprint.platform.as_deref(), Some("MacIntel"));
        assert!(saved.fingerprint.screen.is_some());
        assert_eq!(store.load("m").unwrap(), saved);
        let o = store.launch_options(&saved).unwrap();
        assert_eq!(o.spoof.ua_platform.as_deref(), Some("macOS"));
        assert!(o.user_agent.unwrap().contains("Macintosh"));
    }
}
