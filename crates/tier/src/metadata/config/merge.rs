use std::collections::BTreeMap;

use crate::metadata::paths::render_metadata_path;

use super::super::{ConfigMetadata, FieldMetadata, MergeStrategy};
use super::normalize::field_merge_key;

impl ConfigMetadata {
    /// Merges enum variant metadata while preserving every variant's restrictions.
    #[doc(hidden)]
    pub fn extend_enum_variant(&mut self, mut variant: Self) {
        for field in &mut variant.fields {
            let Ok(index) = self.fields.binary_search_by(|existing| {
                field_merge_key(existing).cmp(&field_merge_key(field))
            }) else {
                continue;
            };
            let existing = &self.fields[index];
            if let (Some(existing), Some(incoming)) =
                (&existing.allowed_sources, &mut field.allowed_sources)
            {
                incoming.retain(|kind| existing.contains(kind));
            }
            if let (Some(existing), Some(incoming)) =
                (&existing.denied_sources, &mut field.denied_sources)
            {
                incoming.extend(existing.iter().copied());
            }
        }
        self.extend(variant);
    }

    /// Preserves restrictions on serde inputs whose metadata rewrites were discarded.
    #[doc(hidden)]
    pub fn extend_security_metadata(&mut self, metadata: Self, only_aliases: &[&str]) {
        let mut security_fields = Vec::new();
        for (path, field) in metadata.fields_by_path() {
            if !field.secret && field.allowed_sources.is_none() && field.denied_sources.is_none() {
                continue;
            }
            for path in std::iter::once(path).chain(field.aliases.iter().cloned()) {
                if !only_aliases.is_empty()
                    && !only_aliases.iter().any(|alias| {
                        path == *alias
                            || path
                                .strip_prefix(alias)
                                .is_some_and(|suffix| suffix.starts_with('.'))
                    })
                {
                    continue;
                }
                let mut security = FieldMetadata::new(path);
                security.secret = field.secret;
                security.allowed_sources = field.allowed_sources.clone();
                security.denied_sources = field.denied_sources.clone();
                security_fields.push(security);
            }
        }
        if !security_fields.is_empty() {
            self.extend_fields(security_fields);
        }
    }

    /// Returns explicitly declared field merge strategies keyed by normalized path.
    #[must_use]
    pub fn merge_strategies(&self) -> BTreeMap<String, MergeStrategy> {
        self.fields
            .iter()
            .filter(|field| field.merge_explicit)
            .map(|field| {
                (
                    render_metadata_path(&field.path, &field.path_explicit_array_segments),
                    field.merge,
                )
            })
            .collect()
    }

    /// Resolves the effective merge strategy for a concrete configuration path.
    #[must_use]
    pub fn merge_strategy_for(&self, path: &str) -> Option<MergeStrategy> {
        let path = crate::path::normalize_external_path(path).ok()?;
        self.merge_strategy_at(&path, &|_| false)
    }

    pub(crate) fn merge_strategy_at(
        &self,
        path: &str,
        is_array: &dyn Fn(&str) -> bool,
    ) -> Option<MergeStrategy> {
        let mut fields = self.matching_fields_for_path(path, is_array).into_iter();
        let mut strategy = fields.next()?.merge;
        for field in fields {
            if field.merge_explicit {
                strategy = field.merge;
            }
        }
        Some(strategy)
    }
}
