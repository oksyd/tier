use std::collections::BTreeMap;

use serde_json::Value;

use crate::path::get_value_at_path;
use crate::{ConfigError, ConfigMetadata, EnvironmentVariableComponent};

mod insert;

use super::name::{path_for_env_var, strip_env_prefix};
use super::target::{canonical_env_target_path, validate_bindings};
use super::{EnvInput, EnvSource};
use crate::loader::Layer;
use crate::loader::env_decoder::RegisteredEnvDecoder;
use crate::loader::layer::{OverrideLayer, overlapping_claims};

use self::insert::insert_env_value;

struct EnvLayerContext<'a> {
    metadata: &'a ConfigMetadata,
    env_decoders: &'a BTreeMap<String, &'a RegisteredEnvDecoder>,
}

impl EnvSource {
    pub(in crate::loader) fn into_layer(
        self,
        metadata: &ConfigMetadata,
        env_decoders: &BTreeMap<String, &RegisteredEnvDecoder>,
        runtime_shape: &Value,
    ) -> Result<Option<Layer>, ConfigError> {
        let EnvSource {
            input,
            prefix,
            separator,
            lowercase_segments,
            bindings,
            binding_conflict,
        } = self;
        if let Some(binding) = bindings.get("") {
            return Err(ConfigError::InvalidEnv {
                name: String::new(),
                path: binding.path.clone(),
                message: "environment variable names cannot be empty".to_owned(),
            });
        }
        if let Some(conflict) = binding_conflict {
            let path = conflict.second.path.clone();
            return Err(ConfigError::InvalidEnv {
                name: conflict.name,
                path,
                message: format!(
                    "conflicting explicit env bindings target `{}` and `{}`",
                    conflict.first.path, conflict.second.path
                ),
            });
        }
        let env_overrides = metadata.env_override_specs()?;
        let aliases = metadata.alias_override_specs()?;
        validate_bindings(&bindings, &env_overrides, &aliases, runtime_shape)?;
        let mut vars = match input {
            EnvInput::Process => std::env::vars_os().collect(),
            EnvInput::Pairs(pairs) => pairs,
        };
        vars.sort_unstable_by(|a, b| a.0.cmp(&b.0));
        if let Some([first, _]) = vars.array_windows().find(|[a, b]| a.0 == b.0) {
            return Err(ConfigError::InvalidEnv {
                name: first.0.to_string_lossy().into_owned(),
                path: String::new(),
                message: "environment source contains duplicate variable names".to_owned(),
            });
        }
        let context = EnvLayerContext {
            metadata,
            env_decoders,
        };
        let mut state = OverrideLayer::new(crate::loader::SourceKind::Environment, "environment");
        let mut fallback_vars = Vec::new();

        let prefix = prefix.as_deref();
        for (raw_name, raw_value) in &vars {
            let Some(name) = raw_name.to_str() else {
                if strip_env_prefix(&raw_name.to_string_lossy(), prefix, &separator).is_none() {
                    continue;
                }
                return Err(ConfigError::NonUnicodeEnvironment {
                    name: raw_name.clone(),
                    component: EnvironmentVariableComponent::Name,
                });
            };
            let inferred;
            let (path, explicit, decoder) = if let Some(binding) = bindings.get(name) {
                if binding.fallback {
                    fallback_vars.push((name, raw_value, binding));
                    continue;
                }
                (binding.path.as_str(), None, binding.decoder)
            } else if let Some(spec) = env_overrides.get(name) {
                (
                    spec.path.as_str(),
                    Some(&spec.explicit_array_segments),
                    None,
                )
            } else {
                let Some(path) = path_for_env_var(name, prefix, &separator, lowercase_segments)?
                else {
                    continue;
                };
                inferred = path;
                (inferred.as_str(), None, None)
            };
            let target = canonical_env_target_path(
                name,
                path,
                explicit,
                &aliases,
                runtime_shape,
                Some(&state.layer.value),
            )?;
            insert_env_value(&context, &mut state, name, raw_value, target, decoder)?;
        }

        let mut claimed_fallback_paths = BTreeMap::new();
        for (name, raw_value, binding) in fallback_vars {
            let (normalized, indices) = canonical_env_target_path(
                name,
                &binding.path,
                None,
                &aliases,
                runtime_shape,
                Some(&state.layer.value),
            )?;
            reject_conflicting_fallback(name, &normalized, &claimed_fallback_paths)?;
            if get_value_at_path(&state.layer.value, &normalized).is_some()
                && overlapping_claims(&state.claimed_paths, &normalized)
                    .next()
                    .is_some()
            {
                continue;
            }
            claimed_fallback_paths.insert(normalized.clone(), name.to_owned());
            insert_env_value(
                &context,
                &mut state,
                name,
                raw_value,
                (normalized, indices),
                binding.decoder,
            )?;
        }

        Ok(state.into_layer())
    }
}

fn reject_conflicting_fallback(
    name: &str,
    path: &str,
    claimed_fallback_paths: &BTreeMap<String, String>,
) -> Result<(), ConfigError> {
    if let Some((existing_path, existing_name)) =
        overlapping_claims(claimed_fallback_paths, path).next()
    {
        return Err(ConfigError::InvalidEnv {
            name: name.to_owned(),
            path: path.to_owned(),
            message: format!(
                "conflicting fallback environment variables `{existing_name}` and `{name}` target overlapping configuration paths `{existing_path}` and `{path}`"
            ),
        });
    }

    Ok(())
}
