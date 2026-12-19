use std::collections::BTreeSet;

use super::super::{ConfigMetadata, FieldMetadata};

impl ConfigMetadata {
    pub(super) fn normalize_fields(&mut self) {
        // Constructors and path mappings already carry the parsed bracket positions.
        for field in &mut self.fields {
            field.aliases.retain(|alias| alias != &field.path);
            field.alias_explicit_array_segments.remove(&field.path);
            field.aliases.sort();
            field.aliases.dedup();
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
    }
}

pub(super) fn field_merge_key(field: &FieldMetadata) -> (&str, &BTreeSet<usize>) {
    (&field.path, &field.path_explicit_array_segments)
}
