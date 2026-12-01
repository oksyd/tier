use std::collections::{BTreeMap, BTreeSet};

use crate::error::ConfigError;
use crate::metadata::{AliasOverrideSpec, canonicalize_path_with_alias_specs_and_array_segments};
use crate::path::{path_matches_pattern, render_path_with_explicit_array_segments};
use crate::{ConfigMetadata, EnvDecoder};

use super::canonical::try_canonicalize_runtime_path_across_layers_with_explicit_arrays;
use super::path::try_normalize_external_path_with_explicit_arrays;
use super::{CustomEnvDecoder, Layer};

pub(super) enum RegisteredEnvDecoder {
    BuiltIn(EnvDecoder),
    Custom(CustomEnvDecoder),
}

pub(super) fn canonicalize_env_decoders<'a>(
    decoders: &'a BTreeMap<String, RegisteredEnvDecoder>,
    metadata: &ConfigMetadata,
    layers: &[Layer],
) -> Result<BTreeMap<String, &'a RegisteredEnvDecoder>, ConfigError> {
    if decoders.is_empty() {
        return Ok(BTreeMap::new());
    }
    let aliases = metadata.alias_override_specs()?;
    let mut origins = BTreeMap::<String, (String, BTreeSet<usize>, &RegisteredEnvDecoder)>::new();

    for (path, decoder) in decoders {
        let (canonical, display_path, canonical_explicit_array_segments) =
            canonicalize_decoder_registration_path(path, &aliases, layers)?;
        if let Some((first_path, first_segments, first_decoder)) = origins.get(&canonical)
            && (first_path != &display_path
                || first_segments != &canonical_explicit_array_segments
                || !matches!((*first_decoder, decoder),
                    (RegisteredEnvDecoder::BuiltIn(first), RegisteredEnvDecoder::BuiltIn(second))
                        if first == second))
        {
            return Err(ConfigError::MetadataConflict {
                kind: "environment decoder",
                name: canonical,
                first_path: first_path.clone(),
                second_path: display_path,
            });
        }

        origins.insert(
            canonical,
            (display_path, canonical_explicit_array_segments, decoder),
        );
    }

    Ok(origins
        .into_iter()
        .map(|(canonical, (_, _, decoder))| (canonical, decoder))
        .collect())
}

pub(super) fn env_decoder_for_path<'a>(
    path: &str,
    decoders: &BTreeMap<String, &'a RegisteredEnvDecoder>,
) -> Option<&'a RegisteredEnvDecoder> {
    let mut best = None::<((usize, usize), &str, &RegisteredEnvDecoder)>;
    for (pattern, decoder) in decoders {
        if !path_matches_pattern(path, pattern) {
            continue;
        }
        let score = pattern
            .split('.')
            .fold((0, 0), |(count, specific), segment| {
                (count + 1, specific + usize::from(segment != "*"))
            });
        if best.as_ref().is_none_or(|(best_score, best_pattern, _)| {
            score > *best_score
                || (score == *best_score
                    && pattern
                        .split('.')
                        .map(|segment| segment != "*")
                        .cmp(best_pattern.split('.').map(|segment| segment != "*"))
                        .is_gt())
        }) {
            best = Some((score, pattern.as_str(), *decoder));
        }
    }
    best.map(|(_, _, decoder)| decoder)
}

fn canonicalize_decoder_registration_path(
    path: &str,
    aliases: &[AliasOverrideSpec],
    layers: &[Layer],
) -> Result<(String, String, BTreeSet<usize>), ConfigError> {
    let (registered_path, explicit_array_segments) =
        try_normalize_external_path_with_explicit_arrays(path)
            .map_err(|message| invalid_decoder_registration_path(path, message))?;
    if registered_path.is_empty() {
        return Err(invalid_decoder_registration_path(
            path,
            "configuration path cannot be empty".to_owned(),
        ));
    }
    let normalized = try_canonicalize_runtime_path_across_layers_with_explicit_arrays(
        &registered_path,
        &explicit_array_segments,
        layers,
    )
    .map_err(|message| invalid_decoder_registration_path(path, message))?;
    let (canonical, canonical_explicit_array_segments) =
        canonicalize_path_with_alias_specs_and_array_segments(
            &normalized,
            &explicit_array_segments,
            aliases,
            None,
        );
    let display_path =
        render_path_with_explicit_array_segments(&normalized, &explicit_array_segments);
    Ok((canonical, display_path, canonical_explicit_array_segments))
}

fn invalid_decoder_registration_path(path: &str, message: String) -> ConfigError {
    ConfigError::MetadataInvalid {
        path: path.to_owned(),
        message: format!("invalid environment decoder path: {message}"),
    }
}
