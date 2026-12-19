use std::path::Path;

use serde_json::Value;

use crate::ConfigError;
#[cfg(any(feature = "json", feature = "toml", feature = "yaml"))]
use crate::error::LineColumn;

use super::FileFormat;
use crate::loader::input::InputValue;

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
        FileFormat::Json => serde_json::from_str(content).map_err(|error| {
            // serde_json reports a byte column, including zero just after a newline.
            let location = error
                .line()
                .checked_sub(1)
                .and_then(|index| content.split('\n').nth(index))
                .map(|line| {
                    let offset = if error.is_eof() {
                        line.len()
                    } else {
                        error.column().saturating_sub(1)
                    };
                    LineColumn {
                        line: error.line(),
                        column: line[..line.floor_char_boundary(offset)].chars().count() + 1,
                    }
                });
            let mut message = error.to_string();
            if let Some(start) = message.rfind(" at line ") {
                message.truncate(start);
            }
            ConfigError::ParseFile {
                path: path.to_path_buf(),
                format,
                location,
                message,
            }
        }),
        #[cfg(feature = "toml")]
        FileFormat::Toml => toml::from_str(content).map_err(|error| ConfigError::ParseFile {
            path: path.to_path_buf(),
            format,
            location: error
                .span()
                .map(|span| offset_to_line_column(content, span.start)),
            message: error.to_string(),
        }),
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
    .map(|InputValue(value)| value)
}

#[cfg(feature = "toml")]
fn offset_to_line_column(input: &str, offset: usize) -> LineColumn {
    let prefix = &input[..input.floor_char_boundary(offset)];
    let last_line = prefix.rsplit_once('\n').map_or(prefix, |(_, line)| line);
    LineColumn {
        line: prefix.bytes().filter(|&byte| byte == b'\n').count() + 1,
        column: last_line.chars().count() + 1,
    }
}
