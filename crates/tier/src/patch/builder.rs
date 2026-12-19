use std::collections::BTreeSet;

use serde::Serialize;
use serde_json::{Map, Value};

use crate::loader::{ensure_path_safe_keys, invalid_concrete_path_segment};
use crate::metadata::{AliasContext, AliasOverrideSpec, resolve_aliases};
use crate::path::{
    UnknownNumeric, insert_resolved_value, join_path, normalize_external_path_with_explicit_arrays,
    path_prefixes, resolve_write_path,
};
use crate::{ConfigError, ConfigMetadata, Layer, SourceKind, SourceTrace, TierPatch};

use super::write::claim_patch_path;

/// Hidden helper used by the `TierPatch` derive macro.
#[doc(hidden)]
pub struct PatchLayerBuilder {
    layer: Layer,
    shape: Option<Value>,
    claimed_paths: BTreeSet<String>,
    writes: Vec<PatchWrite>,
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

    /// Creates a builder from an explicit source trace and an existing shape.
    #[must_use]
    pub fn from_trace_with_shape(trace: SourceTrace, shape: Value) -> Self {
        Self {
            layer: Layer::empty(trace),
            shape: Some(shape),
            claimed_paths: BTreeSet::new(),
            writes: Vec::new(),
        }
    }

    /// Finalizes the builder into a [`Layer`].
    #[must_use]
    pub fn finish(self) -> Layer {
        self.layer
    }
}

pub(crate) struct DeferredPatchLayer {
    trace: SourceTrace,
    writes: Vec<PatchWrite>,
}

impl DeferredPatchLayer {
    pub(crate) fn capture(
        trace: SourceTrace,
        patch: &impl TierPatch,
    ) -> Result<Option<Self>, ConfigError> {
        let mut builder = PatchLayerBuilder {
            layer: Layer::empty(trace),
            shape: None,
            claimed_paths: BTreeSet::new(),
            writes: Vec::new(),
        };
        patch.write_layer(&mut builder, "")?;
        Ok((!builder.writes.is_empty()).then_some(Self {
            trace: builder.layer.trace,
            writes: builder.writes,
        }))
    }

    pub(crate) fn into_layer(
        self,
        shape: &Value,
        metadata: &ConfigMetadata,
    ) -> Result<Layer, ConfigError> {
        let aliases = metadata.alias_override_specs()?;
        let mut layer = Layer::empty(self.trace);
        let mut claimed = BTreeSet::new();
        for write in self.writes {
            write.apply(&mut layer, &mut claimed, shape, &aliases)?;
        }
        Ok(layer)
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
        let (path, explicit) =
            normalize_external_path_with_explicit_arrays(path).map_err(&invalid_path)?;
        if path.is_empty() {
            return Err(invalid_path(
                "configuration path cannot be empty".to_owned(),
            ));
        }
        if let Some((_, message)) = invalid_concrete_path_segment(&path) {
            return Err(invalid_path(message));
        }
        ensure_path_safe_keys(&value, &path)?;
        let write = PatchWrite {
            path,
            explicit,
            value,
        };
        if let Some(shape) = &self.shape {
            write.apply(&mut self.layer, &mut self.claimed_paths, shape, &[])
        } else {
            claim_patch_path(&self.layer.trace.name, &write.path, &mut self.claimed_paths)?;
            self.writes.push(write);
            Ok(())
        }
    }
}

struct PatchWrite {
    path: String,
    explicit: BTreeSet<usize>,
    value: Value,
}

impl PatchWrite {
    fn apply(
        self,
        layer: &mut Layer,
        claimed: &mut BTreeSet<String>,
        shape: &Value,
        aliases: &[AliasOverrideSpec],
    ) -> Result<(), ConfigError> {
        let Self {
            mut path,
            mut explicit,
            value,
        } = self;
        // A parent alias can expose a different container or a fixed array index.
        if !aliases.is_empty() {
            (path, explicit) =
                resolve_aliases(&path, &explicit, aliases, AliasContext::Lookup(shape));
        }
        let invalid_path = |message| ConfigError::InvalidPatch {
            name: layer.trace.name.clone(),
            path: path.clone(),
            message,
        };
        let (canonical, arrays) = resolve_write_path(
            Some(&layer.value),
            Some(shape),
            &path,
            &explicit,
            UnknownNumeric::Key,
        )
        .map_err(&invalid_path)?;
        claim_patch_path(&layer.trace.name, &canonical, claimed)?;
        let direct_array = value.is_array();
        insert_resolved_value(&mut layer.value, &canonical, &arrays, value)
            .map_err(invalid_path)?;
        if direct_array {
            layer.direct_array_paths.insert(canonical.clone());
        }
        layer.record_array_containers(&canonical, &arrays);
        for prefix in path_prefixes(&canonical) {
            layer
                .entries
                .entry(prefix.to_owned())
                .or_insert_with(|| layer.trace.clone());
        }
        Ok(())
    }
}
