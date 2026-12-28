#![allow(clippy::expect_used, clippy::panic, clippy::unwrap_used)]

use serde::{Deserialize, Serialize};
use serde_json::json;
use tier::{
    ArgsSource, ConfigError, ConfigLoader, ConfigMetadata, ConfigMigration, EnvSource,
    FieldMetadata, Layer, MigrationConflictPolicy, SourceKind,
};

#[derive(Debug, Serialize, Deserialize)]
struct VersionedNumber {
    version: u32,
    value: u32,
}

fn defaults() -> VersionedNumber {
    VersionedNumber {
        version: 1,
        value: 0,
    }
}

#[test]
fn renamed_overrides_follow_the_array_index_created_by_the_write() {
    #[derive(Debug, Deserialize)]
    struct Entry {
        port: u16,
    }
    #[derive(Debug, Deserialize)]
    struct Config {
        version: u32,
        items: Vec<Entry>,
    }

    for (defaults, target) in [
        (json!({}), "items.00.port"),
        (json!({"items": null}), "items.00.port"),
        (json!({"items": {}}), "items[00].port"),
    ] {
        let loaded = ConfigLoader::<Config>::from_value(defaults)
            .config_version("version", 1)
            .migration(ConfigMigration::rename("legacy", target, 1))
            .args(ArgsSource::from_args(["app", "--set", "legacy=9000"]))
            .load()
            .unwrap();
        assert_eq!(loaded.version, 1);
        assert_eq!(loaded.items[0].port, 9000);
        assert!(loaded.report().traces().contains_key("items.0.port"));
        assert_eq!(
            loaded.report().migrations()[0].to_path.as_deref(),
            Some("items.0.port")
        );
    }
}

#[test]
fn migration_writes_preserve_numeric_map_keys_and_create_optional_parents() {
    let loaded = ConfigLoader::new(json!({"legacy": 9000, "items": {}, "state": null}))
        .config_version("state.version", 1)
        .migration(ConfigMigration::rename("legacy", "items.00.port", 1))
        .load()
        .unwrap();
    assert_eq!(loaded.config()["state"]["version"], 1);
    assert_eq!(loaded.config()["items"]["00"]["port"], 9000);
    assert!(loaded.report().traces().contains_key("items.00.port"));
}

#[test]
fn migrated_subtrees_resolve_aliases_before_recording_source_history() {
    let loaded = ConfigLoader::new(json!({"old": {"key": "private-token", "name": "public"}}))
        .config_version("version", 2)
        .migration(ConfigMigration::rename("old", "auth", 1))
        .migration(ConfigMigration::rename(
            "auth.token",
            "credentials.token",
            2,
        ))
        .metadata(ConfigMetadata::from_fields([FieldMetadata::new(
            "auth.token",
        )
        .alias("auth.key")
        .secret()]))
        .load()
        .unwrap();
    assert_eq!(loaded.config()["credentials"]["token"], "private-token");
    assert_eq!(
        loaded.report().redacted_final_value()["auth"]["name"],
        "public"
    );
    assert!(loaded.report().traces().contains_key("auth.token"));
    assert!(!format!("{:?}", loaded.report()).contains("private-token"));
}

#[test]
fn migrated_array_indices_use_the_destination_secret_path_in_history() {
    let loaded = ConfigLoader::new(json!({"old": [{"token": "private-token"}]}))
        .config_version("version", 1)
        .secret_path("items.00.token")
        .migration(ConfigMigration::rename("old", "items", 1))
        .load()
        .unwrap();
    assert_eq!(loaded.config()["items"][0]["token"], "private-token");
    assert_eq!(
        loaded.report().redacted_final_value()["items"][0]["token"],
        "***redacted***"
    );
    assert!(!format!("{:?}", loaded.report()).contains("private-token"));
}

#[test]
fn checks_validate_indices_against_containers_created_by_migrations() {
    let load = |old| {
        ConfigLoader::new(json!({"old": old}))
            .config_version("version", 1)
            .migration(ConfigMigration::rename("old", "items", 1))
            .metadata(ConfigMetadata::new().exactly_one_of(["items[0].id", "items.00.id"]))
            .load()
    };
    assert!(matches!(
        load(json!({"0":{"id": 1}})),
        Err(ConfigError::MetadataInvalid { .. })
    ));
    load(json!([{"id": 1}])).unwrap();
}

#[test]
fn migrated_arrays_apply_source_policies_to_normalized_indices() {
    let result = ConfigLoader::new(json!({}))
        .env(EnvSource::from_pairs([("APP_OLD", r#"[{"id":1}]"#)]).prefix("APP"))
        .config_version("version", 1)
        .migration(ConfigMigration::rename("old", "items", 1))
        .metadata(ConfigMetadata::from_fields([FieldMetadata::new(
            "items.00.id",
        )
        .deny_sources([SourceKind::Environment])]))
        .load();
    assert!(
        matches!(result, Err(ConfigError::SourcePolicyViolation {path, ..}) if path == "items.0.id")
    );
}

#[test]
fn migration_paths_must_be_concrete_even_when_the_rule_is_inactive() {
    for migration in [
        ConfigMigration::remove("users.*.token", 1),
        ConfigMigration::rename("old", "users.*.token", 1),
    ] {
        let result = ConfigLoader::new(json!({"version": 1}))
            .config_version("version", 1)
            .migration(migration)
            .load();
        assert!(matches!(result, Err(ConfigError::MetadataInvalid { .. })));
    }
}

#[test]
fn rename_rejects_an_entire_array_element_even_if_the_array_is_missing() {
    for (defaults, target) in [
        (json!({"old":"legacy"}), "items[0]"),
        (json!({"old":"legacy"}), "items.0"),
        (json!({"old":"legacy", "items":null}), "items.0"),
        (json!({"old":"legacy", "items":{}}), "items[0]"),
    ] {
        let result = ConfigLoader::new(defaults)
            .config_version("version", 1)
            .migration(ConfigMigration::rename("old", target, 1))
            .load();
        assert!(matches!(result, Err(ConfigError::MetadataInvalid { .. })));
    }
    let loaded = ConfigLoader::new(json!({"old":"legacy", "items":{}}))
        .config_version("version", 1)
        .migration(ConfigMigration::rename("old", "items.0", 1))
        .load()
        .unwrap();
    assert_eq!(loaded.config()["items"], json!({"0":"legacy"}));
}

#[test]
fn config_versions_accept_bare_cli_and_environment_integers() {
    let cli = ConfigLoader::new(defaults())
        .config_version("version", 1)
        .args(ArgsSource::from_args(["app", "--set", "version=1"]))
        .load()
        .unwrap();
    let env = ConfigLoader::new(defaults())
        .config_version("version", 1)
        .env(EnvSource::from_pairs([("APP_VERSION", "1")]).prefix("APP"))
        .load()
        .unwrap();
    assert_eq!(cli.version, 1);
    assert_eq!(env.version, 1);
}

#[test]
fn bracket_version_paths_accept_bare_cli_integers() {
    let loaded = ConfigLoader::new(json!({"versions": [1]}))
        .config_version("versions[0]", 1)
        .args(ArgsSource::from_args(["app", "--set", "versions[0]=1"]))
        .load()
        .unwrap();
    assert_eq!(loaded.config()["versions"], json!([1]));
}

#[test]
fn config_versions_preserve_explicit_string_semantics() {
    let cli_error = ConfigLoader::new(defaults())
        .config_version("version", 1)
        .env(EnvSource::from_pairs([("APP_VERSION", "1")]).prefix("APP"))
        .args(ArgsSource::from_args(["app", "--set", r#"version="1""#]))
        .load()
        .unwrap_err();
    let layer_error = ConfigLoader::new(defaults())
        .config_version("version", 1)
        .layer(Layer::custom("typed", json!({"version": "1"})).unwrap())
        .load()
        .unwrap_err();
    assert!(matches!(
        cli_error,
        ConfigError::InvalidConfigVersion { .. }
    ));
    assert!(matches!(
        layer_error,
        ConfigError::InvalidConfigVersion { .. }
    ));
}

#[test]
fn coerced_config_versions_reject_invalid_ranges_and_future_versions() {
    for value in ["-1", "1.5", "4294967296", "18446744073709551616", "invalid"] {
        let error = ConfigLoader::new(defaults())
            .config_version("version", 1)
            .env(EnvSource::from_pairs([("APP_VERSION", value)]).prefix("APP"))
            .load()
            .unwrap_err();
        assert!(
            matches!(error, ConfigError::InvalidConfigVersion { .. }),
            "{value}: {error}"
        );
    }
    let error = ConfigLoader::new(defaults())
        .config_version("version", 1)
        .args(ArgsSource::from_args(["app", "--set", "version=2"]))
        .load()
        .unwrap_err();
    assert!(matches!(
        error,
        ConfigError::UnsupportedConfigVersion {
            found: 2,
            supported: 1,
            ..
        }
    ));
}

#[test]
fn chained_renames_preserve_scalar_coercion_and_original_source() {
    let loaded = ConfigLoader::new(defaults())
        .config_version("version", 1)
        .migration(ConfigMigration::rename("old", "intermediate", 1))
        .migration(ConfigMigration::rename("intermediate", "value", 1))
        .args(ArgsSource::from_args([
            "app",
            "--set",
            "version=0",
            "--set",
            "old=9",
        ]))
        .load()
        .unwrap();
    assert_eq!(loaded.value, 9);
    assert_eq!(loaded.report().migrations().len(), 2);
    let explanation = loaded.report().explain("value").unwrap();
    let step = explanation.steps.last().unwrap();
    assert_eq!(step.source.kind, SourceKind::Arguments);
    assert!(step.source.name.contains("old"));
}

#[test]
fn subtree_renames_preserve_environment_coercion() {
    #[derive(Debug, Serialize, Deserialize)]
    struct Number {
        count: u32,
    }
    #[derive(Debug, Serialize, Deserialize)]
    struct Config {
        version: u32,
        current: Number,
    }
    let loaded = ConfigLoader::new(Config {
        version: 1,
        current: Number { count: 0 },
    })
    .config_version("version", 1)
    .migration(ConfigMigration::rename("old", "current", 1))
    .env(EnvSource::from_pairs([("APP_VERSION", "0"), ("APP_OLD__COUNT", "9")]).prefix("APP"))
    .load()
    .unwrap();
    assert_eq!(loaded.current.count, 9);
    assert_eq!(
        loaded
            .report()
            .explain("current.count")
            .unwrap()
            .steps
            .last()
            .unwrap()
            .source
            .name,
        "APP_OLD__COUNT"
    );
}

#[test]
fn repeated_rename_targets_reject_explicit_migrated_values() {
    for second_version in [1, 2] {
        let error = ConfigLoader::new(defaults())
            .config_version("version", second_version)
            .migration(ConfigMigration::rename("a", "value", 1))
            .migration(ConfigMigration::rename("b", "value", second_version))
            .layer(Layer::custom("first", json!({"version": 0, "a": 1})).unwrap())
            .layer(Layer::custom("second", json!({"b": 2})).unwrap())
            .load()
            .unwrap_err();
        let ConfigError::MigrationConflict {
            from_path,
            to_path,
            provenance,
        } = error
        else {
            panic!("expected migration conflict");
        };
        assert_eq!(from_path, "b");
        assert_eq!(to_path, "value");
        assert_eq!(provenance.unwrap().name, "first");
    }
}

#[test]
fn keep_target_does_not_remove_the_parent_of_an_explicit_target() {
    let loaded = ConfigLoader::new(json!({}))
        .config_version("version", 1)
        .migration(ConfigMigration::rename_with_policy(
            "server",
            "server.port",
            1,
            MigrationConflictPolicy::KeepTarget,
        ))
        .migration(ConfigMigration::rename("server.port", "value", 1))
        .args(ArgsSource::from_args(["app", "--set", "server.port=9000"]))
        .load()
        .unwrap();
    assert_eq!(loaded.config()["value"], "9000");
    assert_eq!(loaded.report().migrations().len(), 1);
}

#[test]
fn repeated_rename_targets_apply_keep_and_overwrite_policies() {
    for (policy, value, source) in [
        (MigrationConflictPolicy::KeepTarget, 1, "first"),
        (MigrationConflictPolicy::OverwriteTarget, 2, "second"),
    ] {
        let loaded = ConfigLoader::new(defaults())
            .config_version("version", 1)
            .migration(ConfigMigration::rename("a", "value", 1))
            .migration(ConfigMigration::rename_with_policy("b", "value", 1, policy))
            .layer(Layer::custom("first", json!({"version": 0, "a": 1})).unwrap())
            .layer(Layer::custom("second", json!({"b": 2})).unwrap())
            .load()
            .unwrap();
        assert_eq!(loaded.value, value);
        assert_eq!(
            loaded
                .report()
                .explain("value")
                .unwrap()
                .steps
                .last()
                .unwrap()
                .source
                .name,
            source
        );
    }
}

#[test]
fn replacing_an_object_detects_previously_migrated_descendant_sources() {
    let error = ConfigLoader::new(json!({"version": 1, "current": {"value": 0}}))
        .config_version("version", 1)
        .migration(ConfigMigration::rename("old", "current.value", 1))
        .migration(ConfigMigration::rename("replacement", "current", 1))
        .layer(
            Layer::custom(
                "legacy",
                json!({"version": 0, "old": 9, "replacement": {"value": 2}}),
            )
            .unwrap(),
        )
        .load()
        .unwrap_err();
    assert!(
        matches!(error, ConfigError::MigrationConflict { to_path, .. } if to_path == "current")
    );
}

#[test]
fn rename_policies_keep_coercion_with_the_selected_value() {
    #[derive(Debug, Serialize, Deserialize)]
    struct Config {
        version: u32,
        value: Option<String>,
    }
    for (policy, expected) in [
        (MigrationConflictPolicy::KeepTarget, Some("null")),
        (MigrationConflictPolicy::OverwriteTarget, None),
    ] {
        let loaded = ConfigLoader::new(Config {
            version: 1,
            value: None,
        })
        .config_version("version", 1)
        .migration(ConfigMigration::rename_with_policy(
            "old", "value", 1, policy,
        ))
        .env(EnvSource::from_pairs([("APP_VERSION", "0"), ("APP_OLD", "null")]).prefix("APP"))
        .args(ArgsSource::from_args(["app", "--set", r#"value="null""#]))
        .load()
        .unwrap();
        assert_eq!(loaded.value.as_deref(), expected);
    }
    let loaded = ConfigLoader::new(Config {
        version: 1,
        value: None,
    })
    .config_version("version", 1)
    .migration(ConfigMigration::rename_with_policy(
        "old",
        "value",
        1,
        MigrationConflictPolicy::OverwriteTarget,
    ))
    .env(EnvSource::from_pairs([("APP_VERSION", "0"), ("APP_VALUE", "null")]).prefix("APP"))
    .args(ArgsSource::from_args(["app", "--set", r#"old="null""#]))
    .load()
    .unwrap();
    assert_eq!(loaded.value.as_deref(), Some("null"));
}

#[test]
fn removing_an_out_of_bounds_array_element_is_a_noop() {
    let loaded = ConfigLoader::new(json!({"version": 0, "values": [1, 2]}))
        .config_version("version", 1)
        .migration(ConfigMigration::remove("values[2]", 1))
        .load()
        .unwrap();
    assert_eq!(loaded.config()["values"], json!([1, 2]));
    assert!(loaded.report().migrations().is_empty());
}

#[test]
fn removing_array_elements_shifts_remaining_coercion_and_sources() {
    #[derive(Debug, Serialize, Deserialize)]
    struct Config {
        version: u32,
        values: Vec<u32>,
    }
    let loaded = ConfigLoader::new(Config {
        version: 1,
        values: vec![0, 0, 0],
    })
    .config_version("version", 1)
    .migration(ConfigMigration::remove("values[0]", 1))
    .args(ArgsSource::from_args([
        "app",
        "--set",
        "version=0",
        "--set",
        "values[0]=obsolete",
        "--set",
        "values[1]=9",
        "--set",
        "values[2]=10",
    ]))
    .load()
    .unwrap();
    assert_eq!(loaded.values, [9, 10]);
    let trace = loaded.report().explain("values[0]").unwrap();
    assert!(
        trace
            .steps
            .last()
            .unwrap()
            .source
            .name
            .contains("values[1]")
    );
    let error = ConfigLoader::new(Config {
        version: 1,
        values: vec![0, 0],
    })
    .config_version("version", 1)
    .migration(ConfigMigration::remove("values[0]", 1))
    .args(ArgsSource::from_args([
        "app",
        "--set",
        "version=0",
        "--set",
        "values[0]=9",
        "--set",
        r#"values[1]="10""#,
    ]))
    .load()
    .unwrap_err();
    assert!(matches!(error, ConfigError::Deserialize { .. }));
}

#[test]
fn array_removal_preserves_explicit_sources_for_later_conflict_checks() {
    let error = ConfigLoader::new(json!({"version": 1, "values": [{"value": 0}]}))
        .config_version("version", 1)
        .migration(ConfigMigration::remove("values[0]", 1))
        .migration(ConfigMigration::rename("old", "values[0].value", 1))
        .layer(
            Layer::custom(
                "legacy",
                json!({"version": 0, "old": 9, "values": [{"value": 1}, {"value": 2}]}),
            )
            .unwrap(),
        )
        .load()
        .unwrap_err();
    assert!(
        matches!(error, ConfigError::MigrationConflict { to_path, provenance: Some(source), .. } if to_path == "values.0.value" && source.name == "legacy")
    );
}

#[test]
fn migrated_secret_values_are_redacted_at_their_new_trace_paths() {
    let loaded = ConfigLoader::new(json!({"version": 1, "value": "default"}))
        .config_version("version", 1)
        .secret_path("old")
        .secret_path("value")
        .migration(ConfigMigration::rename("old", "value", 1))
        .layer(Layer::custom("legacy", json!({"version": 0, "old": "private-credential"})).unwrap())
        .load()
        .unwrap();
    assert!(!format!("{:?}", loaded.report()).contains("private-credential"));
    assert_eq!(
        loaded
            .report()
            .explain("value")
            .unwrap()
            .steps
            .last()
            .unwrap()
            .value,
        "***redacted***"
    );
}
