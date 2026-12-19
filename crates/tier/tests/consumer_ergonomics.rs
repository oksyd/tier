#![allow(clippy::expect_used, clippy::panic, clippy::unwrap_used)]
use serde::{Deserialize, Serialize};
use tier::{ArgsSource, ConfigLoader};

#[derive(Debug, Deserialize, Serialize)]
struct Config {
    port: u16,
}

#[test]
fn argument_sources_apply_in_order_and_keep_each_sources_history() {
    let loaded = ConfigLoader::new(serde_json::json!({"items": []}))
        .args(ArgsSource::from_args([
            "--set",
            r#"items=[{"name":"first","id":1}]"#,
        ]))
        .args(ArgsSource::from_args(["--set", "items[0].name=second"]))
        .load()
        .unwrap();
    assert_eq!(
        loaded.config()["items"][0],
        serde_json::json!({"name":"second","id":1})
    );
    let steps = &loaded.report().traces()["items.0.name"];
    assert_eq!(steps[0].value, "first");
    assert_eq!(steps[1].value, "second");
}

#[cfg(feature = "toml")]
#[test]
fn argument_files_use_the_last_explicit_profile_and_precede_all_assignments() {
    let dir = tempfile::tempdir().unwrap();
    let template = dir.path().join("config-{profile}.toml");
    std::fs::write(dir.path().join("config-prod.toml"), "port = 4000").unwrap();
    let loaded = ConfigLoader::new(Config { port: 3000 })
        .args(ArgsSource::from_args(["--profile=dev", "--set=port=5000"]))
        .args(ArgsSource::from_os_args([
            "--config".into(),
            template.into_os_string(),
            "--profile=prod".into(),
        ]))
        .args(ArgsSource::from_args(["--set", "port=6000"]))
        .load()
        .unwrap();
    assert_eq!(loaded.port, 6000);
    let steps = &loaded.report().traces()["port"];
    assert_eq!(steps.len(), 4);
    assert!(steps[1].source.name.ends_with("config-prod.toml"));
    assert_eq!(steps[2].value, "5000");
}

#[test]
fn missing_argument_values_do_not_consume_the_next_option() {
    for flag in ["--config", "--profile", "--set"] {
        for next in ["--set", "--profile=prod", "--config=app.toml"] {
            let result = ConfigLoader::new(Config { port: 3000 })
                .args(ArgsSource::from_args([flag, next, "port=8080"]))
                .load();
            assert!(
                matches!(result, Err(tier::ConfigError::MissingArgValue { flag: missing }) if missing == flag)
            );
        }
    }
}

#[cfg(feature = "derive")]
#[test]
#[deny(unused_variables)]
fn patch_derives_ignore_skipped_inputs_and_do_not_assume_prelude_names() {
    struct Ok;
    let _ = Ok;
    #[derive(tier::TierPatch)]
    enum Command {
        Set {
            #[tier(skip)]
            verbose: bool,
            port: Option<u16>,
        },
    }
    let cmd = Command::Set {
        verbose: true,
        port: Some(443),
    };
    let Command::Set { verbose, .. } = cmd;
    assert!(verbose);
    let loaded = ConfigLoader::new(Config { port: 80 })
        .patch("cli", &cmd)
        .unwrap()
        .load()
        .unwrap();
    assert_eq!(loaded.port, 443);
}

#[cfg(feature = "derive")]
#[test]
fn metadata_supports_json_values_and_custom_hash_set_builders() {
    use std::collections::HashSet;
    use std::hash::{BuildHasherDefault, DefaultHasher};
    use tier::TierMetadata;

    #[derive(Deserialize, tier::TierConfig)]
    struct Settings {
        extra: serde_json::Value,
        labels: HashSet<String, BuildHasherDefault<DefaultHasher>>,
    }

    let loaded = ConfigLoader::<Settings>::from_value(serde_json::json!({
        "extra": {"name": "test"}, "labels": ["example"]
    }))
    .metadata(Settings::metadata())
    .load()
    .unwrap();
    assert_eq!(loaded.extra["name"], "test");
    assert!(loaded.labels.contains("example"));
}

#[cfg(feature = "derive")]
#[test]
fn metadata_and_checked_paths_support_allocator_backed_collections() {
    use std::alloc::System;
    use tier::{Secret, TierConfig, TierMetadata};

    #[derive(TierConfig)]
    struct Entry {
        token: Secret<String>,
    }

    type Entries = Box<Vec<Box<Entry, System>, System>, System>;

    #[derive(TierConfig)]
    struct Settings {
        entries: Entries,
    }

    let path = tier::path_pattern!(Settings.entries.*.token);
    assert_eq!(path, "entries.*.token");
    assert_eq!(Settings::metadata().secret_paths(), [path]);
}

#[test]
fn argument_terminator_keeps_application_arguments_out_of_configuration() {
    let loaded = ConfigLoader::new(Config { port: 3000 })
        .args(ArgsSource::from_args([
            "app",
            "--set",
            "port=4000",
            "--",
            "--config",
            "nonexistent.toml",
            "--set",
            "port=9000",
        ]))
        .load()
        .unwrap();
    assert_eq!(loaded.port, 4000);
}

#[cfg(unix)]
#[test]
fn environment_value_encoding_is_checked_only_for_selected_overrides() {
    use std::{ffi::OsString, os::unix::ffi::OsStringExt};
    use tier::{ConfigError, EnvSource, EnvironmentVariableComponent};
    let invalid = || OsString::from_vec(vec![0xff]);
    let source = |name| {
        EnvSource::from_os_pairs([("APP__PORT", OsString::from("4000")), (name, invalid())])
            .prefix("APP")
            .with_fallback("PORT", "port")
    };
    for name in ["UNRELATED", "PORT"] {
        let loaded = ConfigLoader::new(Config { port: 3000 })
            .env(source(name))
            .load()
            .unwrap();
        assert_eq!(loaded.port, 4000);
    }
    let result = ConfigLoader::new(Config { port: 3000 })
        .env(
            EnvSource::from_os_pairs([("PORT", invalid())])
                .prefix("APP")
                .with_alias("PORT", "port"),
        )
        .load();
    assert!(matches!(result, Err(ConfigError::NonUnicodeEnvironment {
        name, component: EnvironmentVariableComponent::Value
    }) if name == "PORT"));
}

#[cfg(unix)]
#[test]
fn non_unicode_application_arguments_after_terminator_are_not_parsed() {
    use std::{ffi::OsString, os::unix::ffi::OsStringExt};
    let loaded = ConfigLoader::new(Config { port: 3000 })
        .args(ArgsSource::from_os_args([
            OsString::from("app"),
            OsString::from("--"),
            OsString::from_vec(vec![0xff]),
        ]))
        .load()
        .unwrap();
    assert_eq!(loaded.port, 3000);
}

#[cfg(all(unix, feature = "toml"))]
#[test]
fn config_file_arguments_preserve_non_unicode_paths() {
    use std::{ffi::OsString, os::unix::ffi::OsStringExt};
    let dir = tempfile::tempdir().unwrap();
    let path = dir
        .path()
        .join(OsString::from_vec(b"config-\xff.toml".to_vec()));
    std::fs::write(&path, "port = 4000").unwrap();
    let mut joined = OsString::from("--config=");
    joined.push(&path);
    for argv in [
        vec!["app".into(), "--config".into(), path.into_os_string()],
        vec!["app".into(), joined],
    ] {
        let loaded = ConfigLoader::new(Config { port: 3000 })
            .args(ArgsSource::from_os_args(argv))
            .load()
            .unwrap();
        assert_eq!(loaded.port, 4000);
    }
}

#[cfg(feature = "clap")]
mod cli {
    #[cfg(any(feature = "schema", all(unix, feature = "toml")))]
    use super::*;
    use clap::Parser;
    #[derive(Parser)]
    struct Cli {
        #[command(flatten)]
        config: tier::TierCli,
    }

    #[cfg(all(unix, feature = "toml"))]
    #[test]
    fn clap_to_args_source_preserves_non_unicode_paths() {
        use std::{ffi::OsString, os::unix::ffi::OsStringExt};
        let dir = tempfile::tempdir().unwrap();
        let path = dir
            .path()
            .join(OsString::from_vec(b"config-\xff.toml".to_vec()));
        std::fs::write(&path, "port = 4000").unwrap();
        let cli = Cli::parse_from([
            OsString::from("app"),
            OsString::from("--config"),
            path.into_os_string(),
        ]);
        let loaded = cli
            .config
            .apply(ConfigLoader::new(Config { port: 3000 }))
            .load()
            .unwrap();
        assert_eq!(loaded.port, 4000);
    }

    #[cfg(feature = "schema")]
    #[test]
    fn schema_commands_work_before_required_configuration_exists() {
        #[derive(Debug, Deserialize, schemars::JsonSchema)]
        #[allow(dead_code)]
        struct Required {
            token: String,
        }
        impl tier::TierMetadata for Required {
            fn metadata() -> tier::ConfigMetadata {
                tier::ConfigMetadata::new()
            }
        }
        assert!(
            ConfigLoader::<Required>::from_value(serde_json::json!({}))
                .load()
                .is_err()
        );
        for command in [
            "--print-config-schema",
            "--print-env-docs",
            "--print-config-example",
        ] {
            let cli = Cli::parse_from(["app", command]);
            let output = cli.config.render_schema::<Required>().unwrap();
            assert!(output.contains("token"));
        }
        let cli = Cli::parse_from(["app", "--print-config"]);
        assert!(cli.config.render_schema::<Required>().is_none());
    }
}
