use serde_json::Value;

use crate::ConfigError;
use crate::metadata::MetadataPathSpec;
use crate::path::{join_path, normalize_external_path_with_explicit_arrays};

pub(super) fn parse_registered_path(
    path: &str,
    kind: &str,
) -> Result<MetadataPathSpec, ConfigError> {
    let invalid = |message| ConfigError::MetadataInvalid {
        path: path.to_owned(),
        message: format!("invalid {kind}: {message}"),
    };
    let (path, explicit_array_segments) =
        normalize_external_path_with_explicit_arrays(path).map_err(invalid)?;
    if path.is_empty() {
        return Err(invalid("configuration path cannot be empty".to_owned()));
    }
    Ok(MetadataPathSpec {
        path,
        explicit_array_segments,
    })
}

pub(crate) fn ensure_path_safe_keys(value: &Value, current_path: &str) -> Result<(), ConfigError> {
    match value {
        Value::Object(map) => {
            for (key, child) in map {
                validate_path_key(current_path, key)?;
                let next = join_path(current_path, key);
                ensure_path_safe_keys(child, &next)?;
            }
            Ok(())
        }
        Value::Array(values) => {
            for (index, child) in values.iter().enumerate() {
                let next = join_path(current_path, &index.to_string());
                ensure_path_safe_keys(child, &next)?;
            }
            Ok(())
        }
        _ => Ok(()),
    }
}

fn validate_path_key(current_path: &str, key: &str) -> Result<(), ConfigError> {
    let message = invalid_path_key_message(key);
    if let Some(message) = message {
        Err(ConfigError::InvalidPathKey {
            path: current_path.to_owned(),
            key: key.to_owned(),
            message,
        })
    } else {
        Ok(())
    }
}

pub(super) fn invalid_path_key_message(key: &str) -> Option<String> {
    if key.is_empty() {
        Some("empty object keys are not supported".to_owned())
    } else if key == "*" {
        Some("`*` is reserved for wildcard metadata paths".to_owned())
    } else if key.contains('.') {
        Some("`.` is reserved as the configuration path separator".to_owned())
    } else if key.contains('[') || key.contains(']') {
        Some("`[` and `]` are reserved for external array path syntax".to_owned())
    } else {
        None
    }
}

pub(crate) fn invalid_concrete_path_segment(path: &str) -> Option<(&str, String)> {
    path.split('.')
        .find_map(|segment| invalid_path_key_message(segment).map(|message| (segment, message)))
}
