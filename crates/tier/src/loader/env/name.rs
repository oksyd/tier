use crate::ConfigError;
use crate::env_name::normalize_env_prefix;

use super::super::path::invalid_path_key_message;

pub(super) fn path_for_env_var(
    key: &str,
    prefix: Option<&str>,
    separator: &str,
    lowercase_segments: bool,
) -> Result<Option<String>, ConfigError> {
    let Some(remainder) = strip_env_prefix(key, prefix, separator) else {
        return Ok(None);
    };
    let mut path = String::with_capacity(remainder.len());
    for segment in remainder.split(separator) {
        if segment.is_empty() {
            return Ok(None);
        }
        if !path.is_empty() {
            path.push('.');
        }
        path.push_str(segment);
        if let Some(message) = invalid_path_key_message(segment) {
            if lowercase_segments {
                path.make_ascii_lowercase();
            }
            return Err(ConfigError::InvalidEnv {
                name: key.to_owned(),
                path,
                message: format!(
                    "environment variable segments must not contain reserved path syntax: {message}"
                ),
            });
        }
    }
    if lowercase_segments {
        path.make_ascii_lowercase();
    }
    Ok(Some(path))
}

pub(super) fn strip_env_prefix<'a>(
    key: &'a str,
    prefix: Option<&str>,
    separator: &str,
) -> Option<&'a str> {
    let prefix = prefix.unwrap_or_default();
    let normalized = normalize_env_prefix(prefix, separator);
    if normalized.is_empty() {
        return Some(key);
    }
    let suffix = key.strip_prefix(normalized)?;
    // The default separator also accepts APP_PORT unless APP__ was requested.
    if let Some(rest) = suffix.strip_prefix(separator) {
        Some(rest)
    } else if separator == "__" && !prefix.ends_with(separator) {
        suffix.strip_prefix('_')
    } else {
        None
    }
}
