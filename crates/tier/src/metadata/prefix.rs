use std::collections::{BTreeMap, BTreeSet};

use crate::path::path_segments;

use super::paths::{
    join_explicit_array_segments, try_normalize_metadata_path_with_explicit_arrays,
};
use super::{ConfigMetadata, FieldMetadata, MetadataPathSpec};

/// Prefixes child metadata paths with a parent field name.
#[must_use]
pub fn prefixed_metadata(
    prefix: &str,
    prefix_aliases: Vec<String>,
    metadata: ConfigMetadata,
) -> ConfigMetadata {
    if metadata.fields.is_empty() && metadata.check_specs.is_empty() {
        return metadata;
    }
    let prefix = normalize_prefix(prefix);
    if prefix.path.is_empty() {
        return metadata;
    }
    let prefix_segment_count = path_segments(&prefix.path).len();
    let prefix_aliases = prefix_aliases
        .into_iter()
        .map(|alias| normalize_prefix(&alias))
        .collect::<Vec<_>>();

    let mut prefixed = ConfigMetadata::from_fields(metadata.fields.into_iter().map(|field| {
        let canonical_suffix = &field.path;

        let path = if canonical_suffix.is_empty() {
            prefix.path.clone()
        } else {
            format!("{}.{}", prefix.path, canonical_suffix)
        };

        let mut aliases = field
            .aliases
            .iter()
            .map(|alias| {
                if alias.is_empty() {
                    prefix.path.clone()
                } else {
                    format!("{}.{}", prefix.path, alias)
                }
            })
            .collect::<Vec<_>>();

        for prefix_alias in &prefix_aliases {
            if canonical_suffix.is_empty() {
                aliases.push(prefix_alias.path.clone());
                continue;
            }
            for suffix in std::iter::once(canonical_suffix).chain(field.aliases.iter()) {
                if prefix_alias.path.is_empty() {
                    aliases.push(suffix.clone());
                } else {
                    aliases.push(format!("{}.{suffix}", prefix_alias.path));
                }
            }
        }

        let path_explicit_array_segments = join_explicit_array_segments(
            &prefix.explicit_array_segments,
            prefix_segment_count,
            &field.path_explicit_array_segments,
        );
        let alias_explicit_array_segments = prefix_alias_explicit_array_segments(
            &prefix,
            prefix_segment_count,
            &prefix_aliases,
            &field,
        );

        FieldMetadata {
            path,
            aliases,
            path_explicit_array_segments,
            alias_explicit_array_segments,
            ..field
        }
    }));
    prefixed.extend_check_specs(
        metadata
            .check_specs
            .into_iter()
            .filter_map(|check| check.prefixed(&prefix)),
    );
    prefixed
}

fn normalize_prefix(prefix: &str) -> MetadataPathSpec {
    if prefix.is_empty() {
        return MetadataPathSpec {
            path: String::new(),
            explicit_array_segments: BTreeSet::new(),
        };
    }

    let (path, explicit_array_segments) = try_normalize_metadata_path_with_explicit_arrays(prefix)
        .ok()
        .filter(|(normalized, _)| !normalized.is_empty())
        .unwrap_or_else(|| (prefix.to_owned(), BTreeSet::new()));
    MetadataPathSpec {
        path,
        explicit_array_segments,
    }
}

fn prefix_alias_explicit_array_segments(
    prefix: &MetadataPathSpec,
    prefix_segment_count: usize,
    prefix_aliases: &[MetadataPathSpec],
    field: &FieldMetadata,
) -> BTreeMap<String, BTreeSet<usize>> {
    let mut explicit = BTreeMap::new();
    let empty_segments = BTreeSet::new();

    for alias in &field.aliases {
        let segments = field
            .alias_explicit_array_segments
            .get(alias)
            .unwrap_or(&empty_segments);
        let prefixed_alias = if alias.is_empty() {
            prefix.path.clone()
        } else {
            format!("{}.{alias}", prefix.path)
        };
        insert_explicit_array_segments(
            &mut explicit,
            prefixed_alias,
            join_explicit_array_segments(
                &prefix.explicit_array_segments,
                prefix_segment_count,
                segments,
            ),
        );
    }

    for prefix_alias in prefix_aliases {
        let prefix_alias_segment_count = path_segments(&prefix_alias.path).len();
        for suffix in std::iter::once(&field.path).chain(field.aliases.iter()) {
            let source_segments = if suffix == &field.path {
                &field.path_explicit_array_segments
            } else {
                field
                    .alias_explicit_array_segments
                    .get(suffix)
                    .unwrap_or(&empty_segments)
            };
            let alias = if prefix_alias.path.is_empty() {
                suffix.clone()
            } else if suffix.is_empty() {
                prefix_alias.path.clone()
            } else {
                format!("{}.{suffix}", prefix_alias.path)
            };
            insert_explicit_array_segments(
                &mut explicit,
                alias,
                join_explicit_array_segments(
                    &prefix_alias.explicit_array_segments,
                    prefix_alias_segment_count,
                    source_segments,
                ),
            );
        }
    }

    explicit
}

fn insert_explicit_array_segments(
    explicit: &mut BTreeMap<String, BTreeSet<usize>>,
    path: String,
    segments: BTreeSet<usize>,
) {
    if !segments.is_empty() {
        explicit.insert(path, segments);
    }
}
