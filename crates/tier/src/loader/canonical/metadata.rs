use std::borrow::Cow;
use std::collections::{BTreeMap, BTreeSet};

use serde_json::Value;

use super::super::Layer;
use crate::metadata::{AliasContext, AliasOverrideSpec, resolve_aliases};
use crate::path::{
    collect_matching_values, direct_child_array_index, get_value_at_path, is_array_index_segment,
    path_matches_pattern, path_segments, rewrite_alias_path, try_canonicalize_runtime_path,
    visit_paths,
};
use crate::{ConfigError, ConfigMetadata, MergeStrategy};

use super::runtime_array_segments_for_path;

pub(super) fn canonicalize_layer_aliases(
    metadata: &ConfigMetadata,
    layer: &Layer,
    base: Option<&Value>,
) -> Result<Vec<AliasOverrideSpec>, ConfigError> {
    let value = &layer.value;
    let mut aliases = metadata.alias_override_specs()?;
    if let Some(base) = base
        && aliases
            .iter()
            .any(|spec| spec.alias.split('.').any(is_array_index_segment))
        && metadata
            .fields()
            .iter()
            .any(|field| field.merge == MergeStrategy::Append)
    {
        aliases = localize_append_aliases(aliases, metadata, layer, base);
    }
    let mut canonicalized = BTreeMap::new();
    let mut specs = Vec::new();

    for mut spec in aliases {
        let alias =
            match resolve_metadata_path(&spec.alias, &spec.alias_explicit_array_segments, value) {
                Ok(alias) => alias,
                Err(_) if collect_matching_values(value, &spec.alias).is_empty() => continue,
                Err(error) => return Err(error),
            };
        let canonical = resolve_metadata_path(
            &spec.canonical,
            &spec.canonical_explicit_array_segments,
            value,
        )?;
        if alias == canonical {
            continue;
        }
        if let Some(first_path) =
            canonicalized.insert((alias.clone(), spec.rank), canonical.clone())
            && first_path != canonical
        {
            return Err(ConfigError::MetadataConflict {
                kind: "alias",
                name: alias,
                first_path,
                second_path: canonical,
            });
        }
        // A layer may introduce an array absent from every earlier layer.
        // Resolve its concrete indices before rewriting both values and traces.
        spec.alias_explicit_array_segments
            .extend(runtime_array_segments_for_path(value, &alias));
        spec.canonical_explicit_array_segments
            .extend(runtime_array_segments_for_path(value, &canonical));
        spec.alias = alias;
        spec.canonical = canonical;
        specs.push(spec);
    }

    Ok(specs)
}

// Aliases refer to the merged array. Translate the first appended index
// to the layer's coordinates. Its elements are new, so deeper indices stay local.
fn localize_append_aliases(
    mut pending: Vec<AliasOverrideSpec>,
    metadata: &ConfigMetadata,
    layer: &Layer,
    base: &Value,
) -> Vec<AliasOverrideSpec> {
    // Match the containers actually supplied by this layer, even when
    // a parent is known by a different name in the merged configuration.
    let mut containers = BTreeMap::new();
    visit_paths(&layer.value, "", &mut |path, value| {
        if value.is_array() || value.is_object() {
            let indices = runtime_array_segments_for_path(&layer.value, path);
            let (target, _) = resolve_aliases(path, &indices, &pending, AliasContext::Exact(base));
            containers.insert(target, (value, layer.is_indexed_patch(path)));
        }
    });
    let mut localized = Vec::with_capacity(pending.len());
    'alias: while let Some(mut spec) = pending.pop() {
        let segments = path_segments(&spec.alias);
        let Some(last) = segments
            .iter()
            .rposition(|segment| is_array_index_segment(segment))
        else {
            localized.push(spec);
            continue;
        };
        for depth in 0..=last {
            let parent = segments[..depth].join(".");
            let Some(existing) = get_value_at_path(base, &parent) else {
                break;
            };
            let container = containers.get(&parent);
            let indexed = container.is_some_and(|(_, indexed)| *indexed);
            let strategy = metadata
                .merge_strategy_at(&parent, &crate::path::array_paths_in(base))
                .unwrap_or_default();
            if !indexed && strategy == MergeStrategy::Replace {
                break;
            }
            if !indexed && let Some(array) = existing.as_array() {
                if strategy != MergeStrategy::Append
                    || !container.is_some_and(|(value, _)| value.is_array())
                {
                    break;
                }
                let Some(index) = direct_child_array_index(&parent, &spec.alias) else {
                    break;
                };
                let Some(local) = index.checked_sub(array.len()) else {
                    continue 'alias;
                };
                let local = local.to_string();
                for path in [&mut spec.alias, &mut spec.canonical] {
                    if direct_child_array_index(&parent, path) == Some(index) {
                        let mut parts = path_segments(path);
                        parts[depth] = &local;
                        *path = parts.join(".");
                    }
                }
                break;
            }
            // Wildcard branches can have different existing array lengths.
            if segments[depth] == "*" {
                let prefix = &segments[..=depth];
                let pattern = prefix.join(".");
                for path in containers
                    .keys()
                    .filter(|path| path_matches_pattern(path, &pattern))
                {
                    let concrete = path_segments(path);
                    let mut bound = spec.clone();
                    bound.alias = rewrite_alias_path(&concrete, prefix, &spec.alias);
                    bound.canonical = rewrite_alias_path(&concrete, prefix, &spec.canonical);
                    pending.push(bound);
                }
                continue 'alias;
            }
        }
        localized.push(spec);
    }
    localized
}

// Numeric segments are relative to this document. Never replace a declared
// map key such as "00" with an index just because an earlier layer was an array.
pub(in crate::loader) fn resolve_metadata_paths(
    metadata: &ConfigMetadata,
    value: &Value,
) -> Result<Vec<AliasOverrideSpec>, ConfigError> {
    let resolve =
        |path: &str, indices: &BTreeSet<usize>| resolve_metadata_path(path, indices, value);
    let mut fields = Cow::Borrowed(metadata.fields());
    for (index, declared) in metadata.fields().iter().enumerate() {
        if let Cow::Owned(mapped) = declared.try_map_paths(resolve)? {
            fields.to_mut()[index] = mapped;
        }
    }
    let mut targets = BTreeMap::new();
    for field in fields.iter() {
        if let Some(env) = &field.env
            && let Some(first_env) = targets.insert(&field.path, env)
            && first_env != env
        {
            return Err(ConfigError::MetadataConflict {
                kind: "environment override target",
                name: field.path.clone(),
                first_path: first_env.clone(),
                second_path: env.clone(),
            });
        }
    }
    for spec in metadata
        .check_specs()
        .iter()
        .flat_map(|check| check.paths())
    {
        resolve(&spec.path, &spec.explicit_array_segments)?;
    }
    match fields {
        Cow::Borrowed(_) => metadata.alias_override_specs(),
        Cow::Owned(fields) => ConfigMetadata::from_fields(fields).alias_override_specs(),
    }
}

fn resolve_metadata_path(
    path: &str,
    explicit_array_segments: &BTreeSet<usize>,
    value: &Value,
) -> Result<String, ConfigError> {
    try_canonicalize_runtime_path(value, path, explicit_array_segments)
        .map_err(|message| invalid_runtime_metadata_path(path, message))
}

fn invalid_runtime_metadata_path(path: &str, message: String) -> ConfigError {
    ConfigError::MetadataInvalid {
        path: path.to_owned(),
        message: format!("invalid metadata path: {message}"),
    }
}
