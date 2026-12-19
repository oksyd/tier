use std::ffi::{OsStr, OsString};
use std::path::PathBuf;

use crate::error::ConfigError;
use crate::path::normalize_external_path_with_explicit_arrays;

use super::file::FileSource;
use super::overrides::{ParsedOverride, parse_override_value};

mod claim;
pub(super) mod layer;

#[derive(Debug, Clone)]
/// CLI override source definition.
///
/// `ArgsSource` parses the same `--config`, `--profile`, and `--set key=value`
/// flags that `tier` accepts through its reusable `clap` integration.
/// Parsing stops at `--`, leaving subsequent arguments to the application.
/// Use the inline form (such as `--config=--local.toml`) for values starting with `--`.
///
/// # Examples
///
/// ```
/// use serde::{Deserialize, Serialize};
/// use tier::{ArgsSource, ConfigLoader};
///
/// #[derive(Debug, Clone, Serialize, Deserialize)]
/// struct AppConfig {
///     port: u16,
/// }
///
/// impl Default for AppConfig {
///     fn default() -> Self {
///         Self { port: 3000 }
///     }
/// }
///
/// let loaded = ConfigLoader::new(AppConfig::default())
///     .args(ArgsSource::from_args(["app", "--set", "port=7000"]))
///     .load()?;
///
/// assert_eq!(loaded.port, 7000);
/// # Ok::<(), tier::ConfigError>(())
/// ```
pub struct ArgsSource {
    args: ArgsInput,
}

#[derive(Clone)]
enum ArgsInput {
    Process,
    Explicit(Vec<OsString>),
    #[cfg(feature = "clap")]
    Options {
        files: Vec<FileSource>,
        profile: Option<String>,
        assignments: Vec<String>,
    },
}

impl std::fmt::Debug for ArgsInput {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Process => f.write_str("Process"),
            Self::Explicit(args) => f
                .debug_struct("Explicit")
                .field("count", &args.len())
                .finish(),
            #[cfg(feature = "clap")]
            Self::Options {
                files, assignments, ..
            } => f
                .debug_struct("Options")
                .field("file_count", &files.len())
                .field("assignment_count", &assignments.len())
                .finish_non_exhaustive(),
        }
    }
}

impl ArgsSource {
    /// Creates a source that reads the current process arguments during loading.
    #[must_use]
    pub fn from_env() -> Self {
        Self {
            args: ArgsInput::Process,
        }
    }

    /// Creates an argument source from explicit argv values.
    #[must_use]
    pub fn from_args<I, S>(iter: I) -> Self
    where
        I: IntoIterator<Item = S>,
        S: Into<String>,
    {
        Self::from_os_args(iter.into_iter().map(Into::<String>::into))
    }

    /// Creates an argument source from potentially non-Unicode platform arguments.
    ///
    /// Values following `--config` retain their native path encoding.
    /// Encoding errors are returned by [`ConfigLoader::load`](super::ConfigLoader::load)
    /// rather than causing a process-wide panic.
    #[must_use]
    pub fn from_os_args<I, S>(iter: I) -> Self
    where
        I: IntoIterator<Item = S>,
        S: Into<OsString>,
    {
        Self {
            args: ArgsInput::Explicit(iter.into_iter().map(Into::into).collect()),
        }
    }

    #[cfg(feature = "clap")]
    pub(crate) fn from_options(
        files: Vec<FileSource>,
        profile: Option<String>,
        assignments: Vec<String>,
    ) -> Self {
        Self {
            args: ArgsInput::Options {
                files,
                profile,
                assignments,
            },
        }
    }
}

#[derive(Default)]
pub(super) struct ParsedArgs {
    pub(super) profile: Option<String>,
    pub(super) files: Vec<FileSource>,
    pub(super) overrides: Vec<ParsedArgOverride>,
}

pub(super) struct ParsedArgOverride {
    pub(super) source_name: String,
    pub(super) path: String,
    pub(super) explicit_array_segments: std::collections::BTreeSet<usize>,
    pub(super) parsed: ParsedOverride,
    pub(super) error_arg: String,
}

pub(super) fn parse_args(source: ArgsSource) -> Result<ParsedArgs, ConfigError> {
    match source.args {
        ArgsInput::Process => parse_argv(std::env::args_os().enumerate().skip(1)),
        ArgsInput::Explicit(args) => parse_argv(args.into_iter().enumerate()),
        #[cfg(feature = "clap")]
        ArgsInput::Options {
            files,
            profile,
            assignments,
        } => Ok(ParsedArgs {
            files,
            profile,
            overrides: assignments
                .iter()
                .map(|assignment| parse_set_override(assignment))
                .collect::<Result<_, _>>()?,
        }),
    }
}

fn parse_argv(
    mut args: impl Iterator<Item = (usize, OsString)>,
) -> Result<ParsedArgs, ConfigError> {
    let mut parsed = ParsedArgs::default();
    while let Some((index, arg)) = args.next() {
        if let Some(path) = inline_config_path(&arg) {
            parsed.files.push(FileSource::new(path));
            continue;
        }
        let arg = arg
            .to_str()
            .ok_or(ConfigError::NonUnicodeArgument { index })?;
        match arg {
            "--" => break,
            "--config" | "--profile" | "--set" => {
                let (index, value) = args
                    .next()
                    .filter(|(_, value)| !value.as_encoded_bytes().starts_with(b"--"))
                    .ok_or_else(|| ConfigError::MissingArgValue {
                        flag: arg.to_owned(),
                    })?;
                if arg == "--config" {
                    parsed.files.push(FileSource::new(value));
                    continue;
                }
                let value = value
                    .into_string()
                    .map_err(|_| ConfigError::NonUnicodeArgument { index })?;
                if arg == "--profile" {
                    parsed.profile = Some(value);
                } else {
                    parsed.overrides.push(parse_set_override(&value)?);
                }
            }
            _ => match arg.split_once('=') {
                Some(("--profile", value)) => parsed.profile = Some(value.to_owned()),
                Some(("--set", value)) => parsed.overrides.push(parse_set_override(value)?),
                _ => {}
            },
        }
    }
    Ok(parsed)
}

fn inline_config_path(arg: &OsStr) -> Option<PathBuf> {
    const PREFIX: &str = "--config=";
    let suffix = arg.as_encoded_bytes().strip_prefix(PREFIX.as_bytes())?;
    #[cfg(unix)]
    {
        use std::os::unix::ffi::OsStrExt;
        Some(OsStr::from_bytes(suffix).into())
    }
    #[cfg(windows)]
    {
        use std::os::windows::ffi::{OsStrExt, OsStringExt};
        if let Ok(path) = std::str::from_utf8(suffix) {
            return Some(path.into());
        }
        let units: Vec<_> = arg.encode_wide().skip(PREFIX.len()).collect();
        Some(OsString::from_wide(&units).into())
    }
    #[cfg(not(any(unix, windows)))]
    {
        std::str::from_utf8(suffix).ok().map(PathBuf::from)
    }
}

fn parse_set_override(assignment: &str) -> Result<ParsedArgOverride, ConfigError> {
    let (raw_path, raw_value) =
        assignment
            .split_once('=')
            .ok_or_else(|| ConfigError::InvalidArg {
                arg: "--set".to_owned(),
                message: "expected key=value".to_owned(),
            })?;
    let (path, explicit_array_segments) = normalize_external_path_with_explicit_arrays(raw_path)
        .map_err(|message| ConfigError::InvalidArg {
            arg: format!("--set {raw_path}"),
            message,
        })?;
    if path.is_empty() {
        return Err(ConfigError::InvalidArg {
            arg: "--set".to_owned(),
            message: "configuration path cannot be empty".to_owned(),
        });
    }

    let parsed = parse_override_value(raw_value).map_err(|message| ConfigError::InvalidArg {
        arg: format!("--set {path}"),
        message,
    })?;
    // Provenance and diagnostics are routinely rendered or serialized. Never
    // retain the override value here because the target path may be secret.
    Ok(ParsedArgOverride {
        source_name: format!("--set {raw_path}"),
        error_arg: format!("--set {path}"),
        path,
        explicit_array_segments,
        parsed,
    })
}
