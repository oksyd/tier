use std::collections::{BTreeMap, BTreeSet};
use std::fmt::{self, Debug, Formatter};

use serde::Serialize;
use serde_json::{Map, Value};

use crate::TierPatch;
use crate::error::ConfigError;
use crate::patch::DeferredPatchLayer;
use crate::path::{collect_paths, get_value_at_path, join_path, path_is_at_or_below};

use super::canonical::runtime_array_segments_for_path;
use super::merge::ensure_root_object;
use super::path::{ensure_path_safe_keys, record_direct_array_state, record_indexed_array_state};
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
    pub(crate) indexed_array_base_lengths: BTreeMap<String, usize>,
    pub(crate) direct_array_paths: BTreeSet<String>,
}

impl Debug for Layer {
    fn fmt(&self, formatter: &mut Formatter<'_>) -> fmt::Result {
        formatter
            .debug_struct("Layer")
            .field("trace", &self.trace)
            .field("entry_count", &self.entries.len())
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
            indexed_array_base_lengths: BTreeMap::new(),
            direct_array_paths: BTreeSet::new(),
        }
    }

    /// Creates a custom layer from a serializable value.
    pub fn custom<T>(name: impl Into<String>, value: T) -> Result<Self, ConfigError>
    where
        T: Serialize,
    {
        Self::from_serializable(SourceTrace::new(SourceKind::Custom, name), value)
    }

    pub(super) fn from_serializable<T>(trace: SourceTrace, value: T) -> Result<Self, ConfigError>
    where
        T: Serialize,
    {
        let value = serde_json::to_value(value)?;
        Self::from_value(trace, value)
    }

    pub(super) fn from_value(trace: SourceTrace, value: Value) -> Result<Self, ConfigError> {
        ensure_root_object(&value)?;
        ensure_path_safe_keys(&value, "")?;

        let mut paths = Vec::new();
        collect_paths(&value, "", &mut paths);
        let entries = paths
            .into_iter()
            .map(|path| (path, trace.clone()))
            .collect::<BTreeMap<_, _>>();

        Ok(Self {
            trace,
            value,
            entries,
            coercible_string_paths: BTreeSet::new(),
            indexed_array_paths: BTreeSet::new(),
            indexed_array_base_lengths: BTreeMap::new(),
            direct_array_paths: BTreeSet::new(),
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
    pub(super) current_array_lengths: BTreeMap<String, usize>,
    pub(super) claimed_paths: BTreeMap<String, String>,
}

impl OverrideLayer {
    pub(super) fn new(kind: SourceKind, name: &str) -> Self {
        Self {
            layer: Layer::empty(SourceTrace::new(kind, name)),
            current_array_lengths: BTreeMap::new(),
            claimed_paths: BTreeMap::new(),
        }
    }

    pub(super) fn record_override(
        &mut self,
        path: &str,
        source: &str,
        string_suffixes: BTreeSet<String>,
    ) {
        let segments: Vec<_> = path.split('.').collect();
        let containers = runtime_array_segments_for_path(&self.layer.value, path)
            .into_iter()
            .map(|index| segments[..index].join("."))
            .collect();
        record_indexed_array_state(
            &mut self.current_array_lengths,
            &mut self.layer.indexed_array_base_lengths,
            path,
            &containers,
        );
        self.layer.indexed_array_paths.extend(containers);
        if let Some(array) = get_value_at_path(&self.layer.value, path).filter(|v| v.is_array()) {
            record_direct_array_state(
                &mut self.current_array_lengths,
                &mut self.layer.indexed_array_base_lengths,
                path,
                array,
            );
            if self.layer.trace.kind == SourceKind::Arguments {
                // A whole-array write supersedes earlier indexed writes in the same argv.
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
                let mut paths = Vec::new();
                collect_paths(array, path, &mut paths);
                let trace = SourceTrace::new(SourceKind::Arguments, source);
                self.layer
                    .entries
                    .extend(paths.into_iter().map(|path| (path, trace.clone())));
            }
            self.layer.direct_array_paths.insert(path.to_owned());
        }
        if self.layer.trace.kind == SourceKind::Arguments {
            self.layer
                .coercible_string_paths
                .retain(|old| !path_is_at_or_below(old, path));
        }
        self.layer
            .coercible_string_paths
            .extend(string_suffixes.into_iter().map(|suffix| {
                if suffix.is_empty() {
                    path.to_owned()
                } else {
                    join_path(path, &suffix)
                }
            }));
        record_layer_entry_traces(
            &mut self.layer.entries,
            self.layer.trace.kind,
            &self.layer.trace.name,
            source,
            path,
            &segments,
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
