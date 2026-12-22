use super::{
    Holder, LockContext, Profile, ProfileError, ProfileStore, Result, StorageOptions, random_seed,
};
use serde_json::{Value, json};

#[derive(Default)]
pub struct EditOptions {
    pub admin: bool,
    pub profile_admin: bool,
    pub confirm_storage: bool,
    pub confirm_fingerprint: bool,
}

// Browser and fingerprint are groups of independent settings. Replace other
// fields as units so variables can contain arbitrary JSON, including null.
fn apply(target: &mut Value, patch: Value, root: bool) -> Result<()> {
    let Value::Object(fields) = patch else {
        return Err(ProfileError::Edit("expected an object of settings".into()));
    };
    let object = target
        .as_object_mut()
        .expect("serialized profile or settings");
    for (key, value) in fields {
        if root && matches!(key.as_str(), "browser" | "fingerprint") {
            apply(object.get_mut(&key).unwrap(), value, false)?;
        } else if value.is_null() && object.contains_key(&key) {
            object.remove(&key);
        } else {
            object.insert(key, value);
        }
    }
    Ok(())
}

impl ProfileStore {
    pub fn update(
        &self,
        id: &str,
        patch: Value,
        context: LockContext,
        options: EditOptions,
    ) -> Result<Profile> {
        let _lock = self.lock_for(id, context, Holder::Edit, id, None)?;
        let old = self.load(id)?;
        let mut data = json!(old);
        let mut patch = patch;
        if let Some(fields) = patch.as_object_mut()
            && let Some(value) = fields.remove("data")
        {
            data["data"] = super::retention::merge(&old.data, value)?;
        }
        apply(&mut data, patch, true)?;
        let mut next: Profile =
            serde_json::from_value(data).map_err(|e| ProfileError::Edit(e.to_string()))?;
        if old.id != id || next.id != id {
            return Err(ProfileError::Edit("Profile ID is read-only".into()));
        }
        super::retention::normalize(&mut next.data)?;
        if !options.admin
            && !options.profile_admin
            && super::retention::protected_changed(&old.data, &next.data)
        {
            return Err(ProfileError::RetentionDenied);
        }
        if !options.admin
            && (next.storage != old.storage
                || next.site_isolation != old.site_isolation
                || next.browser.executable != old.browser.executable)
        {
            return Err(ProfileError::RestrictedEdit);
        }
        if next.storage != old.storage {
            if next.storage.is_none() {
                return Err(ProfileError::Edit(
                    "Choose Private or Shareable storage".into(),
                ));
            }
            if !options.confirm_storage {
                return Err(ProfileError::Edit("Changing storage may require signing in again on every site. Confirm the storage change.".into()));
            }
            next.storage = Some(StorageOptions::detect().resolve(next.storage)?);
        }
        if next.fingerprint != old.fingerprint {
            if !options.confirm_fingerprint {
                return Err(ProfileError::Edit("Sites may notice a fingerprint change. Changing the preset replaces the machine. Confirm the fingerprint change.".into()));
            }
            let fp = &mut next.fingerprint;
            if fp.preset != old.fingerprint.preset {
                *fp = weave_schema::profile::Fingerprint {
                    preset: fp.preset.take(),
                    locale: fp.locale.take(),
                    timezone: fp.timezone.take(),
                    ..Default::default()
                }
                .resolve(random_seed())?;
            }
        }
        super::signin::validate(&next)?;
        if old.sign_in_checks != next.sign_in_checks {
            self.retain_sign_in_results(&next)?;
        }
        self.replace_manifest(&next)?;
        Ok(next)
    }
}

#[test]
fn changes_require_confirmation_and_preserve_unrelated_settings() {
    let dir = tempfile::tempdir().unwrap();
    let store = ProfileStore::new(dir.path());
    let original: Profile = serde_json::from_value(json!({
        "id": "shop",
        "fingerprint": {
            "noiseSeed": 42, "locale": "fr", "timezone": "Europe/Paris", "platform": "old"
        }
    }))
    .unwrap();
    store.save(&original).unwrap();
    let edit = |patch, confirmed| {
        store.update(
            "shop",
            patch,
            LockContext::default(),
            EditOptions {
                admin: true,
                profile_admin: true,
                confirm_fingerprint: confirmed,
                confirm_storage: confirmed,
            },
        )
    };
    let preset = json!({"fingerprint":{"preset":"mac-chrome"}});
    let storage = json!({"storage":{"mode":if StorageOptions::detect().private {"private"} else {"shareable"}}});
    for patch in [
        json!({"id":"other"}),
        json!({"unknown":null}),
        preset.clone(),
        storage.clone(),
    ] {
        assert!(edit(patch, false).is_err());
    }
    assert_eq!(store.load("shop").unwrap(), original);
    let changed = edit(preset, true).unwrap().fingerprint;
    assert_eq!(changed.locale, original.fingerprint.locale);
    assert_eq!(changed.timezone, original.fingerprint.timezone);
    assert_ne!(changed.platform, original.fingerprint.platform);
    assert_ne!(changed.noise_seed, Some(42));
    assert!(edit(storage, true).unwrap().storage.is_some());
}
