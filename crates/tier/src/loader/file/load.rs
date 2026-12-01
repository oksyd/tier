use std::io::ErrorKind;

use crate::ConfigError;

use super::parse::{infer_format, parse_file_value};
use super::profile::resolve_profile_path;
use super::source::FileSource;
use crate::loader::{Layer, SourceKind, SourceTrace};

pub(in crate::loader) fn load_file_layer(
    file: FileSource,
    profile: Option<&str>,
) -> Result<Option<Layer>, ConfigError> {
    let mut resolved_paths = Vec::new();
    for candidate in file.candidates {
        let path = resolve_profile_path(candidate, profile)?;
        let content = match std::fs::read_to_string(&path) {
            Ok(content) => content,
            Err(source) if source.kind() == ErrorKind::NotFound => {
                if file.required {
                    resolved_paths.push(path);
                }
                continue;
            }
            Err(source) => return Err(ConfigError::ReadFile { path, source }),
        };
        let format = file.format.map_or_else(|| infer_format(&path), Ok)?;
        let value = parse_file_value(&path, &content, format)?;
        return Layer::from_value(
            SourceTrace::new(SourceKind::File, path.display().to_string()),
            value,
        )
        .map(Some);
    }

    if !file.required {
        return Ok(None);
    }

    match resolved_paths.as_slice() {
        [] => Err(ConfigError::InvalidArg {
            arg: "file source".to_owned(),
            message: "at least one candidate path must be provided".to_owned(),
        }),
        [single] => Err(ConfigError::MissingFile {
            path: single.clone(),
        }),
        _ => Err(ConfigError::MissingFiles {
            paths: resolved_paths,
        }),
    }
}
