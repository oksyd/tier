use serde_json::Value;

use crate::ConfigError;
use crate::metadata::{AliasContext, AliasOverrideSpec, resolve_aliases};
use crate::path::{UnknownNumeric, insert_resolved_value, path_prefixes, resolve_write_path};

use super::super::layer::OverrideLayer;
use super::super::overrides::ParsedOverride;
use super::super::path::{ensure_path_safe_keys, invalid_concrete_path_segment};
use super::ParsedArgOverride;
use super::claim::claim_arg_path;

impl OverrideLayer {
    pub(in crate::loader) fn insert_override(
        &mut self,
        arg: ParsedArgOverride,
        base: &Value,
        aliases: &[AliasOverrideSpec],
    ) -> Result<(), ConfigError> {
        let ParsedArgOverride {
            source_name,
            mut path,
            parsed,
            error_arg,
            mut explicit_array_segments,
        } = arg;
        let ParsedOverride {
            value,
            coerce_strings,
        } = parsed;
        let replaced = |path: &str| {
            path_prefixes(path).any(|root| self.layer.direct_array_paths.contains(root))
        };
        if !aliases.is_empty() {
            // Resolve padded indices against the array being edited before
            // matching a field alias. Numeric object keys keep their spelling.
            let shape = if replaced(&path) {
                &self.layer.value
            } else {
                base
            };
            (path, explicit_array_segments) = resolve_aliases(
                &path,
                &explicit_array_segments,
                aliases,
                AliasContext::Lookup(shape),
            );
        }
        validate_arg_path(&path, &error_arg)?;
        validate_arg_value_keys(&value, &error_arg, &path)?;

        let invalid = |message| ConfigError::InvalidArg {
            arg: error_arg.clone(),
            message,
        };
        let (path, arrays) = resolve_write_path(
            Some(&self.layer.value),
            (!replaced(&path)).then_some(base),
            &path,
            &explicit_array_segments,
            UnknownNumeric::Index,
        )
        .map_err(&invalid)?;
        claim_arg_path(
            &source_name,
            &path,
            value.is_array(),
            &self.layer.direct_array_paths,
            &mut self.claimed_paths,
        )?;
        insert_resolved_value(&mut self.layer.value, &path, &arrays, value).map_err(invalid)?;
        self.record_override(&path, &arrays, &source_name, coerce_strings);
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
