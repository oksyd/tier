use std::collections::BTreeSet;

use serde_json::Value;

use crate::ConfigError;

use super::super::canonical::canonicalize_runtime_path;
use super::super::de::insert_path_with_shape_and_explicit_arrays;
use super::super::layer::OverrideLayer;
use super::super::overrides::ParsedOverride;
use super::super::path::{ensure_path_safe_keys, invalid_concrete_path_segment};
use super::claim::claim_arg_path;

impl OverrideLayer {
    pub(in crate::loader) fn insert_override(
        &mut self,
        source_name: &str,
        path: &str,
        parsed: ParsedOverride,
        error_arg: String,
        shape: Option<&Value>,
        explicit_array_segments: &BTreeSet<usize>,
    ) -> Result<(), ConfigError> {
        let ParsedOverride {
            value,
            string_coercion_suffixes,
        } = parsed;
        validate_arg_path(path, &error_arg)?;
        validate_arg_value_keys(&value, &error_arg, path)?;

        let is_direct_array = value.is_array();
        let segments = path.split('.').collect::<Vec<_>>();
        insert_path_with_shape_and_explicit_arrays(
            &mut self.layer.value,
            shape,
            &segments,
            explicit_array_segments,
            value,
        )
        .map_err(|message| ConfigError::InvalidArg {
            arg: error_arg,
            message,
        })?;
        let path = canonicalize_runtime_path(&self.layer.value, path);
        claim_arg_path(
            source_name,
            &path,
            is_direct_array,
            &self.layer.direct_array_paths,
            &mut self.claimed_paths,
        )?;
        self.record_override(&path, source_name, string_coercion_suffixes);
        Ok(())
    }
}

fn validate_arg_path(path: &str, error_arg: &str) -> Result<(), ConfigError> {
    if let Some((segment, message)) = invalid_concrete_path_segment(path) {
        return Err(ConfigError::InvalidArg {
            arg: error_arg.to_owned(),
            message: format!("configuration path segment `{segment}` is invalid: {message}"),
        });
    }

    Ok(())
}

fn validate_arg_value_keys(value: &Value, error_arg: &str, path: &str) -> Result<(), ConfigError> {
    ensure_path_safe_keys(value, path).map_err(|error| match error {
        ConfigError::InvalidPathKey { path, key, message } => ConfigError::InvalidArg {
            arg: error_arg.to_owned(),
            message: format!(
                "override value at `{path}` contains unsupported object key `{key}`: {message}"
            ),
        },
        _ => error,
    })
}
