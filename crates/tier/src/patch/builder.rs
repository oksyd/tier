use std::collections::{BTreeMap, BTreeSet};

use serde::Serialize;
use serde_json::{Map, Value};

use crate::loader::{record_direct_array_state, record_indexed_array_state};
use crate::path::join_path;
use crate::{ConfigError, Layer, SourceKind, SourceTrace};

use super::path::{canonicalize_patch_path, parse_patch_path, patch_indexed_array_container_paths};
use super::write::{claim_patch_path, insert_patch_value};

/// Hidden helper used by the `TierPatch` derive macro.
#[doc(hidden)]
pub struct PatchLayerBuilder {
    layer: Layer,
    shape: Value,
    claimed_paths: BTreeSet<String>,
    current_array_lengths: BTreeMap<String, usize>,
    deferred_writes: Option<Vec<(String, Value)>>,
}

impl PatchLayerBuilder {
    /// Creates a builder for a synthetic patch layer.
    #[must_use]
    pub fn new(kind: SourceKind, name: impl Into<String>) -> Self {
        Self::from_trace(SourceTrace {
            kind,
            name: name.into(),
            location: None,
        })
    }

    /// Creates a builder from an explicit source trace.
    #[must_use]
    pub fn from_trace(trace: SourceTrace) -> Self {
        Self::from_trace_with_shape(trace, Value::Object(Map::new()))
    }

    #[must_use]
    pub(crate) fn from_trace_deferred(trace: SourceTrace) -> Self {
        let mut builder = Self::from_trace(trace);
        builder.deferred_writes = Some(Vec::new());
        builder
    }

    /// Creates a builder from an explicit source trace and an existing shape.
    #[must_use]
    pub fn from_trace_with_shape(trace: SourceTrace, shape: Value) -> Self {
        Self {
            layer: Layer::empty(trace),
            shape,
            claimed_paths: BTreeSet::new(),
            current_array_lengths: BTreeMap::new(),
            deferred_writes: None,
        }
    }

    /// Finalizes the builder into a [`Layer`].
    #[must_use]
    pub fn finish(self) -> Layer {
        self.layer
    }

    pub(crate) fn finish_deferred(self) -> DeferredPatchLayer {
        DeferredPatchLayer {
            trace: self.layer.trace,
            writes: self.deferred_writes.unwrap_or_default(),
        }
    }
}

pub(crate) struct DeferredPatchLayer {
    trace: SourceTrace,
    writes: Vec<(String, Value)>,
}

impl DeferredPatchLayer {
    pub(crate) fn into_layer_with_shape(self, shape: Value) -> Result<Layer, ConfigError> {
        let mut builder = PatchLayerBuilder::from_trace_with_shape(self.trace, shape);
        for (path, value) in self.writes {
            builder.insert_value(&path, value)?;
        }
        Ok(builder.finish())
    }

    pub(crate) fn is_empty(&self) -> bool {
        self.writes.is_empty()
    }
}

/// Hidden helper used by the `TierPatch` derive macro.
#[doc(hidden)]
#[must_use]
pub fn join_patch_prefix(prefix: &str, path: impl AsRef<str>) -> String {
    let path = path.as_ref();
    if path.is_empty() {
        prefix.to_owned()
    } else {
        join_path(prefix, path)
    }
}

impl PatchLayerBuilder {
    /// Inserts a serializable leaf override.
    pub fn insert_serialized<T>(&mut self, path: &str, value: &T) -> Result<(), ConfigError>
    where
        T: Serialize,
    {
        let value = serde_json::to_value(value)?;
        self.insert_value(path, value)
    }

    /// Inserts a pre-built JSON value override.
    pub fn insert_value(&mut self, path: &str, value: Value) -> Result<(), ConfigError> {
        let invalid_path = |message| ConfigError::InvalidPatch {
            name: self.layer.trace.name.clone(),
            path: path.to_owned(),
            message,
        };
        let (mut segments, explicit) = parse_patch_path(path).map_err(&invalid_path)?;
        if let Some(writes) = &mut self.deferred_writes {
            // The base may come from files or earlier overrides. Resolve
            // object keys and array indices only when that base is available.
            claim_patch_path(
                &self.layer.trace.name,
                &segments.join("."),
                &mut self.claimed_paths,
            )?;
            writes.push((path.to_owned(), value));
            return Ok(());
        }
        let arrays =
            canonicalize_patch_path(&self.shape, &self.layer.value, &mut segments, &explicit)
                .map_err(&invalid_path)?;
        let canonical = segments.join(".");
        claim_patch_path(&self.layer.trace.name, &canonical, &mut self.claimed_paths)?;
        let containers = patch_indexed_array_container_paths(&segments, &arrays);
        record_indexed_array_state(
            &mut self.current_array_lengths,
            &mut self.layer.indexed_array_base_lengths,
            &canonical,
            &containers,
        );
        if value.is_array() {
            record_direct_array_state(
                &mut self.current_array_lengths,
                &mut self.layer.indexed_array_base_lengths,
                &canonical,
                &value,
            );
            self.layer.direct_array_paths.insert(canonical.clone());
        }
        insert_patch_value(&mut self.layer.value, &segments, &arrays, 0, value)
            .map_err(invalid_path)?;
        self.layer.indexed_array_paths.extend(containers);
        self.record_entry_prefixes(&segments, &canonical);
        Ok(())
    }

    fn record_entry_prefixes(&mut self, segments: &[String], canonical_path: &str) {
        self.layer
            .entries
            .insert(canonical_path.to_owned(), self.layer.trace.clone());
        let mut prefix = String::new();
        for segment in segments {
            if !prefix.is_empty() {
                prefix.push('.');
            }
            prefix.push_str(segment);
            self.layer
                .entries
                .entry(prefix.clone())
                .or_insert_with(|| self.layer.trace.clone());
        }
    }
}
