use std::collections::{BTreeMap, BTreeSet};

use crate::path::join_path;

use super::paths::try_normalize_metadata_path_with_explicit_arrays;
use super::{ConfigMetadata, FieldMetadata, MetadataPathSpec};

/// Prefixes child metadata paths with a parent field name.
#[must_use]
pub fn prefixed_metadata(
    prefix: &str,
    prefix_aliases: Vec<String>,
    metadata: ConfigMetadata,
) -> ConfigMetadata {
    if prefix.is_empty() || (metadata.fields.is_empty() && metadata.check_specs.is_empty()) {
        return metadata;
    }
    let prefix = normalize_prefix(prefix);
    let prefix_aliases = prefix_aliases
        .iter()
        .map(|alias| normalize_prefix(alias))
        .collect::<Vec<_>>();

    let mut prefixed = ConfigMetadata::from_fields(metadata.fields.into_iter().map(|field| {
        let mut aliases = Vec::new();
        let mut alias_explicit_array_segments = BTreeMap::new();
        let empty = BTreeSet::new();
        let mut add_alias = |parent: &MetadataPathSpec, suffix: &str| {
            // An empty child alias is invalid even when its parent has a name.
            if suffix.is_empty() && !field.path.is_empty() {
                aliases.push(String::new());
                return;
            }
            let indices = if suffix == field.path {
                &field.path_explicit_array_segments
            } else {
                field
                    .alias_explicit_array_segments
                    .get(suffix)
                    .unwrap_or(&empty)
            };
            let alias = parent.join(suffix, indices);
            if !alias.explicit_array_segments.is_empty() {
                alias_explicit_array_segments
                    .insert(alias.path.clone(), alias.explicit_array_segments);
            }
            aliases.push(alias.path);
        };
        for alias in &field.aliases {
            add_alias(&prefix, alias);
        }
        for parent in &prefix_aliases {
            add_alias(parent, &field.path);
            if !field.path.is_empty() {
                for alias in &field.aliases {
                    add_alias(parent, alias);
                }
            }
        }

        let canonical = prefix.join(&field.path, &field.path_explicit_array_segments);
        FieldMetadata {
            path: canonical.path,
            path_explicit_array_segments: canonical.explicit_array_segments,
            aliases,
            alias_explicit_array_segments,
            ..field
        }
    }));
    prefixed.extend_check_specs(
        metadata
            .check_specs
            .into_iter()
            .map(|check| check.prefixed(&prefix)),
    );
    prefixed
}

impl MetadataPathSpec {
    // The prefix shifts bracket indices by its segment count. Dotted numeric
    // keys must retain their original interpretation.
    pub(super) fn join(&self, suffix: &str, indices: &BTreeSet<usize>) -> Self {
        let path = if suffix.is_empty() {
            self.path.clone()
        } else {
            join_path(&self.path, suffix)
        };
        let mut explicit_array_segments = self.explicit_array_segments.clone();
        if !indices.is_empty() {
            let depth = self
                .path
                .split('.')
                .filter(|segment| !segment.is_empty())
                .count();
            explicit_array_segments.extend(indices.iter().map(|index| depth + index));
        }
        Self {
            path,
            explicit_array_segments,
        }
    }
}

fn normalize_prefix(prefix: &str) -> MetadataPathSpec {
    // Keep malformed and root-like prefixes visible to metadata validation.
    let (path, explicit_array_segments) = try_normalize_metadata_path_with_explicit_arrays(prefix)
        .ok()
        .filter(|(normalized, _)| !normalized.is_empty())
        .unwrap_or_else(|| (prefix.to_owned(), BTreeSet::new()));
    MetadataPathSpec {
        path,
        explicit_array_segments,
    }
}
