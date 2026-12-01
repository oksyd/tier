use std::collections::BTreeMap;
use std::ffi::OsString;

use serde_json::Value;

use crate::path::{concrete_paths_overlap, get_value_at_path};
use crate::{ConfigError, ConfigMetadata, EnvironmentVariableComponent};

mod insert;

use super::EnvBinding;
use super::name::path_for_env_var;
use super::target::{
    canonicalize_runtime_env_target_path, validate_binding_names,
    validate_binding_override_conflicts, validate_binding_paths,
};
use super::{EnvInput, EnvSource};
use crate::loader::Layer;
use crate::loader::env_decoder::RegisteredEnvDecoder;
use crate::loader::layer::OverrideLayer;

use self::insert::{EnvInsertTarget, insert_env_value};

struct EnvLayerContext<'a> {
    metadata: &'a ConfigMetadata,
    env_decoders: &'a BTreeMap<String, &'a RegisteredEnvDecoder>,
    runtime_layers: &'a [Layer],
    runtime_shape: &'a Value,
}

struct EnvResolveContext<'a> {
    prefix: Option<&'a str>,
    separator: &'a str,
    lowercase_segments: bool,
    bindings: &'a BTreeMap<String, EnvBinding>,
    env_overrides: &'a BTreeMap<String, crate::metadata::EnvOverrideSpec>,
}

impl EnvSource {
    pub(in crate::loader) fn into_layer(
        self,
        metadata: &ConfigMetadata,
        env_decoders: &BTreeMap<String, &RegisteredEnvDecoder>,
        runtime_layers: &[Layer],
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
        validate_binding_names(&bindings)?;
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
        validate_binding_paths(&bindings, metadata, runtime_layers, runtime_shape)?;
        let env_overrides = metadata.env_override_specs()?;
        let env_context = EnvResolveContext {
            prefix: prefix.as_deref(),
            separator: &separator,
            lowercase_segments,
            bindings: &bindings,
            env_overrides: &env_overrides,
        };
        let (vars, duplicate_name) = match input {
            EnvInput::Process => resolve_env_pairs(std::env::vars_os(), true, &env_context),
            EnvInput::Pairs(pairs) => resolve_env_pairs(pairs, false, &env_context),
        }?;
        if let Some(name) = duplicate_name {
            return Err(ConfigError::InvalidEnv {
                name,
                path: String::new(),
                message: "environment source contains duplicate variable names".to_owned(),
            });
        }
        let context = EnvLayerContext {
            metadata,
            env_decoders,
            runtime_layers,
            runtime_shape,
        };
        validate_binding_override_conflicts(
            &bindings,
            &env_overrides,
            metadata,
            runtime_layers,
            runtime_shape,
        )?;
        let mut state = OverrideLayer::new(crate::loader::SourceKind::Environment, "environment");
        let mut fallback_vars = Vec::new();

        for (name, raw_value) in vars {
            if let Some(binding) = bindings.get(&name) {
                if binding.fallback {
                    fallback_vars.push((name, raw_value, binding.clone()));
                } else {
                    insert_env_value(
                        &context,
                        &mut state,
                        &name,
                        &raw_value,
                        EnvInsertTarget {
                            path: &binding.path,
                            explicit_array_segments: None,
                        },
                        binding.decoder,
                    )?;
                }
                continue;
            }

            if let Some(spec) = env_overrides.get(&name) {
                insert_env_value(
                    &context,
                    &mut state,
                    &name,
                    &raw_value,
                    EnvInsertTarget {
                        path: &spec.path,
                        explicit_array_segments: Some(&spec.explicit_array_segments),
                    },
                    None,
                )?;
                continue;
            }

            let Some(path) =
                path_for_env_var(&name, prefix.as_deref(), &separator, lowercase_segments)
                    .map_err(|error| ConfigError::InvalidEnv {
                        name: name.clone(),
                        path: error.path,
                        message: error.message,
                    })?
            else {
                continue;
            };
            insert_env_value(
                &context,
                &mut state,
                &name,
                &raw_value,
                EnvInsertTarget {
                    path: &path,
                    explicit_array_segments: None,
                },
                None,
            )?;
        }

        let mut claimed_fallback_paths = BTreeMap::new();
        for (name, raw_value, binding) in fallback_vars {
            let normalized = canonicalize_runtime_env_target_path(
                &name,
                &binding.path,
                metadata,
                runtime_layers,
                &state.layer.value,
                runtime_shape,
            )?;
            if normalized.is_empty() {
                continue;
            }
            reject_conflicting_fallback(&name, &normalized, &claimed_fallback_paths)?;
            if get_value_at_path(&state.layer.value, &normalized).is_some()
                && state
                    .claimed_paths
                    .keys()
                    .any(|path| concrete_paths_overlap(path, &normalized))
            {
                continue;
            }
            claimed_fallback_paths.insert(normalized.clone(), name.clone());
            insert_env_value(
                &context,
                &mut state,
                &name,
                &raw_value,
                EnvInsertTarget {
                    path: &binding.path,
                    explicit_array_segments: None,
                },
                binding.decoder,
            )?;
        }

        Ok(state.into_layer())
    }
}

fn resolve_env_pairs(
    pairs: impl IntoIterator<Item = (OsString, OsString)>,
    process_input: bool,
    context: &EnvResolveContext<'_>,
) -> Result<(BTreeMap<String, String>, Option<String>), ConfigError> {
    let filtered = context
        .prefix
        .map(|prefix| crate::env_name::normalize_env_prefix(prefix, context.separator))
        .is_some_and(|prefix| !prefix.is_empty());
    let mut vars = BTreeMap::new();
    let mut duplicate_name = None;

    for (raw_name, raw_value) in pairs {
        let name = match raw_name.into_string() {
            Ok(name) => name,
            Err(_name) if process_input && filtered => continue,
            Err(name) => {
                return Err(ConfigError::NonUnicodeEnvironment {
                    name,
                    component: EnvironmentVariableComponent::Name,
                });
            }
        };
        if process_input && !process_env_name_is_relevant(&name, context)? {
            continue;
        }
        let value = raw_value
            .into_string()
            .map_err(|_| ConfigError::NonUnicodeEnvironment {
                name: OsString::from(&name),
                component: EnvironmentVariableComponent::Value,
            })?;
        if vars.insert(name.clone(), value).is_some() {
            duplicate_name.get_or_insert(name);
        }
    }

    Ok((vars, duplicate_name))
}

fn process_env_name_is_relevant(
    name: &str,
    context: &EnvResolveContext<'_>,
) -> Result<bool, ConfigError> {
    if context.bindings.contains_key(name) || context.env_overrides.contains_key(name) {
        return Ok(true);
    }

    path_for_env_var(
        name,
        context.prefix,
        context.separator,
        context.lowercase_segments,
    )
    .map(|path| path.is_some())
    .map_err(|error| ConfigError::InvalidEnv {
        name: name.to_owned(),
        path: error.path,
        message: error.message,
    })
}

fn reject_conflicting_fallback(
    name: &str,
    path: &str,
    claimed_fallback_paths: &BTreeMap<String, String>,
) -> Result<(), ConfigError> {
    for (existing_path, existing_name) in claimed_fallback_paths {
        if concrete_paths_overlap(existing_path, path) {
            return Err(ConfigError::InvalidEnv {
                name: name.to_owned(),
                path: path.to_owned(),
                message: format!(
                    "conflicting fallback environment variables `{existing_name}` and `{name}` target overlapping configuration paths `{existing_path}` and `{path}`"
                ),
            });
        }
    }

    Ok(())
}
