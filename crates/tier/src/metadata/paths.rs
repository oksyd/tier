use std::collections::BTreeSet;

use crate::ConfigError;
use crate::path::{
    alias_rank, path_matches_pattern_in, path_segments, render_path_with_explicit_array_segments,
    rewrite_alias_path,
};

use super::{MetadataMatchScore, MetadataPathSpec};

pub(super) fn normalize_check_path_group_specs<I>(paths: I) -> Option<Vec<MetadataPathSpec>>
where
    I: IntoIterator<Item = String>,
{
    let mut normalized = Vec::new();
    for path in paths {
        let path = normalize_check_path(&path);
        if normalized.contains(&path) {
            continue;
        }
        normalized.push(path);
    }
    (!normalized.is_empty()).then_some(normalized)
}

pub(super) fn normalize_check_path(path: &str) -> MetadataPathSpec {
    let (path, explicit_array_segments) = normalize_metadata_path_with_explicit_arrays(path);
    MetadataPathSpec {
        path,
        explicit_array_segments,
    }
}

pub(super) fn path_spec_to_public_path(spec: &MetadataPathSpec) -> String {
    render_metadata_path(&spec.path, &spec.explicit_array_segments)
}

pub(super) fn render_metadata_path(
    path: &str,
    explicit_array_segments: &BTreeSet<usize>,
) -> String {
    if try_normalize_metadata_path(path).is_err() {
        return path.to_owned();
    }
    render_path_with_explicit_array_segments(path, explicit_array_segments)
}

pub(super) fn normalize_metadata_path(path: &str) -> String {
    try_normalize_metadata_path(path).unwrap_or_else(|_| path.to_owned())
}

pub(super) fn normalize_metadata_path_with_explicit_arrays(
    path: &str,
) -> (String, BTreeSet<usize>) {
    try_normalize_metadata_path_with_explicit_arrays(path)
        .unwrap_or_else(|_| (path.to_owned(), BTreeSet::new()))
}

pub(super) fn validate_metadata_path(path: &str) -> Result<(), ConfigError> {
    try_normalize_metadata_path(path)
        .map(|_| ())
        .map_err(|message| ConfigError::MetadataInvalid {
            path: path.to_owned(),
            message: format!("invalid metadata path: {message}"),
        })
}

pub(super) fn validate_check_path(path: &str) -> Result<(), ConfigError> {
    validate_metadata_path(path)?;
    if normalize_metadata_path(path).is_empty() {
        return Err(ConfigError::MetadataInvalid {
            path: path.to_owned(),
            message: "invalid metadata path: cross-field checks cannot use the root path"
                .to_owned(),
        });
    }
    Ok(())
}

pub(super) fn try_normalize_metadata_path(path: &str) -> Result<String, String> {
    try_normalize_metadata_path_with_explicit_arrays(path).map(|(path, _)| path)
}

pub(super) fn try_normalize_metadata_path_with_explicit_arrays(
    path: &str,
) -> Result<(String, BTreeSet<usize>), String> {
    let (path, explicit) = crate::path::normalize_external_path_with_explicit_arrays(path)?;
    if path
        .split('.')
        .any(|segment| segment != "*" && segment.contains('*'))
    {
        return Err("wildcard path segments must be exactly `*`".to_owned());
    }
    Ok((path, explicit))
}

pub(crate) fn metadata_match_score(
    path: &str,
    candidate: &str,
    is_array: &dyn Fn(&str) -> bool,
) -> Option<MetadataMatchScore> {
    (candidate == path || path_matches_pattern_in(path, candidate, is_array))
        .then(|| MetadataMatchScore::for_pattern(candidate))
}

impl MetadataMatchScore {
    pub(crate) fn for_pattern(pattern: &str) -> Self {
        let positional_specificity = pattern
            .split('.')
            .filter(|segment| !segment.is_empty())
            .map(|segment| segment != "*")
            .collect::<Vec<_>>();
        let specificity = positional_specificity
            .iter()
            .filter(|&&specific| specific)
            .count();
        Self {
            segment_count: positional_specificity.len(),
            specificity,
            positional_specificity,
        }
    }
}

pub(super) fn alias_mapping_is_lossless(alias: &str, canonical: &str) -> bool {
    let alias_segments = path_segments(alias);
    let canonical_segments = path_segments(canonical);
    if canonical_segments.len() < alias_segments.len() {
        return false;
    }

    for index in 0..alias_segments.len() {
        let alias_wildcard = alias_segments[index] == "*";
        let canonical_wildcard = canonical_segments[index] == "*";
        if alias_wildcard != canonical_wildcard {
            return false;
        }
    }

    !canonical_segments[alias_segments.len()..].contains(&"*")
}

pub(super) fn alias_patterns_are_ambiguous(
    left_alias: &str,
    left_canonical: &str,
    right_alias: &str,
    right_canonical: &str,
) -> bool {
    if alias_rank(left_alias) != alias_rank(right_alias) {
        return false;
    }

    let left_segments = path_segments(left_alias);
    let right_segments = path_segments(right_alias);
    if left_segments.len() != right_segments.len() {
        return false;
    }

    if !left_segments
        .iter()
        .zip(right_segments.iter())
        .all(|(left, right)| *left == "*" || *right == "*" || left == right)
    {
        return false;
    }

    let sample_path = alias_overlap_sample_path(left_alias, right_alias);
    let concrete_segments = path_segments(&sample_path);
    rewrite_alias_path(
        &concrete_segments,
        &path_segments(left_alias),
        left_canonical,
    ) != rewrite_alias_path(
        &concrete_segments,
        &path_segments(right_alias),
        right_canonical,
    )
}

pub(super) fn alias_overlap_sample_path(left: &str, right: &str) -> String {
    path_segments(left)
        .into_iter()
        .zip(path_segments(right))
        .map(|(left, right)| {
            if left == "*" && right == "*" {
                "item".to_owned()
            } else if left == "*" {
                right.to_owned()
            } else {
                left.to_owned()
            }
        })
        .collect::<Vec<_>>()
        .join(".")
}
