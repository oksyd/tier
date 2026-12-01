use std::path::Path;

use serde_json::Value;

use crate::ConfigError;
#[cfg(any(feature = "json", feature = "toml", feature = "yaml"))]
use crate::error::LineColumn;

use super::FileFormat;

pub(super) fn infer_format(path: &Path) -> Result<FileFormat, ConfigError> {
    let extension = path
        .extension()
        .and_then(|extension| extension.to_str())
        .map(str::to_ascii_lowercase)
        .ok_or_else(|| ConfigError::InvalidArg {
            arg: path.display().to_string(),
            message: "cannot infer file format without an extension".to_owned(),
        })?;

    match extension.as_str() {
        "json" => Ok(FileFormat::Json),
        "toml" => Ok(FileFormat::Toml),
        "yaml" | "yml" => Ok(FileFormat::Yaml),
        other => Err(ConfigError::InvalidArg {
            arg: path.display().to_string(),
            message: format!("unsupported file format extension: {other}"),
        }),
    }
}

pub(super) fn parse_file_value(
    path: &Path,
    content: &str,
    format: FileFormat,
) -> Result<Value, ConfigError> {
    #[cfg(not(any(feature = "json", feature = "toml", feature = "yaml")))]
    let _ = (path, content);

    match format {
        #[cfg(feature = "json")]
        FileFormat::Json => serde_json::from_str(content).map_err(|error| ConfigError::ParseFile {
            path: path.to_path_buf(),
            format,
            location: Some(LineColumn {
                line: error.line(),
                column: error.column(),
            }),
            message: error.to_string(),
        }),
        #[cfg(feature = "toml")]
        FileFormat::Toml => {
            let value =
                toml::from_str::<toml::Value>(content).map_err(|error| ConfigError::ParseFile {
                    path: path.to_path_buf(),
                    format,
                    location: error
                        .span()
                        .map(|span| offset_to_line_column(content, span.start)),
                    message: error.to_string(),
                })?;
            serde_json::to_value(value).map_err(ConfigError::from)
        }
        #[cfg(feature = "yaml")]
        FileFormat::Yaml => serde_yaml::from_str(content).map_err(|error| ConfigError::ParseFile {
            path: path.to_path_buf(),
            format,
            location: error.location().map(|location| LineColumn {
                line: location.line(),
                column: location.column(),
            }),
            message: error.to_string(),
        }),
        #[cfg(not(all(feature = "json", feature = "toml", feature = "yaml")))]
        disabled => Err(ConfigError::InvalidArg {
            arg: disabled.to_string(),
            message: format!("{disabled} support is disabled for this build"),
        }),
    }
}

#[cfg(feature = "toml")]
fn offset_to_line_column(input: &str, offset: usize) -> LineColumn {
    let mut line = 1;
    let mut column = 1;
    for (index, byte) in input.bytes().enumerate() {
        if index == offset {
            break;
        }
        if byte == b'\n' {
            line += 1;
            column = 1;
        } else {
            column += 1;
        }
    }
    LineColumn { line, column }
}
