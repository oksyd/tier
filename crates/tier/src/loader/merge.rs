use serde_json::Value;

use crate::path::{checked_array_len_for_index, join_path};
use crate::{ConfigError, ConfigMetadata, MergeStrategy};

use super::Layer;
use super::layer::array_writes;
use super::policy::enforce_removals;

mod effects;
pub(super) use effects::MergeEffects;

pub(crate) fn ensure_root_object(value: &Value) -> Result<(), ConfigError> {
    if matches!(value, Value::Object(_)) {
        Ok(())
    } else {
        Err(ConfigError::RootMustBeObject {
            actual: value_kind(value),
        })
    }
}

pub(crate) fn value_kind(value: &Value) -> &'static str {
    match value {
        Value::Null => "null",
        Value::Bool(_) => "bool",
        Value::Number(_) => "number",
        Value::String(_) => "string",
        Value::Array(_) => "array",
        Value::Object(_) => "object",
    }
}

pub(super) fn merge_layer(
    target: &mut Value,
    layer: &Layer,
    metadata: &ConfigMetadata,
) -> Result<MergeEffects, ConfigError> {
    let mut context = MergeContext {
        layer,
        metadata,
        effects: MergeEffects::default(),
    };
    context.merge(target, &layer.value, "")?;
    Ok(context.effects)
}

struct MergeContext<'a> {
    layer: &'a Layer,
    metadata: &'a ConfigMetadata,
    effects: MergeEffects,
}

impl MergeContext<'_> {
    fn merge(
        &mut self,
        target: &mut Value,
        overlay: &Value,
        path: &str,
    ) -> Result<(), ConfigError> {
        match (target, overlay) {
            (Value::Array(target), Value::Array(overlay)) if self.layer.is_indexed_patch(path) => {
                for (index, child_path, value) in array_writes(Some(self.layer), path, overlay) {
                    if target.len() <= index {
                        target.resize(
                            checked_array_len_for_index(index).map_err(|message| {
                                ConfigError::MetadataInvalid {
                                    path: child_path.clone(),
                                    message,
                                }
                            })?,
                            Value::Null,
                        );
                    }
                    self.merge(&mut target[index], value, &child_path)?;
                }
            }
            (Value::Array(target), Value::Array(overlay))
                if self
                    .metadata
                    .merge_strategy_at(path, &crate::path::array_paths_in(&self.layer.value))
                    == Some(MergeStrategy::Append) =>
            {
                if !target.is_empty() && !overlay.is_empty() {
                    self.effects
                        .append_offsets
                        .insert(path.to_owned(), target.len());
                }
                target.extend(overlay.iter().cloned());
            }
            (Value::Object(target), Value::Object(overlay))
                if self
                    .metadata
                    .merge_strategy_at(path, &crate::path::array_paths_in(&self.layer.value))
                    != Some(MergeStrategy::Replace) =>
            {
                for (key, value) in overlay {
                    let child_path = join_path(path, key);
                    if let Some(existing) = target.get_mut(key) {
                        self.merge(existing, value, &child_path)?;
                    } else {
                        self.effects.replaced_paths.insert(child_path);
                        target.insert(key.clone(), value.clone());
                    }
                }
            }
            (target, overlay) => self.replace(target, overlay, path)?,
        }
        Ok(())
    }

    fn replace(
        &mut self,
        target: &mut Value,
        overlay: &Value,
        path: &str,
    ) -> Result<(), ConfigError> {
        if (target.is_object() || target.is_array()) && self.metadata.has_source_policies() {
            let trace = self.layer.entries.get(path).unwrap_or(&self.layer.trace);
            enforce_removals(
                target,
                Some(overlay),
                path,
                trace,
                self.metadata,
                &crate::path::array_paths_in(&self.layer.value),
            )?;
        }
        self.effects.replaced_paths.insert(path.to_owned());
        *target = overlay.clone();
        Ok(())
    }
}
