use super::{ProfileError, Result};
use weave_schema::profile::{Keyring, Storage, StorageMode};

pub const NO_KEYRING: &str = "No running desktop keyring detected. New profiles default to Shareable. Anyone with the folder may use its signed-in accounts.";

#[derive(serde::Serialize)]
#[serde(rename_all = "camelCase")]
pub struct StorageOptions {
    pub os: &'static str,
    pub private: bool,
    pub shareable: bool,
    pub warning: Option<&'static str>,
    #[serde(skip)]
    keyrings: Vec<Keyring>,
}

impl StorageOptions {
    pub fn detect() -> Self {
        Self::for_host(std::env::consts::OS, running_keyrings())
    }

    fn for_host(os: &'static str, keyrings: Vec<Keyring>) -> Self {
        let private = os != "linux" || !keyrings.is_empty();
        Self {
            os,
            private,
            shareable: os != "windows",
            warning: (!private).then_some(NO_KEYRING),
            keyrings,
        }
    }

    pub(super) fn resolve(&self, requested: Option<Storage>) -> Result<Storage> {
        let mut storage = requested.unwrap_or_else(|| {
            if let Some(warning) = self.warning {
                tracing::warn!("{warning}");
            }
            Storage {
                mode: if self.private {
                    StorageMode::Private
                } else {
                    StorageMode::Shareable
                },
                keyring: None,
            }
        });
        match storage.mode {
            StorageMode::Shareable if !self.shareable => {
                return Err(ProfileError::Storage(
                    "Shareable storage is unavailable on Windows",
                ));
            }
            StorageMode::Shareable if storage.keyring.is_some() => {
                return Err(ProfileError::Storage(
                    "Shareable storage cannot use a keyring",
                ));
            }
            StorageMode::Shareable => {}
            StorageMode::Private => {
                if !self.private || storage.keyring.is_some_and(|k| !self.keyrings.contains(&k)) {
                    return Err(ProfileError::Storage(
                        "Private storage requires the profile's desktop keyring. Start it and check that dbus-send is installed.",
                    ));
                }
                storage.keyring = storage.keyring.or(self.keyrings.first().copied());
            }
        }
        Ok(storage)
    }
}

#[cfg(not(target_os = "linux"))]
fn running_keyrings() -> Vec<Keyring> {
    Vec::new()
}

#[cfg(target_os = "linux")]
fn running_keyrings() -> Vec<Keyring> {
    // List owners without activating services or prompting to unlock a wallet.
    let Ok(output) = std::process::Command::new("dbus-send")
        .args([
            "--session",
            "--print-reply",
            "--reply-timeout=1500",
            "--dest=org.freedesktop.DBus",
            "/org/freedesktop/DBus",
            "org.freedesktop.DBus.ListNames",
        ])
        .output()
    else {
        return Vec::new();
    };
    if !output.status.success() {
        return Vec::new();
    }
    keyrings_in(&String::from_utf8_lossy(&output.stdout))
}

#[cfg(any(test, target_os = "linux"))]
fn keyrings_in(names: &str) -> Vec<Keyring> {
    [
        ("org.freedesktop.secrets", Keyring::Libsecret),
        ("org.kde.kwalletd6", Keyring::Kwallet6),
        ("org.kde.kwalletd5", Keyring::Kwallet5),
    ]
    .into_iter()
    .filter_map(|(service, keyring)| {
        names
            .split('"')
            .any(|name| name == service)
            .then_some(keyring)
    })
    .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn defaults_and_unavailable_modes() {
        let windows = StorageOptions::for_host("windows", vec![]);
        let mac = StorageOptions::for_host("macos", vec![]);
        let linux = StorageOptions::for_host("linux", vec![]);
        let private = mac.resolve(None).unwrap();
        assert_eq!(private.mode, StorageMode::Private);
        assert_eq!(windows.resolve(None).unwrap(), private);
        assert!(linux.resolve(Some(private)).is_err());
        assert!(linux.warning.is_some());
        let shared = linux.resolve(None).unwrap();
        assert_eq!(shared.mode, StorageMode::Shareable);
        assert!(mac.resolve(Some(shared.clone())).is_ok());
        assert!(windows.resolve(Some(shared)).is_err());
    }

    #[test]
    fn private_linux_profiles_keep_their_original_keyring() {
        let host = |names: &str| StorageOptions::for_host("linux", keyrings_in(names));
        let saved = host(r#"string "org.kde.kwalletd6""#).resolve(None).unwrap();
        assert_eq!(saved.keyring, Some(Keyring::Kwallet6));
        let both = host(r#"string "org.freedesktop.secrets" string "org.kde.kwalletd6""#);
        assert_eq!(both.resolve(Some(saved.clone())).unwrap(), saved);
        assert!(
            host(r#"string "org.freedesktop.secrets""#)
                .resolve(Some(saved))
                .is_err()
        );
    }
}
