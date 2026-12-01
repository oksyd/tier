use std::collections::{BTreeMap, BTreeSet};

use crate::metadata::paths::normalize_metadata_path_with_explicit_arrays;
use crate::metadata::validation::normalize_check_specs;

use super::super::{ConfigMetadata, FieldMetadata};

impl ConfigMetadata {
    pub(super) fn normalize(&mut self) {
        for field in &mut self.fields {
            let (path, parsed_explicit_array_segments) =
                normalize_metadata_path_with_explicit_arrays(&field.path);
            field.path = path;
            if field.path_explicit_array_segments.is_empty() {
                field.path_explicit_array_segments = parsed_explicit_array_segments;
            }
            field.alias_explicit_array_segments = normalize_alias_explicit_array_segments(
                std::mem::take(&mut field.alias_explicit_array_segments),
                field.aliases.iter().map(String::as_str),
            );
            field.aliases = std::mem::take(&mut field.aliases)
                .into_iter()
                .map(|alias| {
                    let (alias, parsed_explicit_array_segments) =
                        normalize_metadata_path_with_explicit_arrays(&alias);
                    if !parsed_explicit_array_segments.is_empty() {
                        field
                            .alias_explicit_array_segments
                            .entry(alias.clone())
                            .or_insert(parsed_explicit_array_segments);
                    }
                    alias
                })
                .filter(|alias| alias != &field.path)
                .collect();
            field.aliases.sort();
            field.aliases.dedup();
            field
                .alias_explicit_array_segments
                .retain(|alias, _| field.aliases.contains(alias));
        }

        // Stable sorting preserves declaration order within each path so later
        // annotations still override earlier ones when duplicates are merged.
        self.fields
            .sort_by(|left, right| field_merge_key(left).cmp(&field_merge_key(right)));
        let mut merged = Vec::<FieldMetadata>::with_capacity(self.fields.len());
        for field in self.fields.drain(..) {
            if let Some(existing) = merged.last_mut()
                && field_merge_key(existing) == field_merge_key(&field)
            {
                existing.merge_from(field);
            } else {
                merged.push(field);
            }
        }
        self.fields = merged;
        self.check_specs = normalize_check_specs(self.check_specs.drain(..));
    }
}

pub(super) fn field_merge_key(field: &FieldMetadata) -> (&str, &BTreeSet<usize>) {
    (&field.path, &field.path_explicit_array_segments)
}

fn normalize_alias_explicit_array_segments<'a>(
    explicit: BTreeMap<String, BTreeSet<usize>>,
    aliases: impl Iterator<Item = &'a str>,
) -> BTreeMap<String, BTreeSet<usize>> {
    let mut normalized = BTreeMap::new();
    for alias in aliases {
        let (normalized_alias, parsed_explicit_array_segments) =
            normalize_metadata_path_with_explicit_arrays(alias);
        if !parsed_explicit_array_segments.is_empty() {
            normalized.insert(normalized_alias.clone(), parsed_explicit_array_segments);
        }
        if let Some(explicit_array_segments) = explicit.get(alias) {
            normalized.insert(normalized_alias, explicit_array_segments.clone());
        }
    }
    normalized
}
