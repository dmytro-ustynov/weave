//! Fingerprint presets: believable, self-consistent machines to copy into
//! profiles. A preset lists the options; a seed picks one of each, so the
//! same profile always gets the same machine.

use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

use crate::profile::{Fingerprint, Screen, Webgl};

/// A preset file (`presets/*.json`).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct FingerprintPreset {
    pub name: String,
    pub description: String,
    /// User agent template with `{chromeMajor}` or `{chromeVersion}`.
    pub user_agent: String,
    pub platform: String,
    pub ua_platform: String,
    pub platform_versions: Vec<String>,
    pub architecture: String,
    pub screens: Vec<Screen>,
    pub hardware_concurrency: Vec<u32>,
    pub device_memory: Vec<f64>,
    pub webgl: Vec<Webgl>,
}

const BUILTIN: &[&str] = &[
    include_str!("../presets/mac-chrome.json"),
    include_str!("../presets/win-chrome.json"),
    include_str!("../presets/linux-chrome.json"),
];

/// The presets shipped with Weave.
pub fn builtin_presets() -> Vec<FingerprintPreset> {
    BUILTIN
        .iter()
        .map(|s| serde_json::from_str(s).expect("built-in preset is valid"))
        .collect()
}

pub fn find_preset(name: &str) -> Option<FingerprintPreset> {
    builtin_presets().into_iter().find(|p| p.name == name)
}

#[derive(Debug, thiserror::Error)]
#[error("unknown fingerprint preset '{0}'")]
pub struct UnknownPreset(pub String);

/// splitmix64: tiny, stable across platforms and releases.
struct Rng(u64);

impl Rng {
    fn next(&mut self) -> u64 {
        self.0 = self.0.wrapping_add(0x9e37_79b9_7f4a_7c15);
        let mut z = self.0;
        z = (z ^ (z >> 30)).wrapping_mul(0xbf58_476d_1ce4_e5b9);
        z = (z ^ (z >> 27)).wrapping_mul(0x94d0_49bb_1331_11eb);
        z ^ (z >> 31)
    }

    fn pick<'a, T>(&mut self, items: &'a [T]) -> Option<&'a T> {
        if items.is_empty() {
            return None;
        }
        let i = (self.next() % items.len() as u64) as usize;
        items.get(i)
    }
}

/// Stable 64-bit hash (FNV-1a), e.g. to derive a seed from a profile id.
pub fn stable_hash(s: &str) -> u64 {
    s.bytes().fold(0xcbf2_9ce4_8422_2325, |h, b| {
        (h ^ b as u64).wrapping_mul(0x0100_0000_01b3)
    })
}

impl Fingerprint {
    /// Fill every field left empty from the named preset. Values already set
    /// win. Without a `noiseSeed`, `fallback_seed` is used and stored.
    pub fn resolve(&self, fallback_seed: u64) -> Result<Fingerprint, UnknownPreset> {
        let mut fp = self.clone();
        let seed = *fp.noise_seed.get_or_insert(fallback_seed);
        let Some(name) = &self.preset else {
            return Ok(fp);
        };
        let p = find_preset(name).ok_or_else(|| UnknownPreset(name.clone()))?;
        let mut rng = Rng(seed);
        // Always draw in the same order so a seed means the same machine.
        let screen = rng.pick(&p.screens).copied();
        let cores = rng.pick(&p.hardware_concurrency).copied();
        let memory = rng.pick(&p.device_memory).copied();
        let webgl = rng.pick(&p.webgl).cloned();
        let version = rng.pick(&p.platform_versions).cloned();
        fp.user_agent.get_or_insert(p.user_agent);
        fp.platform.get_or_insert(p.platform);
        fp.ua_platform.get_or_insert(p.ua_platform);
        fp.architecture.get_or_insert(p.architecture);
        if fp.platform_version.is_none() {
            fp.platform_version = version;
        }
        if fp.screen.is_none() {
            fp.screen = screen;
        }
        if fp.hardware_concurrency.is_none() {
            fp.hardware_concurrency = cores;
        }
        if fp.device_memory.is_none() {
            fp.device_memory = memory;
        }
        if fp.webgl.is_none() {
            fp.webgl = webgl;
        }
        Ok(fp)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn builtins_parse_and_are_consistent() {
        let all = builtin_presets();
        assert_eq!(all.len(), 3);
        for p in &all {
            assert!(p.user_agent.contains("{chromeMajor}"), "{}", p.name);
            assert!(!p.screens.is_empty() && !p.webgl.is_empty(), "{}", p.name);
        }
    }

    #[test]
    fn same_seed_same_machine_and_explicit_values_win() {
        let base = Fingerprint {
            preset: Some("win-chrome".into()),
            hardware_concurrency: Some(6),
            ..Default::default()
        };
        let a = base.resolve(42).unwrap();
        let b = base.resolve(42).unwrap();
        assert_eq!(a, b);
        assert_eq!(a.hardware_concurrency, Some(6));
        assert_eq!(a.platform.as_deref(), Some("Win32"));
        assert_eq!(a.noise_seed, Some(42));
        assert!(a.webgl.unwrap().renderer.contains("D3D11"));
        // Different seeds eventually pick different machines.
        let differs = (0..20).any(|s| base.resolve(s).unwrap().screen != a.screen);
        assert!(differs);
    }

    #[test]
    fn unknown_preset_is_an_error() {
        let fp = Fingerprint {
            preset: Some("amiga".into()),
            ..Default::default()
        };
        assert!(fp.resolve(1).is_err());
    }
}
