use std::collections::{BTreeMap, BTreeSet};

use super::super::{ConfigMetadata, FieldMetadata, MetadataMatchScore, ValidationCheckSpec};
use crate::metadata::paths::{metadata_match_score, render_metadata_path};
use crate::path::normalize_external_path_with_explicit_arrays;

impl ConfigMetadata {
    /// Returns all merged field metadata entries.
    #[must_use]
    pub fn fields(&self) -> &[FieldMetadata] {
        &self.fields
    }

    /// Iterates over normalized cross-field validation checks.
    ///
    /// Checks are rendered lazily from the stored path specifications, preserving
    /// explicit array syntax without keeping a second copy of every check.
    pub fn checks(
        &self,
    ) -> impl ExactSizeIterator<Item = super::super::ValidationCheck> + DoubleEndedIterator + Clone + '_
    {
        self.check_specs.iter().map(ValidationCheckSpec::to_public)
    }

    pub(crate) fn check_specs(&self) -> &[ValidationCheckSpec] {
        &self.check_specs
    }

    /// Returns the metadata entry for a normalized configuration path or alias.
    #[must_use]
    pub fn field(&self, path: &str) -> Option<&FieldMetadata> {
        let (normalized, explicit_array_segments) =
            normalize_external_path_with_explicit_arrays(path).ok()?;
        let score = |candidate: &str, indices: &BTreeSet<usize>| {
            let score = metadata_match_score(&normalized, candidate, &|_| false)?;
            let different = explicit_array_segments.symmetric_difference(indices);
            compatible_array_intent(&normalized, candidate, different).then_some(score)
        };
        // Preserve the first declaration on equal scores.
        self.fields
            .iter()
            .rev()
            .filter_map(|field| field_match_score(field, &score).map(|score| (score, field)))
            .max_by(|a, b| a.0.cmp(&b.0))
            .map(|(_, field)| field)
    }

    pub(crate) fn matching_fields_for_path(
        &self,
        path: &str,
        is_array: &dyn Fn(&str) -> bool,
    ) -> Vec<&FieldMetadata> {
        self.matching_fields_by(|candidate, _| metadata_match_score(path, candidate, is_array))
    }

    #[cfg(feature = "schema")]
    pub(crate) fn matching_fields_for_path_with_intent(
        &self,
        path: &str,
        explicit_array_segments: &BTreeSet<usize>,
    ) -> Vec<&FieldMetadata> {
        let Ok((normalized, mut explicit)) = normalize_external_path_with_explicit_arrays(path)
        else {
            return Vec::new();
        };
        explicit.extend(explicit_array_segments);
        self.matching_fields_by(|candidate, indices| {
            let score = metadata_match_score(&normalized, candidate, &|_| false)?;
            compatible_array_intent(&normalized, candidate, indices.difference(&explicit))
                .then_some(score)
        })
    }

    fn matching_fields_by(
        &self,
        score: impl Fn(&str, &BTreeSet<usize>) -> Option<MetadataMatchScore>,
    ) -> Vec<&FieldMetadata> {
        let mut matches = self
            .fields
            .iter()
            .filter_map(|field| field_match_score(field, &score).map(|score| (score, field)))
            .collect::<Vec<_>>();
        matches.sort_by(|left, right| {
            left.0
                .cmp(&right.0)
                .then_with(|| left.1.path.cmp(&right.1.path))
        });
        matches.into_iter().map(|(_, field)| field).collect()
    }

    pub(crate) fn has_source_policies(&self) -> bool {
        self.fields
            .iter()
            .any(|field| field.allowed_sources.is_some() || field.denied_sources.is_some())
    }

    // Unset properties inherit from a less specific field. Skip them before
    // scoring and break ties in the same order as matching_fields_by.
    pub(crate) fn property_at<'a, T>(
        &'a self,
        path: &str,
        is_array: &dyn Fn(&str) -> bool,
        property: impl Fn(&'a FieldMetadata) -> Option<T>,
    ) -> Option<T> {
        self.matching_properties(path, is_array, property)
            .max_by(|a, b| a.0.cmp(&b.0))
            .map(|(_, value)| value)
    }

    pub(crate) fn matching_properties<'a, T>(
        &'a self,
        path: &str,
        is_array: &dyn Fn(&str) -> bool,
        property: impl Fn(&'a FieldMetadata) -> Option<T>,
    ) -> impl Iterator<Item = ((MetadataMatchScore, &'a str), T)> {
        self.fields.iter().filter_map(move |field| {
            let value = property(field)?;
            let score = field_match_score(field, &|candidate, _| {
                metadata_match_score(path, candidate, is_array)
            })?;
            Some(((score, field.path()), value))
        })
    }

    #[cfg(feature = "schema")]
    pub(crate) fn effective_field_for_path_with_intent(
        &self,
        path: &str,
        explicit_array_segments: &BTreeSet<usize>,
    ) -> Option<FieldMetadata> {
        let mut fields = self
            .matching_fields_for_path_with_intent(path, explicit_array_segments)
            .into_iter();
        Some(fields.next()?.with_overrides(fields).into_owned())
    }

    /// Returns borrowed metadata entries keyed by normalized path.
    #[must_use]
    pub fn fields_by_path(&self) -> BTreeMap<String, &FieldMetadata> {
        self.fields
            .iter()
            .map(|field| {
                (
                    render_metadata_path(&field.path, &field.path_explicit_array_segments),
                    field,
                )
            })
            .collect()
    }

    /// Returns all normalized secret paths.
    #[must_use]
    pub fn secret_paths(&self) -> Vec<String> {
        self.fields
            .iter()
            .filter(|field| field.secret)
            .map(|field| render_metadata_path(&field.path, &field.path_explicit_array_segments))
            .collect()
    }
}

fn field_match_score(
    field: &FieldMetadata,
    score: &impl Fn(&str, &BTreeSet<usize>) -> Option<MetadataMatchScore>,
) -> Option<MetadataMatchScore> {
    let empty = BTreeSet::new();
    let primary = score(&field.path, &field.path_explicit_array_segments);
    let aliases = field.aliases.iter().filter_map(|alias| {
        score(
            alias,
            field
                .alias_explicit_array_segments
                .get(alias)
                .unwrap_or(&empty),
        )
    });
    primary.into_iter().chain(aliases).max()
}

fn compatible_array_intent<'a>(
    path: &str,
    candidate: &str,
    mut different: impl Iterator<Item = &'a usize>,
) -> bool {
    different.all(|index| {
        path.split('.').nth(*index) == Some("*") || candidate.split('.').nth(*index) == Some("*")
    })
}
