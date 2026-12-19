#![cfg(feature = "clap")]
#![allow(clippy::expect_used, clippy::panic, clippy::unwrap_used)]

use clap::{CommandFactory, Parser};
#[cfg(feature = "schema")]
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

use tier::{
    ConfigLoader, ConfigMetadata, FieldMetadata, Secret, TierCli, TierCliCommand, TierMetadata,
};

#[derive(Debug, Parser)]
struct AppCli {
    #[command(flatten)]
    config: TierCli,
}

#[test]
fn debug_omits_raw_cli_assignments() {
    let cli = AppCli::parse_from(["app", "--set", "db.password=private-value"]);
    assert!(!format!("{cli:?}").contains("private-value"));
    assert!(!format!("{:?}", cli.config.to_args_source()).contains("private-value"));
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(JsonSchema))]
struct CliConfig {
    server: CliServer,
    db: CliDb,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(JsonSchema))]
struct CliServer {
    host: String,
    port: u16,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(JsonSchema))]
struct CliDb {
    #[serde(serialize_with = "tier::secret::serialize_exposed")]
    password: Secret<String>,
}

impl TierMetadata for CliConfig {
    fn metadata() -> ConfigMetadata {
        ConfigMetadata::from_fields([
            FieldMetadata::new("server.host")
                .env("APP_SERVER_HOSTNAME")
                .doc("Address exposed by the CLI application"),
            FieldMetadata::new("db.password").secret(),
        ])
    }
}

impl Default for CliConfig {
    fn default() -> Self {
        Self {
            server: CliServer {
                host: "127.0.0.1".to_owned(),
                port: 3000,
            },
            db: CliDb {
                password: Secret::new("clap-secret".to_owned()),
            },
        }
    }
}

#[test]
fn clap_cli_parses_and_applies_loader_overrides() {
    let cli = AppCli::parse_from([
        "tier-app",
        "--profile",
        "prod",
        "--set",
        "server.port=9001",
        "--set",
        "server.host=\"0.0.0.0\"",
        "--print-config",
    ]);

    assert_eq!(cli.config.command(), TierCliCommand::PrintConfig);

    let loaded = cli
        .config
        .apply(ConfigLoader::new(CliConfig::default()).secret_path("db.password"))
        .load()
        .expect("config loads");

    assert_eq!(loaded.server.port, 9001);
    assert_eq!(loaded.server.host, "0.0.0.0");

    let output = cli
        .config
        .render(&loaded)
        .expect("render succeeds")
        .expect("print output");
    assert!(output.contains("***redacted***"));
    assert!(!output.contains("clap-secret"));
}

#[cfg(feature = "toml")]
#[test]
fn parsed_cli_options_keep_native_file_order_and_override_loader_profile() {
    let directory = tempfile::tempdir().unwrap();
    let loader_file = directory.path().join("loader.toml");
    let cli_file = directory.path().join("cli-prod.toml");
    let cli_template = directory.path().join("cli-{profile}.toml");
    std::fs::write(&loader_file, "[server]\nport = 4000\n").unwrap();
    std::fs::write(&cli_file, "[server]\nport = 5000\n").unwrap();
    let cli = AppCli::parse_from([
        std::ffi::OsString::from("app"),
        "--config".into(),
        cli_template.into_os_string(),
        "--profile".into(),
        "prod".into(),
    ]);
    // CLI files remain after loader files even when the loader file is added
    // after applying the parsed flags.
    let loaded = cli
        .config
        .apply(ConfigLoader::new(CliConfig::default()).profile("dev"))
        .file(&loader_file)
        .load()
        .unwrap();
    assert_eq!(loaded.server.port, 5000);
    let explanation = loaded.report().explain("server.port").unwrap();
    assert_eq!(explanation.steps.len(), 3);
    assert!(explanation.steps[1].source.name.ends_with("loader.toml"));
    assert!(explanation.steps[2].source.name.ends_with("cli-prod.toml"));
}

#[test]
fn parsed_cli_assignments_keep_loader_errors_and_redacted_provenance() {
    let assignment = "db.password=[private-secret";
    let cli = AppCli::parse_from(["app", "--set", assignment]);
    let error = cli
        .config
        .apply(ConfigLoader::new(CliConfig::default()))
        .load()
        .unwrap_err();
    let raw_error = ConfigLoader::new(CliConfig::default())
        .args(tier::ArgsSource::from_args(["app", "--set", assignment]))
        .load()
        .unwrap_err();
    assert!(matches!(error, tier::ConfigError::InvalidArg { .. }));
    assert_eq!(error.to_string(), raw_error.to_string());
    assert!(!format!("{error:?}").contains("private-secret"));
}

#[test]
fn clap_cli_help_keeps_tier_docs_out_of_runtime_help() {
    let help = AppCli::command().render_long_help().to_string();

    assert!(help.contains("Usage:"));
    assert!(help.contains("--set <KEY=VALUE>"));
    assert!(!help.contains("Reusable `clap` flag group"));
    assert!(!help.contains("```ignore"));
}

#[test]
fn clap_cli_can_render_explain_output() {
    let cli = AppCli::parse_from(["tier-app", "--explain-config", "server.port"]);
    assert_eq!(
        cli.config.command(),
        TierCliCommand::ExplainConfig {
            path: "server.port".to_owned()
        }
    );

    let loaded = cli
        .config
        .apply(ConfigLoader::new(CliConfig::default()).secret_path("db.password"))
        .load()
        .expect("config loads");

    let output = cli
        .config
        .render(&loaded)
        .expect("render succeeds")
        .expect("explain output");
    assert!(output.contains("server.port = 3000"));
}

#[cfg(feature = "schema")]
#[test]
fn clap_cli_can_render_schema_and_env_docs() {
    let schema_cli = AppCli::parse_from(["tier-app", "--print-config-schema"]);
    assert_eq!(
        schema_cli.config.command(),
        TierCliCommand::PrintConfigSchema
    );

    let env_cli = AppCli::parse_from(["tier-app", "--print-env-docs", "--env-prefix", "APP"]);
    assert_eq!(env_cli.config.command(), TierCliCommand::PrintEnvDocs);

    let example_cli = AppCli::parse_from(["tier-app", "--print-config-example"]);
    assert_eq!(
        example_cli.config.command(),
        TierCliCommand::PrintConfigExample
    );

    let loaded = ConfigLoader::new(CliConfig::default())
        .secret_path("db.password")
        .load()
        .expect("config loads");

    let generic_render_error = schema_cli
        .config
        .render(&loaded)
        .expect_err("schema commands require schema-aware rendering");
    assert!(
        generic_render_error
            .to_string()
            .contains("render_with_schema")
    );

    let schema_output = schema_cli
        .config
        .render_with_schema(&loaded)
        .expect("schema render succeeds")
        .expect("schema output");
    assert!(schema_output.contains("\"type\": \"object\""));
    assert!(schema_output.contains("\"x-tier-env\""));

    let env_output = env_cli
        .config
        .render_with_schema(&loaded)
        .expect("env doc render succeeds")
        .expect("env docs");
    assert!(env_output.contains("APP_SERVER_HOSTNAME"));
    assert!(env_output.contains("APP__DB__PASSWORD"));

    let example_output = example_cli
        .config
        .render_with_schema(&loaded)
        .expect("example render succeeds")
        .expect("example config");
    #[cfg(feature = "toml")]
    assert!(example_output.contains("[server]"));
    #[cfg(not(feature = "toml"))]
    assert!(example_output.contains("\"server\""));
    assert!(example_output.contains("<secret>"));
}
