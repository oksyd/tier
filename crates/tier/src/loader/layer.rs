use std::collections::{BTreeMap, BTreeSet};
use std::fmt::{self, Debug, Formatter};

use serde::Serialize;
use serde_json::{Map, Value};

use crate::TierPatch;
use crate::error::ConfigError;
use crate::patch::DeferredPatchLayer;
use crate::path::{get_value_at_path, join_path, path_is_at_or_below, path_prefixes, visit_paths};

use super::merge::ensure_root_object;
use super::path::ensure_path_safe_keys;
use super::trace::record_layer_entry_traces;
use super::{SourceKind, SourceTrace};

mod entries;

#[derive(Clone)]
/// Custom serializable configuration layer.
pub struct Layer {
    pub(crate) trace: SourceTrace,
    pub(crate) value: Value,
    pub(crate) entries: BTreeMap<String, SourceTrace>,
    pub(crate) coercible_string_paths: BTreeSet<String>,
    pub(crate) indexed_array_paths: BTreeSet<String>,
    pub(crate) direct_array_paths: BTreeSet<String>,
}

impl Debug for Layer {
    fn fmt(&self, formatter: &mut Formatter<'_>) -> fmt::Result {
        formatter
            .debug_struct("Layer")
            .field("trace", &self.trace)
            .finish_non_exhaustive()
    }
}

impl Layer {
    pub(crate) fn empty(trace: SourceTrace) -> Self {
        Self {
            trace,
            value: Value::Object(Map::new()),
            entries: BTreeMap::new(),
            coercible_string_paths: BTreeSet::new(),
            indexed_array_paths: BTreeSet::new(),
            direct_array_paths: BTreeSet::new(),
        }
    }

    pub(crate) fn record_array_containers(&mut self, path: &str, arrays: &BTreeSet<usize>) {
        for (depth, prefix) in path_prefixes(path).enumerate() {
            if arrays.contains(&(depth + 1)) {
                self.indexed_array_paths.insert(prefix.to_owned());
            }
        }
    }

    /// Creates a custom layer from a serializable value.
    pub fn custom<T>(name: impl Into<String>, value: T) -> Result<Self, ConfigError>
    where
        T: Serialize,
    {
        Self::from_value(
            SourceTrace::new(SourceKind::Custom, name),
            serde_json::to_value(value)?,
        )
    }

    pub(super) fn from_value(trace: SourceTrace, value: Value) -> Result<Self, ConfigError> {
        ensure_root_object(&value)?;
        ensure_path_safe_keys(&value, "")?;

        // Uniform layers inherit their source when traces are expanded after alias resolution.
        Ok(Self {
            value,
            ..Self::empty(trace)
        })
    }

    /// Creates a custom configuration layer from a typed sparse patch.
    ///
    /// This is the typed alternative to manually building a [`Layer`] from a
    /// serializable shadow struct.
    ///
    /// # Examples
    ///
    /// ```no_run
    /// # #[cfg(feature = "derive")] {
    /// # fn main() -> Result<(), tier::ConfigError> {
    /// use tier::{Layer, TierPatch};
    ///
    /// #[derive(Debug, TierPatch, Default)]
    /// struct CliPatch {
    ///     port: Option<u16>,
    /// }
    ///
    /// let _layer = Layer::from_patch("typed-cli", &CliPatch { port: Some(7000) })?;
    /// # Ok(())
    /// # }
    /// # }
    /// ```
    pub fn from_patch<P>(name: impl Into<String>, patch: &P) -> Result<Self, ConfigError>
    where
        P: TierPatch,
    {
        Self::from_patch_with_trace(
            SourceTrace {
                kind: SourceKind::Custom,
                name: name.into(),
                location: None,
            },
            patch,
        )
    }

    pub(crate) fn from_patch_with_trace<P>(
        trace: SourceTrace,
        patch: &P,
    ) -> Result<Self, ConfigError>
    where
        P: TierPatch,
    {
        let mut builder = crate::patch::PatchLayerBuilder::from_trace(trace);
        patch.write_layer(&mut builder, "")?;
        Ok(builder.finish())
    }
}

pub(super) struct OverrideLayer {
    pub(super) layer: Layer,
    pub(super) claimed_paths: BTreeMap<String, String>,
}

// Indexed layers contain placeholders. A missing entry is distinct from a
// supplied null during alias resolution, merging and source attribution.
pub(super) fn array_writes<'a>(
    layer: Option<&'a Layer>,
    path: &'a str,
    values: &'a [Value],
) -> impl Iterator<Item = (usize, String, &'a Value)> {
    let sparse = layer.filter(|layer| layer.is_indexed_patch(path));
    values.iter().enumerate().filter_map(move |(index, value)| {
        let child = join_path(path, &index.to_string());
        sparse
            .is_none_or(|layer| layer.entries.contains_key(&child))
            .then_some((index, child, value))
    })
}

// Override paths are nonempty and canonical. Ancestors are exact keys and
// descendants form a contiguous range starting with the separator.
pub(super) fn overlapping_claims<'a>(
    claims: &'a BTreeMap<String, String>,
    path: &'a str,
) -> impl Iterator<Item = (&'a String, &'a String)> {
    let ancestors = path_prefixes(path).filter_map(|prefix| claims.get_key_value(prefix));
    let descendants = claims
        .range(format!("{path}.")..)
        .take_while(move |(key, _)| path_is_at_or_below(key, path));
    ancestors.chain(descendants)
}

impl OverrideLayer {
    pub(super) fn new(kind: SourceKind, name: &str) -> Self {
        Self {
            layer: Layer::empty(SourceTrace::new(kind, name)),
            claimed_paths: BTreeMap::new(),
        }
    }

    pub(super) fn record_override(
        &mut self,
        path: &str,
        arrays: &BTreeSet<usize>,
        source: &str,
        coerce_strings: bool,
    ) {
        self.layer.record_array_containers(path, arrays);
        let written = get_value_at_path(&self.layer.value, path);
        if coerce_strings && let Some(value) = written {
            visit_paths(value, path, &mut |key, child| {
                if child.is_string() {
                    self.layer.coercible_string_paths.insert(key.to_owned());
                }
            });
        }
        if let Some(array) = written.filter(|v| v.is_array()) {
            if self.layer.trace.kind == SourceKind::Arguments {
                // A whole-array write supersedes earlier indexed writes in the same argv.
                self.layer
                    .coercible_string_paths
                    .retain(|old| !path_is_at_or_below(old, path));
                self.layer
                    .entries
                    .retain(|old, _| !path_is_at_or_below(old, path));
                self.layer
                    .indexed_array_paths
                    .retain(|old| !path_is_at_or_below(old, path));
                self.layer
                    .direct_array_paths
                    .retain(|old| !path_is_at_or_below(old, path));
                // Later child overrides can give the parent an aggregate trace.
                // Keep the source of each element supplied by this assignment.
                let trace = SourceTrace::new(SourceKind::Arguments, source);
                visit_paths(array, path, &mut |path, _| {
                    self.layer.entries.insert(path.to_owned(), trace.clone());
                });
            }
            self.layer.direct_array_paths.insert(path.to_owned());
        }
        record_layer_entry_traces(
            &mut self.layer.entries,
            self.layer.trace.kind,
            &self.layer.trace.name,
            source,
            path,
        );
    }

    pub(super) fn into_layer(self) -> Option<Layer> {
        (!self.layer.entries.is_empty()).then_some(self.layer)
    }
}

pub(super) enum PendingCustomLayer {
    Immediate(Layer),
    DeferredPatch(DeferredPatchLayer),
}

#[cfg(test)]
mod tests {
    use std::collections::BTreeMap;

    use super::overlapping_claims;
    use crate::path::concrete_paths_overlap;

    #[test]
    fn ordered_claims_match_only_whole_segments_in_both_directions() {
        let claims: BTreeMap<_, _> = [
            "db-a",
            "db.0",
            "db.0.host",
            "db.00",
            "db.1",
            "db/replica",
            "db_host",
            "database",
            "服务.端口",
        ]
        .into_iter()
        .map(|path| (path.to_owned(), String::new()))
        .collect();
        for path in [
            "db",
            "db.0",
            "db.0.host.key",
            "db.2",
            "db.host",
            "db_",
            "服务",
        ] {
            assert!(
                overlapping_claims(&claims, path).eq(claims
                    .iter()
                    .filter(|(key, _)| { concrete_paths_overlap(key, path) })),
                "{path}"
            );
        }
    }
}
