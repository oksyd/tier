use std::path::PathBuf;

#[cfg(all(feature = "schema", not(feature = "toml")))]
use crate::config_example_for;
#[cfg(all(feature = "schema", feature = "toml"))]
use crate::config_example_toml;
use crate::{ArgsSource, ConfigError, ConfigLoader, LoadedConfig};
#[cfg(feature = "schema")]
use crate::{
    EnvDocOptions, JsonSchema, TierMetadata, annotated_json_schema_for, env_docs_markdown,
};

#[derive(Debug, Clone, PartialEq, Eq)]
/// High-level action requested by [`TierCli`].
pub enum TierCliCommand {
    /// Run the application normally.
    Run,
    /// Print the final redacted configuration and exit.
    PrintConfig,
    /// Validate configuration and exit.
    ValidateConfig,
    /// Explain how a single configuration path was resolved and exit.
    ExplainConfig {
        /// Dot-delimited configuration path to explain.
        path: String,
    },
    #[cfg(feature = "schema")]
    /// Print the JSON Schema for the configuration type and exit.
    PrintConfigSchema,
    #[cfg(feature = "schema")]
    /// Print environment variable documentation derived from the schema and exit.
    PrintEnvDocs,
    #[cfg(feature = "schema")]
    /// Print an example configuration document derived from schema and metadata.
    PrintConfigExample,
}

impl TierCliCommand {
    /// Returns `true` when the selected command should terminate after rendering output.
    #[must_use]
    pub fn should_exit(&self) -> bool {
        !matches!(self, Self::Run)
    }
}

/// Reusable `clap` flag group for `tier` configuration loading and diagnostics.
///
/// Embed `TierCli` into an existing application CLI with `#[command(flatten)]`
/// to reuse `tier`'s config-related flags without rebuilding that surface
/// yourself. In CLI-first applications, `clap` should continue to own the CLI
/// grammar, subcommands, positional arguments, trailing args, and parse-time
/// validation. `tier` starts after parse and handles layered config loading,
/// typed validation, and diagnostics.
///
/// # Examples
///
/// ```
/// use clap::Parser;
/// use tier::TierCli;
///
/// #[derive(Debug, Parser)]
/// struct AppCli {
///     #[command(flatten)]
///     config: TierCli,
/// }
///
/// let cli = AppCli::parse_from(["app", "--profile", "dev"]);
/// assert_eq!(cli.config.profile.as_deref(), Some("dev"));
/// ```
#[derive(Clone, clap::Args)]
#[command(next_help_heading = "Configuration", about = None, long_about = None)]
pub struct TierCli {
    /// Additional configuration files to load.
    #[arg(long = "config", value_name = "PATH", value_hint = clap::ValueHint::FilePath)]
    pub config: Vec<PathBuf>,

    /// Active profile used for `{profile}` path templates.
    #[arg(long = "profile", value_name = "PROFILE")]
    pub profile: Option<String>,

    /// Inline configuration overrides in `key=value` form.
    ///
    /// Bare values stay string-like until deserialization, where primitive
    /// target types can be coerced. Use explicit JSON arrays or objects for
    /// structured values.
    #[arg(long = "set", value_name = "KEY=VALUE")]
    pub set: Vec<String>,

    /// Prints the final redacted configuration and exits.
    #[arg(long = "print-config", group = "tier_action")]
    pub print_config: bool,

    /// Validates the configuration and exits.
    #[arg(long = "validate-config", group = "tier_action")]
    pub validate_config: bool,

    /// Explains how a single configuration path was resolved and exits.
    #[arg(long = "explain-config", value_name = "PATH", group = "tier_action")]
    pub explain_config: Option<String>,

    #[cfg(feature = "schema")]
    /// Prints the JSON Schema for the configuration type and exits.
    #[arg(long = "print-config-schema", group = "tier_action")]
    pub print_config_schema: bool,

    #[cfg(feature = "schema")]
    /// Prints schema-derived environment variable documentation and exits.
    #[arg(long = "print-env-docs", group = "tier_action")]
    pub print_env_docs: bool,

    #[cfg(feature = "schema")]
    /// Prints a generated example configuration and exits.
    #[arg(long = "print-config-example", group = "tier_action")]
    pub print_config_example: bool,

    #[cfg(feature = "schema")]
    /// Prefix to apply when generating schema-derived environment variable docs.
    #[arg(long = "env-prefix", value_name = "PREFIX")]
    pub env_prefix: Option<String>,

    #[cfg(feature = "schema")]
    /// Separator to use when generating schema-derived environment variable docs.
    #[arg(long = "env-separator", value_name = "SEP", default_value = "__")]
    pub env_separator: String,
}

impl std::fmt::Debug for TierCli {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("TierCli")
            .field("command", &self.command())
            .field("file_count", &self.config.len())
            .field("assignment_count", &self.set.len())
            .finish_non_exhaustive()
    }
}

impl TierCli {
    /// Resolves the requested CLI action.
    #[must_use]
    pub fn command(&self) -> TierCliCommand {
        #[cfg(feature = "schema")]
        if self.print_config_schema {
            return TierCliCommand::PrintConfigSchema;
        }
        #[cfg(feature = "schema")]
        if self.print_env_docs {
            return TierCliCommand::PrintEnvDocs;
        }
        #[cfg(feature = "schema")]
        if self.print_config_example {
            return TierCliCommand::PrintConfigExample;
        }
        if let Some(path) = &self.explain_config {
            return TierCliCommand::ExplainConfig { path: path.clone() };
        }
        if self.print_config {
            return TierCliCommand::PrintConfig;
        }
        if self.validate_config {
            return TierCliCommand::ValidateConfig;
        }
        TierCliCommand::Run
    }

    /// Converts parsed CLI flags into an [`ArgsSource`] suitable for [`ConfigLoader`].
    #[must_use]
    pub fn to_args_source(&self) -> ArgsSource {
        ArgsSource::from_options(
            self.config.iter().map(crate::FileSource::new).collect(),
            self.profile.clone(),
            self.set.clone(),
        )
    }

    /// Applies CLI-derived overrides onto an existing [`ConfigLoader`].
    #[must_use]
    pub fn apply<T>(&self, loader: ConfigLoader<T>) -> ConfigLoader<T> {
        loader.args(self.to_args_source())
    }

    /// Renders a [`ConfigError`] in a CLI-friendly form.
    #[must_use]
    pub fn render_error(error: &ConfigError) -> String {
        error.cli_message()
    }

    /// Renders output for runtime, validation, print, and explain commands.
    pub fn render<T>(&self, loaded: &LoadedConfig<T>) -> Result<Option<String>, ConfigError> {
        match self.command() {
            TierCliCommand::Run => Ok(None),
            TierCliCommand::PrintConfig => Ok(Some(loaded.report().redacted_pretty_json())),
            TierCliCommand::ValidateConfig => Ok(Some("configuration is valid".to_owned())),
            TierCliCommand::ExplainConfig { path } => loaded
                .report()
                .explain(&path)
                .map(|explanation| explanation.to_string())
                .map(Some)
                .ok_or(ConfigError::ExplainPathNotFound { path }),
            #[cfg(feature = "schema")]
            TierCliCommand::PrintConfigSchema => Err(schema_render_error("--print-config-schema")),
            #[cfg(feature = "schema")]
            TierCliCommand::PrintEnvDocs => Err(schema_render_error("--print-env-docs")),
            #[cfg(feature = "schema")]
            TierCliCommand::PrintConfigExample => {
                Err(schema_render_error("--print-config-example"))
            }
        }
    }

    #[cfg(feature = "schema")]
    /// Builds schema documentation options from CLI flags.
    #[must_use]
    pub fn env_doc_options(&self) -> EnvDocOptions {
        let options = self
            .env_prefix
            .clone()
            .map_or_else(EnvDocOptions::new, EnvDocOptions::prefixed);
        options.separator(self.env_separator.clone())
    }

    #[cfg(feature = "schema")]
    /// Renders output for commands that may require schema support.
    pub fn render_with_schema<T>(
        &self,
        loaded: &LoadedConfig<T>,
    ) -> Result<Option<String>, ConfigError>
    where
        T: JsonSchema + TierMetadata,
    {
        if let Some(output) = self.render_schema::<T>() {
            Ok(Some(output))
        } else {
            self.render(loaded)
        }
    }

    #[cfg(feature = "schema")]
    /// Renders schema, environment documentation, or example commands without
    /// loading configuration. Returns `None` for commands that require a load.
    ///
    /// Call this before `ConfigLoader::load` so users can obtain a template even
    /// when required configuration values or files are not yet available.
    #[must_use]
    pub fn render_schema<T>(&self) -> Option<String>
    where
        T: JsonSchema + TierMetadata,
    {
        match self.command() {
            TierCliCommand::PrintConfigSchema => {
                Some(format!("{:#}", annotated_json_schema_for::<T>()))
            }
            TierCliCommand::PrintEnvDocs => Some(env_docs_markdown::<T>(&self.env_doc_options())),
            TierCliCommand::PrintConfigExample => {
                #[cfg(feature = "toml")]
                {
                    Some(config_example_toml::<T>())
                }
                #[cfg(not(feature = "toml"))]
                {
                    Some(format!("{:#}", config_example_for::<T>()))
                }
            }
            _ => None,
        }
    }
}

#[cfg(feature = "schema")]
fn schema_render_error(arg: &str) -> ConfigError {
    ConfigError::InvalidArg {
        arg: arg.to_owned(),
        message: "schema commands require TierCli::render_schema or TierCli::render_with_schema"
            .to_owned(),
    }
}
