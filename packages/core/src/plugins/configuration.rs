//! Configuration snapshots contain public values and a pointer to an immutable OS-vault entry.
use crate::{models::*, service::id, AppError, Engine, Result};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::collections::{BTreeMap, HashSet};

#[derive(Default, Serialize, Deserialize)]
pub(super) struct Saved {
    pub(super) revision: String,
    pub(super) values: BTreeMap<String, Value>,
    pub(super) secret_keys: Vec<String>,
    pub(super) credential: Option<String>,
}
fn invalid() -> AppError {
    AppError::new(
        "plugin_configuration",
        "Check the plugin settings, required fields and value limits.",
    )
}
fn valid_key(key: &str) -> bool {
    !key.is_empty()
        && key.len() <= 64
        && key.bytes().next().is_some_and(|b| b.is_ascii_alphabetic())
        && key.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'_')
        && !["constructor", "prototype", "__proto__"].contains(&key)
}
fn value_valid(field: &PluginConfigField, value: &Value) -> bool {
    if value.is_null() {
        return !field.required;
    }
    match field.kind {
        PluginConfigKind::String => value
            .as_str()
            .is_some_and(|s| s.len() <= 4096 && (!field.required || !s.trim().is_empty())),
        PluginConfigKind::Secret => false,
        PluginConfigKind::Boolean => value.is_boolean(),
        PluginConfigKind::Integer => value.as_i64().is_some_and(|n| {
            (-9_007_199_254_740_991..=9_007_199_254_740_991).contains(&n)
                && field.min.is_none_or(|min| n >= min)
                && field.max.is_none_or(|max| n <= max)
        }),
        PluginConfigKind::Select => value
            .as_str()
            .is_some_and(|s| field.options.iter().any(|option| option.value == s)),
    }
}
pub(super) fn validate_schema(fields: &[PluginConfigField]) -> Result<()> {
    let mut keys = HashSet::new();
    let mut defaults = BTreeMap::new();
    if fields.len() > 32 || serde_json::to_vec(fields)?.len() > 48 * 1024 {
        return Err(invalid());
    }
    for field in fields {
        if let Some(value) = &field.default_value {
            defaults.insert(&field.key, value);
        }
        if !valid_key(&field.key)
            || !keys.insert(&field.key)
            || field.label.en.trim().is_empty()
            || field.label.en.len() > 240
            || field.label.zh_hans.len() > 240
            || field.description.en.len() > 2000
            || field.description.zh_hans.len() > 2000
            || field
                .min
                .is_some_and(|n| !(-9_007_199_254_740_991..=9_007_199_254_740_991).contains(&n))
            || field
                .max
                .is_some_and(|n| !(-9_007_199_254_740_991..=9_007_199_254_740_991).contains(&n))
            || field.min.zip(field.max).is_some_and(|(min, max)| min > max)
            || (field.kind != PluginConfigKind::Integer
                && (field.min.is_some() || field.max.is_some()))
            || (field.kind == PluginConfigKind::Secret && field.default_value.is_some())
            || field
                .default_value
                .as_ref()
                .is_some_and(|value| !value_valid(field, value))
        {
            return Err(invalid());
        }
        let mut options = HashSet::new();
        if field.kind == PluginConfigKind::Select {
            if field.options.is_empty() || field.options.len() > 32 {
                return Err(invalid());
            }
            for option in &field.options {
                if option.value.is_empty()
                    || option.value.len() > 128
                    || !options.insert(&option.value)
                    || option.label.en.trim().is_empty()
                    || option.label.en.len() > 240
                    || option.label.zh_hans.len() > 240
                {
                    return Err(invalid());
                }
            }
        } else if !field.options.is_empty() {
            return Err(invalid());
        }
    }
    if serde_json::to_vec(&defaults)?.len() > 16 * 1024 {
        return Err(invalid());
    }
    Ok(())
}
fn public_state(
    plugin_id: &str,
    installation_revision: String,
    fields: Vec<PluginConfigField>,
    saved: &Saved,
) -> PluginConfiguration {
    let mut values = BTreeMap::new();
    let mut secrets = BTreeMap::new();
    let mut invalid_fields = Vec::new();
    for field in &fields {
        if field.kind == PluginConfigKind::Secret {
            let present = saved.credential.is_some() && saved.secret_keys.contains(&field.key);
            secrets.insert(field.key.clone(), present);
            if field.required && !present {
                invalid_fields.push(field.key.clone());
            }
        } else {
            let value = saved
                .values
                .get(&field.key)
                .cloned()
                .or_else(|| field.default_value.clone())
                .unwrap_or(Value::Null);
            if !value_valid(field, &value) {
                invalid_fields.push(field.key.clone());
            }
            // Do not reinterpret a former secret or incompatible saved type as a public text value.
            values.insert(
                field.key.clone(),
                if value_valid(field, &value) {
                    value
                } else {
                    Value::Null
                },
            );
        }
    }
    PluginConfiguration {
        plugin_id: plugin_id.into(),
        installation_revision,
        revision: saved.revision.clone(),
        fields,
        values,
        secrets,
        invalid_fields,
    }
}
pub(super) fn read_secrets(engine: &Engine, saved: &Saved) -> Result<BTreeMap<String, String>> {
    let Some(key) = &saved.credential else {
        return Ok(BTreeMap::new());
    };
    let value = engine.vault.get(key)?;
    serde_json::from_str(&value)
        .map_err(|_| AppError::new("credential_store", "Plugin credentials could not be read."))
}
impl Engine {
    pub(super) fn saved_plugin_configuration(&self, plugin_id: &str) -> Result<Saved> {
        Ok(self
            .db
            .get("plugin_configurations", plugin_id)?
            .unwrap_or_default())
    }
    pub(super) fn commit_plugin_configuration(
        &self,
        plugin_id: &str,
        expected_revision: &str,
        saved: &Saved,
    ) -> Result<()> {
        self.db.write_once(|tx| {
            let revision = tx
                .get::<Saved>("plugin_configurations", plugin_id)?
                .unwrap_or_default()
                .revision;
            if revision != expected_revision {
                return Err(AppError::new(
                    "plugin_configuration_changed",
                    "Plugin settings changed. Reload them before saving.",
                ));
            }
            crate::db::write_document(tx, "plugin_configurations", plugin_id, saved)?;
            Ok(())
        })
    }
    pub(super) fn plugin_configuration_snapshot(
        &self,
        plugin_id: &str,
    ) -> Result<PluginConfiguration> {
        let info = self.plugin_info(plugin_id)?;
        if let Some(code) = info.error_code {
            return Err(AppError::new(&code, "The installed plugin is unavailable."));
        }
        let manifest = info.manifest.ok_or_else(invalid)?;
        let saved: Saved = self
            .db
            .get("plugin_configurations", plugin_id)?
            .unwrap_or_default();
        Ok(public_state(
            plugin_id,
            info.revision,
            manifest.configuration,
            &saved,
        ))
    }
    pub async fn plugin_configuration(&self, plugin_id: &str) -> Result<PluginConfiguration> {
        let _guard = self.plugin_gate.read().await;
        self.plugin_configuration_snapshot(plugin_id)
    }
    pub async fn save_plugin_configuration(
        &self,
        update: PluginConfigurationUpdate,
    ) -> Result<PluginConfiguration> {
        let _guard = self.plugin_gate.write().await;
        let plugin_id = update.plugin_id.clone();
        let state = self.save_plugin_configuration_inner(update)?;
        self.close_plugin_session(&plugin_id).await;
        Ok(state)
    }
    pub(super) fn save_plugin_configuration_inner(
        &self,
        update: PluginConfigurationUpdate,
    ) -> Result<PluginConfiguration> {
        let current = self.plugin_configuration_snapshot(&update.plugin_id)?;
        if current.installation_revision != update.installation_revision
            || current.revision != update.revision
        {
            return Err(AppError::new(
                "plugin_configuration_changed",
                "Plugin settings or installation changed. Reopen settings before saving.",
            ));
        }
        if serde_json::to_vec(&update.values)?.len() > 16 * 1024
            || serde_json::to_vec(&update.secrets)?.len() > 4096
        {
            return Err(invalid());
        }
        let fields = &current.fields;
        if update.values.keys().any(|key| {
            !fields
                .iter()
                .any(|field| &field.key == key && field.kind != PluginConfigKind::Secret)
        }) || update.secrets.keys().any(|key| {
            !fields
                .iter()
                .any(|field| &field.key == key && field.kind == PluginConfigKind::Secret)
        }) {
            return Err(invalid());
        }
        let old: Saved = self
            .db
            .get("plugin_configurations", &update.plugin_id)?
            .unwrap_or_default();
        // A secret-to-public schema change never exposes the old credential. Public-to-secret drops old public text.
        let secret_fields: HashSet<_> = fields
            .iter()
            .filter(|f| f.kind == PluginConfigKind::Secret)
            .map(|f| &f.key)
            .collect();
        let need_old = secret_fields
            .iter()
            .any(|key| old.secret_keys.contains(key) && !update.secrets.contains_key(*key));
        let mut secrets = if need_old {
            read_secrets(self, &old)?
        } else {
            BTreeMap::new()
        };
        secrets.retain(|key, _| secret_fields.contains(key));
        for (key, value) in update.secrets {
            match value {
                Some(value) if !value.trim().is_empty() && value.len() <= 1024 => {
                    secrets.insert(key, value);
                }
                None => {
                    secrets.remove(&key);
                }
                _ => return Err(invalid()),
            }
        }
        let mut values = BTreeMap::new();
        for field in fields {
            if field.kind == PluginConfigKind::Secret {
                if field.required && !secrets.contains_key(&field.key) {
                    return Err(invalid());
                }
            } else {
                let value = update
                    .values
                    .get(&field.key)
                    .cloned()
                    .or_else(|| current.values.get(&field.key).cloned())
                    .unwrap_or(Value::Null);
                if !value_valid(field, &value) {
                    return Err(invalid());
                }
                values.insert(field.key.clone(), value);
            }
        }
        if serde_json::to_vec(&values)?.len() > 16 * 1024 {
            return Err(invalid());
        }
        let secret_json = serde_json::to_string(&secrets)?;
        // Fits the Windows credential blob limit; use the same bound on every platform.
        if secret_json.len() > 2048 || secret_json.encode_utf16().count() > 1280 {
            return Err(invalid());
        }
        let revision = id();
        let credential = if secrets.is_empty() {
            None
        } else {
            Some(format!("plugin_credential:{}:{revision}", update.plugin_id))
        };
        if let Some(key) = &credential {
            self.vault.set(key, &secret_json)?;
        }
        let saved = Saved {
            revision,
            values,
            secret_keys: secrets.keys().cloned().collect(),
            credential,
        };
        if let Err(error) =
            self.commit_plugin_configuration(&update.plugin_id, &update.revision, &saved)
        {
            if let Some(key) = &saved.credential {
                let _ = self.vault.set(key, "");
            }
            return Err(error);
        }
        if let Some(key) = old.credential {
            let _ = self.vault.set(&key, "");
        }
        self.emit("plugins", "Plugin settings saved");
        Ok(public_state(
            &update.plugin_id,
            current.installation_revision,
            current.fields,
            &saved,
        ))
    }
    pub async fn reset_plugin_configuration(
        &self,
        plugin_id: &str,
        installation_revision: &str,
        revision: &str,
    ) -> Result<PluginConfiguration> {
        let _guard = self.plugin_gate.write().await;
        let current = self.plugin_configuration_snapshot(plugin_id)?;
        if current.installation_revision != installation_revision || current.revision != revision {
            return Err(AppError::new(
                "plugin_configuration_changed",
                "Plugin settings or installation changed. Reopen settings before resetting.",
            ));
        }
        let old: Saved = self
            .db
            .get("plugin_configurations", plugin_id)?
            .unwrap_or_default();
        self.db.delete("plugin_configurations", plugin_id)?;
        if let Some(key) = old.credential {
            let _ = self.vault.set(&key, "");
        }
        self.emit("plugins", "Plugin settings reset");
        self.close_plugin_session(plugin_id).await;
        Ok(public_state(
            plugin_id,
            current.installation_revision,
            current.fields,
            &Saved::default(),
        ))
    }
    /// Caller holds the plugin lifecycle read lock through process completion.
    pub(crate) fn plugin_invocation_context(&self, manifest: &PluginManifest) -> Result<Value> {
        let saved: Saved = self
            .db
            .get("plugin_configurations", &manifest.id)?
            .unwrap_or_default();
        let public = public_state(
            &manifest.id,
            String::new(),
            manifest.configuration.clone(),
            &saved,
        );
        if !public.invalid_fields.is_empty() {
            return Err(invalid());
        }
        let mut configuration: BTreeMap<String, Value> = public
            .values
            .into_iter()
            .filter(|(_, value)| !value.is_null())
            .collect();
        if super::ui::dynamic_configuration(manifest) {
            // Python get_form models may contain lists and nested objects not
            // described by a native manifest's flat configuration schema.
            for (key, value) in &saved.values {
                if !saved.secret_keys.contains(key)
                    && !manifest.configuration.iter().any(|field| field.key == *key)
                {
                    configuration.insert(key.clone(), value.clone());
                }
            }
        }
        let wanted: Vec<_> = manifest
            .configuration
            .iter()
            .filter(|field| {
                field.kind == PluginConfigKind::Secret
                    && public.secrets.get(&field.key) == Some(&true)
            })
            .collect();
        if !wanted.is_empty() {
            let secrets = read_secrets(self, &saved)?;
            for field in wanted {
                let value = secrets
                    .get(&field.key)
                    .filter(|v| !v.is_empty())
                    .ok_or_else(|| {
                        AppError::new("credentials", "Configure the plugin credential again.")
                    })?;
                configuration.insert(field.key.clone(), json!(value));
            }
        }
        if super::ui::dynamic_configuration(manifest) && saved.credential.is_some() {
            for (key, value) in read_secrets(self, &saved)? {
                if saved.secret_keys.contains(&key) {
                    configuration.insert(key, json!(value));
                }
            }
        }
        Ok(json!({"configuration":configuration,"language":self.settings()?.language}))
    }
}
