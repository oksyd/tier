use std::cmp::Ordering;
use std::collections::BTreeMap;

use serde_json::Value;

use crate::error::ConfigError;
use crate::metadata::{AliasOverrideSpec, MetadataMatchScore, resolve_checked_aliases};
use crate::path::render_path_with_explicit_array_segments;
use crate::{ConfigMetadata, EnvDecoder};

use super::CustomEnvDecoder;
use super::path::parse_registered_path;

pub(super) enum RegisteredEnvDecoder {
    BuiltIn(EnvDecoder),
    Custom(CustomEnvDecoder),
}

pub(super) fn canonicalize_env_decoders<'a>(
    decoders: &'a BTreeMap<String, RegisteredEnvDecoder>,
    metadata: &ConfigMetadata,
    shape: &Value,
) -> Result<BTreeMap<String, &'a RegisteredEnvDecoder>, ConfigError> {
    if decoders.is_empty() {
        return Ok(BTreeMap::new());
    }
    let aliases = metadata.alias_override_specs()?;
    let mut origins = BTreeMap::<String, (String, &RegisteredEnvDecoder)>::new();

    for (path, decoder) in decoders {
        let (canonical, display_path) =
            canonicalize_decoder_registration_path(path, &aliases, shape)?;
        if let Some((first_path, first_decoder)) = origins.get(&canonical)
            && (first_path != &display_path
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

        origins.insert(canonical, (display_path, decoder));
    }

    Ok(origins
        .into_iter()
        .map(|(canonical, (_, decoder))| (canonical, decoder))
        .collect())
}

pub(super) fn select_decoder<'a, T>(
    path: &str,
    mut candidates: impl Iterator<Item = ((MetadataMatchScore, &'a str), T)>,
) -> Result<Option<T>, ConfigError> {
    // Wildcards and newly inferred arrays can make two different spellings
    // refer to the same index only when the variable is actually read.
    let Some(((mut best, mut first), mut selected)) = candidates.next() else {
        return Ok(None);
    };
    let mut conflict = None;
    for ((score, pattern), decoder) in candidates {
        match score.cmp(&best) {
            Ordering::Less => {}
            Ordering::Equal => conflict = Some(pattern),
            Ordering::Greater => {
                (best, first, selected) = (score, pattern, decoder);
                conflict = None;
            }
        }
    }
    if let Some(second) = conflict {
        return Err(ConfigError::MetadataConflict {
            kind: "environment decoder",
            name: path.to_owned(),
            first_path: first.to_owned(),
            second_path: second.to_owned(),
        });
    }
    Ok(Some(selected))
}

fn canonicalize_decoder_registration_path(
    path: &str,
    aliases: &[AliasOverrideSpec],
    shape: &Value,
) -> Result<(String, String), ConfigError> {
    let spec = parse_registered_path(path, "environment decoder path")?;
    let (canonical, _) =
        resolve_checked_aliases(&spec.path, &spec.explicit_array_segments, aliases, shape)
            .map_err(|message| ConfigError::MetadataInvalid {
                path: path.to_owned(),
                message: format!("invalid environment decoder path: {message}"),
            })?;
    let display_path =
        render_path_with_explicit_array_segments(&spec.path, &spec.explicit_array_segments);
    Ok((canonical, display_path))
}
