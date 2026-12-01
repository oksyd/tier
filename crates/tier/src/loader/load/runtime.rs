use std::collections::BTreeSet;

use serde_json::Value;

use crate::error::ConfigError;
use crate::metadata::ConfigMetadata;
use crate::report::ConfigReport;

use crate::loader::canonical::{
    canonicalize_metadata_against_value, canonicalize_secret_path_against_value,
};
use crate::loader::indexed_array::validate_indexed_array_paths;
use crate::loader::merge::{MergeEffects, ensure_root_object, merge_layer};
use crate::loader::path::ensure_path_safe_keys;
use crate::loader::policy::enforce_source_policies;
use crate::loader::secret_path::SecretPathSpec;
use crate::loader::trace::{record_deprecation_warnings, record_diff_steps, record_layer_steps};
use crate::loader::{Layer, NamedNormalizer, SourceKind, SourceTrace};

pub(super) struct MergedLayers {
    pub(super) merged: Value,
    pub(super) string_coercion_paths: BTreeSet<String>,
}

pub(super) fn merge_layers_into_report(
    layers: Vec<Layer>,
    defaults_value: Value,
    metadata: &ConfigMetadata,
    report: &mut ConfigReport,
) -> Result<MergedLayers, ConfigError> {
    let mut merged = defaults_value;
    ensure_root_object(&merged)?;

    let mut string_coercion_paths = BTreeSet::new();
    for mut layer in layers {
        validate_indexed_array_paths(&merged, &layer)?;
        layer.expand_entry_traces();
        let effects = if matches!(layer.trace.kind, SourceKind::Default) {
            MergeEffects::default()
        } else {
            merge_layer(&mut merged, &layer, metadata)?
        };
        effects.update_coercion_paths(&mut string_coercion_paths, &layer);
        effects.align_trace_layer(&mut layer);
        enforce_source_policies(&layer, &effects, metadata)?;
        record_deprecation_warnings(report, &layer, metadata);
        report.record_source(layer.trace.clone());
        record_layer_steps(report, &layer);
    }

    Ok(MergedLayers {
        merged,
        string_coercion_paths,
    })
}

pub(super) fn run_normalizers(
    normalizers: Vec<NamedNormalizer>,
    config: &mut Value,
    metadata: &mut ConfigMetadata,
    pending_secret_paths: &BTreeSet<SecretPathSpec>,
    string_coercion_paths: &mut BTreeSet<String>,
    report: &mut ConfigReport,
) -> Result<(), ConfigError> {
    if normalizers.is_empty() {
        return Ok(());
    }
    for normalizer in normalizers {
        let before = config.clone();
        (normalizer.run)(config).map_err(|message| ConfigError::Normalize {
            name: normalizer.name.clone(),
            message,
        })?;
        string_coercion_paths.retain(|path| {
            crate::path::get_value_at_path(&before, path)
                == crate::path::get_value_at_path(config, path)
        });
        ensure_root_object(config)?;
        ensure_path_safe_keys(config, "")?;

        *metadata = canonicalize_metadata_against_value(std::mem::take(metadata), config)?;
        report.extend_secret_paths(pending_secret_paths.iter().filter_map(|spec| {
            // Registrations were validated against the input layers. A normalizer
            // may change a container's shape, making an old secret path inapplicable
            // to the new value; retain that path to protect historical traces.
            canonicalize_secret_path_against_value(spec, config, metadata).ok()
        }));

        let trace = SourceTrace::new(SourceKind::Normalization, normalizer.name.clone());
        report.record_source(trace.clone());
        record_diff_steps(report, &before, config, &trace);
    }

    report.replace_alias_overrides(metadata.alias_lookup_overrides()?);
    Ok(())
}
