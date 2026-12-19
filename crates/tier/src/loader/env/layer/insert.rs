use std::collections::BTreeSet;
use std::ffi::OsStr;

use crate::loader::overrides::{ParsedOverride, parse_env_override_value};
use crate::loader::path::ensure_path_safe_keys;
use crate::metadata::metadata_match_score;
use crate::path::insert_resolved_value;
use crate::{ConfigError, EnvDecoder, EnvironmentVariableComponent, FieldMetadata};

use super::EnvLayerContext;
use crate::loader::env::target::claim_env_path;
use crate::loader::env_decoder::{RegisteredEnvDecoder, select_decoder};
use crate::loader::layer::OverrideLayer;

pub(super) fn insert_env_value(
    context: &EnvLayerContext<'_>,
    state: &mut OverrideLayer,
    name: &str,
    raw_value: &OsStr,
    (path, arrays): (String, BTreeSet<usize>),
    decoder: Option<EnvDecoder>,
) -> Result<(), ConfigError> {
    claim_env_path(name, &path, &mut state.claimed_paths)?;
    let raw_value = raw_value
        .to_str()
        .ok_or_else(|| ConfigError::NonUnicodeEnvironment {
            name: name.into(),
            component: EnvironmentVariableComponent::Value,
        })?;
    let parsed = decode_env_value(context, name, raw_value, &path, decoder, &arrays)?;
    insert_resolved_value(&mut state.layer.value, &path, &arrays, parsed.value).map_err(
        |message| ConfigError::InvalidEnv {
            name: name.to_owned(),
            path: path.clone(),
            message,
        },
    )?;
    state.record_override(&path, &arrays, name, parsed.coerce_strings);
    Ok(())
}

fn decode_env_value(
    context: &EnvLayerContext<'_>,
    name: &str,
    raw_value: &str,
    path: &str,
    decoder: Option<EnvDecoder>,
    arrays: &BTreeSet<usize>,
) -> Result<ParsedOverride, ConfigError> {
    let is_array = |parent: &str| arrays.contains(&parent.split_terminator('.').count());
    let registered = context
        .env_decoders
        .iter()
        .filter_map(|(pattern, &decoder)| {
            let score = metadata_match_score(path, pattern, &is_array)?;
            Some(((score, pattern.as_str()), decoder))
        });
    let binding = decoder.map(RegisteredEnvDecoder::BuiltIn);
    let field_decoder;
    let decoder = if let Some(binding) = &binding {
        Some(binding)
    } else if arrays.is_empty()
        && let Some(&exact) = context.env_decoders.get(path)
    {
        Some(exact)
    } else if let Some(decoder) = select_decoder(path, registered)? {
        Some(decoder)
    } else {
        field_decoder = select_decoder(
            path,
            context
                .metadata
                .matching_properties(path, &is_array, FieldMetadata::decoder),
        )?
        .map(RegisteredEnvDecoder::BuiltIn);
        field_decoder.as_ref()
    };
    let parsed = parse_env_override_value(raw_value, decoder).map_err(|message| {
        ConfigError::InvalidEnv {
            name: name.to_owned(),
            path: path.to_owned(),
            message,
        }
    })?;
    ensure_path_safe_keys(&parsed.value, path).map_err(|error| match error {
        ConfigError::InvalidPathKey { path, key, message } => ConfigError::InvalidEnv {
            name: name.to_owned(),
            path,
            message: format!(
                "decoded environment value contains unsupported object key `{key}`: {message}"
            ),
        },
        _ => error,
    })?;

    Ok(parsed)
}
