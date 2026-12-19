use std::collections::{BTreeMap, BTreeSet};

use serde_json::Value;

use crate::ConfigError;
use crate::metadata::paths::{
    alias_mapping_is_lossless, alias_overlap_sample_path, alias_patterns_are_ambiguous,
    render_metadata_path, validate_metadata_path,
};
use crate::path::{
    alias_rank, canonicalize_runtime_path, infer_array_indices, normalize_path, padded_index,
    path_segments, rewrite_alias_path, segment_parent, try_canonicalize_runtime_path,
};

use super::super::{AliasOverrideSpec, ConfigMetadata, FieldMetadata};

impl ConfigMetadata {
    /// Returns explicit path aliases keyed by alias path.
    pub fn alias_overrides(&self) -> Result<BTreeMap<String, String>, ConfigError> {
        Ok(self
            .alias_override_specs()?
            .into_iter()
            .map(|spec| {
                (
                    render_metadata_path(&spec.alias, &spec.alias_explicit_array_segments),
                    render_metadata_path(&spec.canonical, &spec.canonical_explicit_array_segments),
                )
            })
            .collect())
    }

    pub(crate) fn alias_override_specs(&self) -> Result<Vec<AliasOverrideSpec>, ConfigError> {
        alias_override_specs(self.fields.iter())
    }
}

pub(super) fn alias_override_specs<'a>(
    fields: impl Iterator<Item = &'a FieldMetadata> + Clone,
) -> Result<Vec<AliasOverrideSpec>, ConfigError> {
    let mut aliases = BTreeMap::<&str, &str>::new();
    let mut specs = Vec::new();
    let canonical_paths = fields
        .clone()
        .map(|field| field.path.as_str())
        .collect::<BTreeSet<_>>();

    for field in fields {
        validate_metadata_path(&field.path)?;
        for alias in &field.aliases {
            validate_metadata_path(alias)?;
            validate_alias(field, alias, &canonical_paths)?;
            if let Some(first_path) = aliases.get(alias.as_str())
                && *first_path != field.path
            {
                return Err(ConfigError::MetadataConflict {
                    kind: "alias",
                    name: alias.clone(),
                    first_path: (*first_path).to_owned(),
                    second_path: field.path.clone(),
                });
            }
            if let Some((other_alias, sample_path)) =
                ambiguous_alias_overlap(&aliases, alias, &field.path)
            {
                return Err(ConfigError::MetadataInvalid {
                    path: alias.clone(),
                    message: format!(
                        "alias `{alias}` overlaps ambiguously with `{other_alias}` for concrete path `{sample_path}`"
                    ),
                });
            }
            aliases.insert(alias, &field.path);
            specs.push(AliasOverrideSpec {
                rank: alias_rank(alias),
                alias: alias.clone(),
                alias_explicit_array_segments: field
                    .alias_explicit_array_segments
                    .get(alias)
                    .cloned()
                    .unwrap_or_default(),
                canonical: field.path.clone(),
                canonical_explicit_array_segments: field.path_explicit_array_segments.clone(),
            });
        }
    }
    Ok(specs)
}

pub(crate) enum AliasContext<'a> {
    Metadata,
    // Keys from a layer or a trace already have their original spelling.
    Exact(&'a Value),
    Lookup(&'a Value),
}

// Check the registration as written, then again if an alias moves an index
// under a different container.
pub(crate) fn resolve_checked_aliases(
    path: &str,
    explicit: &BTreeSet<usize>,
    specs: &[AliasOverrideSpec],
    shape: &Value,
) -> Result<(String, BTreeSet<usize>), String> {
    let path = try_canonicalize_runtime_path(shape, path, explicit)?;
    if specs.is_empty() {
        return Ok((path, explicit.clone()));
    }
    let (mut target, indices) =
        resolve_aliases(&path, explicit, specs, AliasContext::Lookup(shape));
    if target != path || &indices != explicit {
        target = try_canonicalize_runtime_path(shape, &target, &indices)?;
    }
    Ok((target, indices))
}

pub(crate) fn resolve_aliases(
    path: &str,
    explicit_array_segments: &BTreeSet<usize>,
    specs: &[AliasOverrideSpec],
    context: AliasContext<'_>,
) -> (String, BTreeSet<usize>) {
    let (shape, mut path) = match context {
        AliasContext::Metadata => (None, normalize_path(path)),
        AliasContext::Exact(shape) => (Some(shape), normalize_path(path)),
        AliasContext::Lookup(shape) => (Some(shape), canonicalize_runtime_path(shape, path)),
    };
    let mut indices = explicit_array_segments.clone();
    let mut resolved = 0;
    // A parent alias can expose child aliases. Each rewrite must consume
    // another segment of the original suffix, even if the target is deeper.
    while !specs.is_empty() {
        let segments = path_segments(&path);
        let Some(spec) = specs
            .iter()
            .filter(|spec| spec.rank.0 > resolved && spec.rank.0 <= segments.len())
            .filter(|spec| alias_spec_matches(&segments, &indices, spec, &context))
            .max_by_key(|spec| spec.rank)
        else {
            break;
        };
        let alias = path_segments(&spec.alias);
        let has_suffix = segments.len() > alias.len();
        path = rewrite_alias_path(&segments, &alias, &spec.canonical);
        resolved = spec.canonical.split('.').count();

        // Wildcards keep their container type. The suffix moves with the prefix.
        let previous =
            std::mem::replace(&mut indices, spec.canonical_explicit_array_segments.clone());
        for index in previous {
            match alias.get(index) {
                Some(&"*") => {
                    indices.insert(index);
                }
                None => {
                    indices.insert(resolved + (index - alias.len()));
                }
                _ => {}
            }
        }
        if let Some(shape) = shape {
            // A parent alias can reveal the array containing the next field.
            if matches!(context, AliasContext::Lookup(_)) && path.contains(".0") {
                path = canonicalize_runtime_path(shape, &path);
            }
            infer_array_indices(shape, &mut path, &spec.canonical, &mut indices);
        }
        if !has_suffix {
            break;
        }
    }
    (path, indices)
}

fn alias_spec_matches(
    path: &[&str],
    indices: &BTreeSet<usize>,
    spec: &AliasOverrideSpec,
    context: &AliasContext<'_>,
) -> bool {
    spec.alias
        .split('.')
        .zip(path)
        .enumerate()
        .all(|(index, (expected, actual))| {
            if expected == "*" {
                return true;
            }
            let is_index = indices.contains(&index);
            if expected == *actual {
                if is_index == spec.alias_explicit_array_segments.contains(&index) {
                    return true;
                }
            } else if padded_index(expected) != Some(*actual) {
                return false;
            } else if matches!(context, AliasContext::Exact(_)) {
                // A layer already distinguishes numeric object keys from array indices.
                return is_index;
            }
            let (AliasContext::Lookup(shape) | AliasContext::Exact(shape)) = context else {
                return false;
            };
            let target = rewrite_alias_path(path, &path_segments(&spec.alias), &spec.canonical);
            segment_parent(shape, &target, index).map_or(is_index, Value::is_array)
        })
}

fn validate_alias(
    field: &FieldMetadata,
    alias: &str,
    canonical_paths: &BTreeSet<&str>,
) -> Result<(), ConfigError> {
    if alias.is_empty() {
        return Err(ConfigError::MetadataInvalid {
            path: alias.to_owned(),
            message: "aliases cannot target the root path".to_owned(),
        });
    }
    if field.path.is_empty() {
        return Err(ConfigError::MetadataInvalid {
            path: alias.to_owned(),
            message: "aliases cannot rewrite the root path".to_owned(),
        });
    }
    if !alias_mapping_is_lossless(alias, &field.path) {
        return Err(ConfigError::MetadataInvalid {
            path: alias.to_owned(),
            message: format!(
                "alias `{alias}` must preserve wildcard positions and cannot be deeper than canonical path `{}`",
                field.path
            ),
        });
    }
    if canonical_paths.contains(alias) && alias != field.path {
        return Err(ConfigError::MetadataConflict {
            kind: "alias",
            name: alias.to_owned(),
            first_path: alias.to_owned(),
            second_path: field.path.clone(),
        });
    }
    Ok(())
}

fn ambiguous_alias_overlap<'a>(
    aliases: &BTreeMap<&'a str, &str>,
    alias: &str,
    canonical: &str,
) -> Option<(&'a str, String)> {
    aliases.iter().find_map(|(other_alias, other_canonical)| {
        alias_patterns_are_ambiguous(alias, canonical, other_alias, other_canonical)
            .then(|| (*other_alias, alias_overlap_sample_path(alias, other_alias)))
    })
}
