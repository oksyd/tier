use std::collections::BTreeSet;

use serde_json::Value;

use crate::error::ConfigError;
use crate::report::ConfigReport;

use crate::loader::canonical::{
    canonicalize_secret_paths_against_value, canonicalize_value_paths, resolve_metadata_paths,
};
use crate::loader::merge::ensure_root_object;
use crate::loader::path::ensure_path_safe_keys;
use crate::loader::policy::enforce_source_policy;
use crate::loader::{LoadOptions, SourceKind, SourceTrace};
use crate::metadata::MetadataPathSpec;
use crate::path::{array_paths_in, value_changes};

pub(super) fn run_normalizers<T>(
    options: &LoadOptions<T>,
    config: &mut Value,
    pending_secret_paths: &BTreeSet<MetadataPathSpec>,
    string_coercion_paths: &mut BTreeSet<String>,
    report: &mut ConfigReport,
) -> Result<(), ConfigError> {
    let metadata = &options.metadata;
    for normalizer in &options.normalizers {
        let before = config.clone();
        (normalizer.run)(config).map_err(|message| ConfigError::Normalize {
            name: normalizer.name.clone(),
            // A hook sees the entire document and reports no field path.
            message: report.redact_diagnostic_message("", message),
        })?;
        ensure_root_object(config)?;
        ensure_path_safe_keys(config, "")?;
        let aliases = resolve_metadata_paths(metadata, config)?;
        canonicalize_value_paths(config, &aliases)?;

        let trace = SourceTrace::new(SourceKind::Normalization, normalizer.name.clone());
        report.record_source(trace.clone());
        // Changing 7.0 to 7 affects typed deserialization even though the numbers compare equal.
        let changes = value_changes(&before, config, Value::eq);
        if changes.is_empty() {
            continue;
        }

        #[cfg(feature = "schema")]
        if let Some(schema) = &options.secret_schema {
            report.extend_secret_paths(crate::loader::schema_secrets::secret_paths_for_value(
                schema, config,
            ));
        }
        report.extend_secret_paths(
            pending_secret_paths
                .iter()
                .filter_map(|spec| {
                    // Registrations were validated against the input layers. A normalizer
                    // may change a container's shape, making an old secret path inapplicable
                    // to the new value; retain that path to protect historical traces.
                    canonicalize_secret_paths_against_value(spec, config, &aliases).ok()
                })
                .flatten(),
        );

        report.replace_alias_overrides(aliases);
        report.record_value(String::new(), Some(config), &trace);
        // A removed array index and a new object key can share a dotted path.
        let check_sources = metadata.has_source_policies();
        let old_array = array_paths_in(&before);
        let new_array = array_paths_in(config);
        for (path, (old, value)) in changes {
            if check_sources && old.is_some() {
                enforce_source_policy(&path, &trace, metadata, &old_array)?;
            }
            if check_sources && value.is_some() {
                enforce_source_policy(&path, &trace, metadata, &new_array)?;
            }
            string_coercion_paths.remove(&path);
            report.record_value(path, value, &trace);
        }
    }

    Ok(())
}
