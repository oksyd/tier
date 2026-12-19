use std::collections::{BTreeMap, BTreeSet};

use serde_json::Value;

use crate::path::{get_value_at_path_mut, path_prefixes};

use super::super::Layer;

/// Bookkeeping produced by the same traversal that merges the values.
#[derive(Default)]
pub(in crate::loader) struct MergeEffects {
    pub(super) replaced_paths: BTreeSet<String>,
    pub(super) append_offsets: BTreeMap<String, usize>,
}

impl MergeEffects {
    /// Move writes to their merged indices before recording source history.
    pub(in crate::loader) fn align_layer(
        &self,
        layer: &mut Layer,
        coercions: &mut BTreeSet<String>,
    ) {
        if self.replaced_paths.contains("") {
            coercions.clear();
        } else if !self.replaced_paths.is_empty() {
            coercions.retain(|path| {
                !path_prefixes(path).any(|prefix| self.replaced_paths.contains(prefix))
            });
        }
        let writes = std::mem::take(&mut layer.coercible_string_paths);
        if self.append_offsets.is_empty() {
            coercions.extend(writes);
            return;
        }
        coercions.extend(writes.into_iter().map(|path| self.destination_path(path)));
        // Leading nulls preserve destination indices without recording
        // contributions for elements supplied by previous layers.
        for (path, &offset) in &self.append_offsets {
            if let Some(Value::Array(items)) = get_value_at_path_mut(&mut layer.value, path) {
                items.resize(items.len() + offset, Value::Null);
                items.rotate_right(offset);
            }
        }
        layer.entries = std::mem::take(&mut layer.entries)
            .into_iter()
            .map(|(path, trace)| (self.destination_path(path), trace))
            .collect();
    }

    fn destination_path(&self, mut path: String) -> String {
        // An append consumes the whole subtree. Only one prefix can shift.
        for (end, _) in path.match_indices('.') {
            if let Some(offset) = self.append_offsets.get(&path[..end]) {
                let start = end + 1;
                let tail = &path[start..];
                let segment = tail.split_once('.').map_or(tail, |(index, _)| index);
                if let Ok(index) = segment.parse::<usize>() {
                    path.replace_range(start..start + segment.len(), &(offset + index).to_string());
                }
                break;
            }
        }
        path
    }
}
