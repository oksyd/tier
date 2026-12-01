use std::collections::BTreeSet;

use crate::loader::canonical::canonicalize_runtime_path;
use crate::loader::de::insert_path_with_shape_and_explicit_arrays;
use crate::loader::overrides::{ParsedOverride, parse_env_override_value};
use crate::loader::path::{
    ensure_path_safe_keys, try_normalize_external_path_with_explicit_arrays,
};
use crate::{ConfigError, EnvDecoder};

use super::EnvLayerContext;
use crate::loader::env::target::{
    canonicalize_runtime_env_target_path_with_explicit_arrays, claim_env_path,
};
use crate::loader::env_decoder::{RegisteredEnvDecoder, env_decoder_for_path};
use crate::loader::layer::OverrideLayer;

pub(super) struct EnvInsertTarget<'a> {
    pub(super) path: &'a str,
    pub(super) explicit_array_segments: Option<&'a BTreeSet<usize>>,
}

pub(super) fn insert_env_value(
    context: &EnvLayerContext<'_>,
    state: &mut OverrideLayer,
    name: &str,
    raw_value: &str,
    target: EnvInsertTarget<'_>,
    decoder: Option<EnvDecoder>,
) -> Result<(), ConfigError> {
    let original_path = target.path;
    let (_, parsed_explicit_array_segments) =
        try_normalize_external_path_with_explicit_arrays(original_path).map_err(|message| {
            ConfigError::InvalidEnv {
                name: name.to_owned(),
                path: original_path.to_owned(),
                message,
            }
        })?;
    let explicit_array_segments = target
        .explicit_array_segments
        .unwrap_or(&parsed_explicit_array_segments);
    let (path, explicit_array_segments) =
        canonicalize_runtime_env_target_path_with_explicit_arrays(
            name,
            original_path,
            explicit_array_segments,
            context.metadata,
            context.runtime_layers,
            &state.layer.value,
            context.runtime_shape,
        )?;
    if path.is_empty() {
        return Ok(());
    }

    let parsed = decode_env_value(context, name, raw_value, &path, decoder)?;
    let segments = path.split('.').collect::<Vec<_>>();
    insert_path_with_shape_and_explicit_arrays(
        &mut state.layer.value,
        Some(context.runtime_shape),
        &segments,
        &explicit_array_segments,
        parsed.value,
    )
    .map_err(|message| ConfigError::InvalidEnv {
        name: name.to_owned(),
        path: path.clone(),
        message,
    })?;
    let path = canonicalize_runtime_path(&state.layer.value, &path);
    claim_env_path(name, &path, &mut state.claimed_paths)?;
    state.record_override(&path, name, parsed.string_coercion_suffixes);
    Ok(())
}

fn decode_env_value(
    context: &EnvLayerContext<'_>,
    name: &str,
    raw_value: &str,
    path: &str,
    decoder: Option<EnvDecoder>,
) -> Result<ParsedOverride, ConfigError> {
    let registered_decoder = decoder
        .is_none()
        .then(|| env_decoder_for_path(path, context.env_decoders))
        .flatten();
    let decoder = decoder
        .or_else(|| {
            if registered_decoder.is_some() {
                return None;
            }
            context
                .metadata
                .matching_fields_for_path(path)
                .into_iter()
                .rev()
                .find_map(|field| field.env_decode)
        })
        .map(RegisteredEnvDecoder::BuiltIn);

    let parsed = parse_env_override_value(raw_value, registered_decoder.or(decoder.as_ref()))
        .map_err(|message| ConfigError::InvalidEnv {
            name: name.to_owned(),
            path: path.to_owned(),
            message,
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
