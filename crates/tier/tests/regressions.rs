#![allow(clippy::expect_used, clippy::panic, clippy::unwrap_used)]

use std::sync::{
    Arc,
    atomic::{AtomicUsize, Ordering},
};

use serde::{Deserialize, Serialize};
use serde_json::json;
use tier::{
    ArgsSource, ConfigError, ConfigLoader, ConfigMetadata, EnvDecoder, EnvSource, FieldMetadata,
    Layer, MergeStrategy, ReloadEvent, ReloadHandle,
};

#[derive(Debug, Serialize, Deserialize)]
struct NumberConfig {
    value: u32,
}

#[cfg(any(feature = "toml", feature = "yaml"))]
#[test]
fn non_finite_file_numbers_are_not_implicit_nulls() {
    let dir = tempfile::tempdir().unwrap();
    for (filename, content) in [
        #[cfg(feature = "toml")]
        ("bad.toml", "items = [{ ratio = nan }]"),
        #[cfg(feature = "toml")]
        ("bad.toml", "items = [{ ratio = -inf }]"),
        #[cfg(feature = "yaml")]
        ("bad.yaml", "items: [{ratio: .nan}]"),
        #[cfg(feature = "yaml")]
        ("bad.yaml", "items: [{ratio: .inf}]"),
    ] {
        let path = dir.path().join(filename);
        std::fs::write(&path, content).unwrap();
        let result = ConfigLoader::new(json!({})).file(&path).load();
        assert!(
            matches!(&result, Err(ConfigError::ParseFile { path: file, location: Some(_), message, .. })
            if *file == path && message.contains("finite")),
            "{content}: {result:?}"
        );
    }
}

#[cfg(feature = "toml")]
#[test]
fn toml_dates_and_finite_values_keep_their_representation() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("values.toml");
    let content = "date = 2026-01-01T12:00:00.123Z\nitems = ['nan', -2, 1.25, true]";
    std::fs::write(&path, content).unwrap();
    let loaded = ConfigLoader::new(json!({})).file(path).load().unwrap();
    let expected = toml::from_str::<toml::Value>(content).unwrap();
    assert_eq!(loaded.into_inner(), serde_json::to_value(expected).unwrap());
}

#[cfg(feature = "yaml")]
#[test]
fn yaml_distinguishes_null_strings_and_numbers_and_rejects_duplicate_keys() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("values.yaml");
    std::fs::write(&path, "items: [null, '.nan', 1.25, true, {01: 7}]").unwrap();
    let loaded = ConfigLoader::new(json!({})).file(&path).load().unwrap();
    assert_eq!(
        loaded.into_inner(),
        json!({"items": [null, ".nan", 1.25, true, {"01": 7}]})
    );

    std::fs::write(&path, "items: [{ratio: 1, ratio: 2}]").unwrap();
    assert!(matches!(ConfigLoader::new(json!({})).file(path).load(),
        Err(ConfigError::ParseFile { message, .. }) if message.contains("duplicate")));
}

#[test]
fn duplicate_keys_in_json_inputs_are_rejected_before_merging() {
    let raw = r#"[{"id":1,"\u0069d":2}]"#;
    let loader = || ConfigLoader::new(json!({"items": []}));
    let arg = format!("--set=items={raw}");
    assert!(matches!(loader().args(ArgsSource::from_args([arg])).load(),
        Err(ConfigError::InvalidArg { message, .. }) if message.contains("duplicate")));
    assert!(
        matches!(loader().env(EnvSource::from_pairs([("ITEMS", raw)])).load(),
        Err(ConfigError::InvalidEnv { message, .. }) if message.contains("duplicate"))
    );
    #[cfg(feature = "json")]
    {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("values.json");
        std::fs::write(&path, format!(r#"{{"items":{raw}}}"#)).unwrap();
        assert!(matches!(loader().file(path).load(),
            Err(ConfigError::ParseFile { message, location: Some(_), .. }) if message.contains("duplicate")));
    }
}

#[test]
fn explicit_json_preserves_the_downstream_number_representation() {
    let raw = r#"[1.25,1.23456789123456789,18446744073709551618,{"text":"1e5"}]"#;
    let loaded = ConfigLoader::new(json!({}))
        .env(EnvSource::from_pairs([("ITEMS", raw)]))
        .load()
        .unwrap();
    assert_eq!(
        loaded.config()["items"],
        serde_json::from_str::<serde_json::Value>(raw).unwrap()
    );
}

#[test]
fn unique_items_compares_the_decimal_digits_retained_by_serde_json() {
    let check = |raw: &str| {
        ConfigLoader::new(json!({}))
            .metadata(ConfigMetadata::from_fields([
                FieldMetadata::new("ids").unique_items()
            ]))
            .env(EnvSource::from_pairs([("IDS", raw)]))
            .load()
    };
    for pair in ["[1,1.00]", "[-0.0,0]", "[1e-10,10e-11]"] {
        assert!(
            matches!(check(pair), Err(ConfigError::Validation { .. })),
            "{pair}"
        );
    }
    if serde_json::Number::from_u128(u128::MAX).is_some() {
        for pair in [
            "[1,1.00000000000000000001]",
            "[-1,-1.00000000000000000001]",
            "[0,1e-400]",
            "[1e400,2e400]",
        ] {
            assert!(check(pair).is_ok(), "{pair}");
        }
        for pair in [
            "[1e400,10e399]",
            "[1e-400,10e-401]",
            "[1e100,10e99]",
            "[1000000000000000100,1.0000000000000001e18]",
        ] {
            assert!(
                matches!(check(pair), Err(ConfigError::Validation { .. })),
                "{pair}"
            );
        }
    }
}

#[test]
fn wide_integers_remain_distinct_and_use_exact_multiples() {
    // A downstream dependency can enable serde_json/arbitrary_precision.
    let max = if serde_json::Number::from_u128(u128::MAX).is_some() {
        u128::MAX
    } else {
        u128::from(u64::MAX)
    };
    let input = json!({"ids": [max, max - 1], "even": max - 1, "odd": max});
    let result = ConfigLoader::new(input)
        .metadata(ConfigMetadata::from_fields([
            FieldMetadata::new("ids").unique_items(),
            FieldMetadata::new("even").multiple_of(2.0),
            FieldMetadata::new("odd").multiple_of(3),
        ]))
        .load();
    assert!(result.is_ok(), "{result:?}");
    if max == u128::MAX {
        for (last, valid) in [(2, true), (3, false)] {
            let number = format!("1{}{last}", "0".repeat(80));
            let result = ConfigLoader::new(json!({}))
                .metadata(ConfigMetadata::from_fields([FieldMetadata::new(
                    "values.*",
                )
                .multiple_of(2)]))
                .env(EnvSource::from_pairs([("VALUES", format!("[{number}]"))]))
                .load();
            assert_eq!(result.is_ok(), valid, "{number}: {result:?}");
        }
    }
}

#[test]
fn aliases_to_indexed_fields_patch_only_the_named_elements() {
    for strategy in [
        MergeStrategy::Merge,
        MergeStrategy::Replace,
        MergeStrategy::Append,
    ] {
        let metadata = ConfigMetadata::from_fields([
            FieldMetadata::new("services").merge_strategy(strategy),
            FieldMetadata::new("services[1].port").alias("legacy_port"),
            FieldMetadata::new("services.0.tls").alias("legacy_tls"),
        ]);
        let loaded = ConfigLoader::new(json!({
            "services": [{"name": "a"}, {"name": "b", "port": 42}, {"name": "c"}]
        }))
        .metadata(metadata)
        .layer(Layer::custom("legacy", json!({"legacy_port": 80, "legacy_tls": null})).unwrap())
        .load()
        .unwrap();
        assert_eq!(loaded.report().traces()["services.2"].len(), 1);
        assert_eq!(loaded.report().traces()["services.1.name"].len(), 1);
        assert_eq!(
            loaded.config(),
            &json!({
                "services": [{"name": "a", "tls": null}, {"name": "b", "port": 80}, {"name": "c"}]
            })
        );
    }
}

#[test]
fn sparse_placeholders_do_not_trigger_alias_writes() {
    let loader = || {
        ConfigLoader::new(json!({"ports": [10, 20]})).metadata(ConfigMetadata::from_fields([
            FieldMetadata::new("server.primary").alias("ports[0]"),
        ]))
    };
    for loader in [
        loader().args(ArgsSource::from_args(["--set=ports[1]=30"])),
        loader().env(EnvSource::from_pairs([("PORT", "30")]).with_alias("PORT", "ports[1]")),
    ] {
        let loaded = loader.load().unwrap();
        assert_eq!(loaded.config()["server"]["primary"], 10);
        assert_eq!(loaded.report().traces()["server.primary"].len(), 1);
    }
}

#[test]
fn whole_array_aliases_keep_their_merge_strategy() {
    for (strategy, expected) in [
        (MergeStrategy::Merge, json!([{"port": 80}])),
        (MergeStrategy::Append, json!([{"port": 42}, {"port": 80}])),
    ] {
        let loaded = ConfigLoader::new(json!({"services": [{"port": 42}]}))
            .metadata(ConfigMetadata::from_fields([
                FieldMetadata::new("services")
                    .alias("servers")
                    .merge_strategy(strategy),
                FieldMetadata::new("services.*.port").alias("services.*.old_port"),
            ]))
            .layer(Layer::custom("legacy", json!({"servers": [{"old_port": 80}]})).unwrap())
            .load()
            .unwrap();
        assert_eq!(loaded.config()["services"], expected);
    }
}

#[test]
fn array_aliases_cannot_reuse_elements_below_a_whole_array_write() {
    let result = ConfigLoader::new(json!({"services": [{"ports": [42]}]}))
        .metadata(ConfigMetadata::from_fields([FieldMetadata::new(
            "services.*.ports[1]",
        )
        .alias("services.*.backup")]))
        .layer(Layer::custom("legacy", json!({"services": [{"backup": 80}]})).unwrap())
        .load();
    assert!(
        matches!(result, Err(ConfigError::MetadataInvalid { path, .. }) if path == "services.0.ports.1")
    );
}

#[test]
fn array_aliases_check_for_gaps_inside_complete_documents() {
    let metadata = ConfigMetadata::from_fields([FieldMetadata::new("ports[2]").alias("backup")]);
    for loader in [
        ConfigLoader::new(json!({"backup": 80})),
        ConfigLoader::new(json!({"ports": [42]})).normalizer("insert", |value| {
            value["backup"] = json!(80);
            Ok::<_, String>(())
        }),
        ConfigLoader::new(json!({}))
            .layer(Layer::custom("legacy", json!({"ports": [42], "backup": 80})).unwrap()),
    ] {
        let result = loader.metadata(metadata.clone()).load();
        assert!(
            matches!(result, Err(ConfigError::MetadataInvalid { path, .. }) if path == "ports.2")
        );
    }
}

#[test]
fn indexed_aliases_cannot_create_sparse_arrays() {
    let result = ConfigLoader::new(json!({"services": []}))
        .metadata(ConfigMetadata::from_fields([FieldMetadata::new(
            "services[1].port",
        )
        .alias("legacy_port")]))
        .layer(Layer::custom("legacy", json!({"legacy_port": 80})).unwrap())
        .load();
    assert!(
        matches!(&result, Err(ConfigError::MetadataInvalid { path, .. }) if path == "services.1"),
        "{result:?}"
    );
}

#[test]
fn metadata_cannot_turn_an_ignored_override_into_a_known_field() {
    let loader = || {
        ConfigLoader::new(NumberConfig { value: 1 })
            .metadata(ConfigMetadata::from_fields([
                FieldMetadata::new("vaule").doc("typo"),
                FieldMetadata::new("*").doc("all fields"),
            ]))
            .args(ArgsSource::from_args(["--set=vaule=2"]))
    };
    let error = loader().load().unwrap_err();
    let ConfigError::UnknownFields { fields } = error else {
        panic!("{error}")
    };
    assert_eq!(fields[0].path, "vaule");
    assert_eq!(fields[0].suggestion.as_deref(), Some("value"));
    let warned = loader().warn_unknown_fields().load().unwrap();
    assert_eq!(warned.report().warnings().len(), 1);
    assert_eq!(loader().allow_unknown_fields().load().unwrap().value, 1);
}

#[test]
fn serialization_only_defaults_do_not_authorize_ignored_external_writes() {
    #[derive(Debug, Serialize, Deserialize)]
    struct Config {
        #[serde(skip_deserializing)]
        generated: String,
    }
    let loader = || {
        ConfigLoader::new(Config {
            generated: "default".into(),
        })
    };
    loader().load().unwrap();
    for key in ["GENERATED", "GENRATED"] {
        let result = loader()
            .env(EnvSource::from_pairs([(key, "external")]))
            .load();
        assert!(matches!(result, Err(ConfigError::UnknownFields { fields })
            if fields[0].path == key.to_lowercase() && fields[0].suggestion.is_none()));
    }
}

#[test]
fn partial_metadata_does_not_turn_type_errors_into_unknown_fields() {
    for loader in [
        ConfigLoader::new(NumberConfig { value: 0 }),
        ConfigLoader::from_value(json!({})).warn_unknown_fields(),
    ] {
        let error = loader
            .metadata(ConfigMetadata::from_fields([FieldMetadata::new("other")]))
            .env(EnvSource::from_pairs([("APP_VALUE", "bad")]).prefix("APP"))
            .load()
            .unwrap_err();
        assert!(
            matches!(&error, ConfigError::Deserialize { path, provenance: Some(source), .. }
            if path == "value" && source.name == "APP_VALUE"),
            "{error}"
        );
    }
}

#[test]
fn wildcard_metadata_matches_map_keys_containing_literal_asterisks() {
    let metadata = ConfigMetadata::from_fields([FieldMetadata::new("weights.*").min(1)]);
    let result = ConfigLoader::new(json!({"weights": {"a*b": 0}}))
        .metadata(metadata.clone())
        .load();
    assert!(matches!(result, Err(ConfigError::Validation { .. })));
    assert_eq!(metadata.field("weights.a*b").unwrap().path(), "weights.*");
}

#[test]
fn prefixing_does_not_promote_an_empty_child_alias_to_the_parent() {
    for alias in ["", "."] {
        for parents in [vec![], vec!["legacy".to_owned()]] {
            let metadata = tier::metadata::prefixed_metadata(
                "server",
                parents,
                ConfigMetadata::from_fields([FieldMetadata::new("port").alias(alias)]),
            );
            assert!(matches!(
                metadata.alias_overrides(),
                Err(ConfigError::MetadataInvalid { .. })
            ));
        }
    }
}

#[test]
fn decoder_registrations_are_checked_even_without_environment_sources() {
    let loader = || ConfigLoader::new(json!({"labels": {"0": []}}));
    for invalid in [
        loader().env_decoder("labels[", EnvDecoder::Csv),
        loader().env_decoder_with("labels[0]", |_| panic!("no input to decode")),
    ] {
        assert!(matches!(
            invalid.load(),
            Err(ConfigError::MetadataInvalid { .. })
        ));
    }
    let result = loader()
        .metadata(ConfigMetadata::from_fields([
            FieldMetadata::new("labels").alias("old")
        ]))
        .env_decoder("old", EnvDecoder::Csv)
        .env_decoder("labels", EnvDecoder::Whitespace)
        .load();
    assert!(matches!(result, Err(ConfigError::MetadataConflict { .. })));
}

#[test]
fn sensitive_deserialization_errors_and_reload_events_do_not_expose_input() {
    let calls = Arc::new(AtomicUsize::new(0));
    let handle = ReloadHandle::new(move || {
        let value = if calls.fetch_add(1, Ordering::SeqCst) == 0 {
            "7"
        } else {
            "private-credential"
        };
        ConfigLoader::new(NumberConfig { value: 0 })
            .secret_path("value")
            .env(EnvSource::from_pairs([("APP_VALUE", value)]).prefix("APP"))
            .load()
    })
    .unwrap();
    let events = handle.subscribe();
    let error = handle.reload().unwrap_err();
    assert!(
        matches!(&error, ConfigError::Deserialize { path, provenance: Some(_), .. } if path == "value")
    );
    assert!(!error.to_string().contains("private-credential"));
    assert!(!format!("{error:?}").contains("private-credential"));
    assert!(error.to_string().contains("redacted"));
    assert!(!handle.last_error().unwrap().contains("private-credential"));
    let event = events.try_recv().unwrap();
    assert!(matches!(event, ReloadEvent::Rejected(_)));
    assert!(!format!("{event:?}").contains("private-credential"));
    assert_eq!(handle.snapshot().config().value, 7);
}

#[test]
fn ordinary_deserialization_errors_keep_their_details() {
    let error = ConfigLoader::new(NumberConfig { value: 0 })
        .env(EnvSource::from_pairs([("APP_VALUE", "not-a-number")]).prefix("APP"))
        .load()
        .unwrap_err();
    assert!(error.to_string().contains("not-a-number"));
    assert!(error.to_string().contains("expected u32"));
}

#[test]
fn secret_ancestor_and_wildcard_paths_redact_deserialization_errors() {
    #[derive(Debug, Serialize, Deserialize)]
    struct Nested {
        items: Vec<NumberConfig>,
    }
    for path in ["items", "items.*.value", "items[0].value"] {
        let error = ConfigLoader::new(Nested {
            items: vec![NumberConfig { value: 1 }],
        })
        .secret_path(path)
        .args(ArgsSource::from_args([
            "app",
            "--set",
            "items[0].value=private-credential",
        ]))
        .load()
        .unwrap_err();
        assert!(
            !error.to_string().contains("private-credential"),
            "{path}: {error}"
        );
    }
}

fn append_metadata(path: &str) -> ConfigMetadata {
    ConfigMetadata::from_fields([FieldMetadata::new(path).merge_strategy(MergeStrategy::Append)])
}

#[test]
fn empty_appends_do_not_fabricate_array_slots_in_history() {
    let loaded = ConfigLoader::new(json!({"values": [1, 2]}))
        .metadata(append_metadata("values"))
        .layer(Layer::custom("empty", json!({"values": []})).unwrap())
        .load()
        .unwrap();
    assert_eq!(loaded.config()["values"], json!([1, 2]));
    let traces = loaded.report().traces();
    assert_eq!(traces["values"].last().unwrap().value, json!([]));
    assert_eq!(traces[""].last().unwrap().value, json!({"values": []}));
}

#[test]
fn appended_secrets_are_redacted_in_every_trace_at_the_destination_index() {
    let loaded = ConfigLoader::new(json!({"values": ["public"]}))
        .metadata(append_metadata("values"))
        .secret_path("values[1]")
        .layer(Layer::custom("first-append", json!({"values": ["private-credential"]})).unwrap())
        .layer(Layer::custom("second-append", json!({"values": ["another-public"]})).unwrap())
        .load()
        .unwrap();
    let report = loaded.report();
    assert_eq!(
        report.redacted_final_value(),
        &json!({"values": ["public", "***redacted***", "another-public"]})
    );
    assert!(!format!("{report:?}").contains("private-credential"));
    assert!(
        !serde_json::to_value(report.audit_report())
            .unwrap()
            .to_string()
            .contains("private-credential")
    );
    assert_eq!(report.traces()["values.0"].len(), 1);
    assert_eq!(report.traces()["values.1"][0].source.name, "first-append");
    assert_eq!(report.traces()["values.1"][0].value, "***redacted***");
    assert_eq!(report.traces()["values.2"][0].source.name, "second-append");
}

#[test]
fn appends_within_indexed_patches_align_nested_secret_traces() {
    let loaded = ConfigLoader::new(json!({"groups": [{"values": ["public"]}]}))
        .metadata(append_metadata("groups.*.values"))
        .secret_path("groups[0].values[1]")
        .args(ArgsSource::from_args([
            "app",
            "--set",
            r#"groups[0].values=["private-credential"]"#,
        ]))
        .load()
        .unwrap();
    assert!(!format!("{:?}", loaded.report()).contains("private-credential"));
    assert_eq!(
        loaded.report().traces()["groups.0.values"]
            .last()
            .unwrap()
            .value,
        json!([null, "***redacted***"])
    );
}

#[derive(Debug, Serialize, Deserialize)]
struct StringConfig {
    value: Option<String>,
}

#[test]
fn explicit_json_overrides_do_not_inherit_env_coercion() {
    let loaded = ConfigLoader::new(StringConfig { value: None })
        .env(EnvSource::from_pairs([("APP_VALUE", "abc")]).prefix("APP"))
        .args(ArgsSource::from_args(["app", "--set", r#"value="null""#]))
        .load()
        .unwrap();
    assert_eq!(loaded.config().value.as_deref(), Some("null"));
}

#[test]
fn replacing_parent_containers_clears_descendant_coercion() {
    #[derive(Debug, Serialize, Deserialize)]
    struct Nested {
        nested: StringConfig,
    }
    let loaded = ConfigLoader::new(Nested {
        nested: StringConfig { value: None },
    })
    .env(EnvSource::from_pairs([("APP_NESTED__VALUE", "abc")]).prefix("APP"))
    .args(ArgsSource::from_args([
        "app",
        "--set",
        r#"nested={"value":"null"}"#,
    ]))
    .load()
    .unwrap();
    assert_eq!(loaded.config().nested.value.as_deref(), Some("null"));
}

#[test]
fn replacing_array_in_same_arg_layer_clears_previous_element_coercion() {
    #[derive(Debug, Serialize, Deserialize)]
    struct Strings {
        values: Vec<Option<String>>,
    }
    let loaded = ConfigLoader::new(Strings { values: vec![None] })
        .args(ArgsSource::from_args([
            "app",
            "--set",
            "values[0]=abc",
            "--set",
            r#"values=["null"]"#,
        ]))
        .load()
        .unwrap();
    assert_eq!(loaded.config().values, vec![Some("null".to_owned())]);
}

#[derive(Debug, Serialize, Deserialize)]
struct Numbers {
    values: Vec<Option<u32>>,
}

#[test]
fn consecutive_csv_appends_coerce_all_destination_elements() {
    let loaded = ConfigLoader::new(Numbers {
        values: vec![Some(7)],
    })
    .metadata(append_metadata("values"))
    .env_decoder("values", EnvDecoder::Csv)
    .env(EnvSource::from_pairs([("APP_VALUES", "8,9")]).prefix("APP"))
    .env(EnvSource::from_pairs([("APP_VALUES", "10,11")]).prefix("APP"))
    .load()
    .unwrap();
    assert_eq!(
        loaded.config().values,
        vec![Some(7), Some(8), Some(9), Some(10), Some(11)]
    );
}

#[test]
fn patch_writes_validate_keys_before_claiming_a_path() {
    let mut builder = tier::patch::PatchLayerBuilder::new(tier::SourceKind::Custom, "settings");
    assert!(builder.insert_value("group.*.key", json!("bad")).is_err());
    assert!(matches!(
        builder.insert_value("group", json!({"nested":{"bad.key":true}})),
        Err(ConfigError::InvalidPathKey { path, key, .. }) if path == "group.nested" && key == "bad.key"
    ));
    builder.insert_value("group", json!({"good":true})).unwrap();
    let loaded = ConfigLoader::new(json!({}))
        .layer(builder.finish())
        .load()
        .unwrap();
    assert_eq!(loaded.config(), &json!({"group":{"good":true}}));
}

struct SetName(&'static str);

impl tier::TierPatch for SetName {
    fn write_layer(
        &self,
        builder: &mut tier::patch::PatchLayerBuilder,
        _: &str,
    ) -> Result<(), ConfigError> {
        builder.insert_value(self.0, json!("updated"))
    }
}

#[test]
fn child_overrides_initialize_absent_optional_containers() {
    #[derive(Debug, Default, Serialize, Deserialize)]
    struct App {
        server: Option<NumberConfig>,
        ports: Option<Vec<u16>>,
        names: Vec<Option<Vec<String>>>,
    }
    let loaded = ConfigLoader::new(App {
        names: vec![None],
        ..App::default()
    })
    .patch("change", &SetName("names[0][0]"))
    .unwrap()
    .env(EnvSource::from_pairs([("PORT", "8080")]).with_alias("PORT", "ports[0]"))
    .args(ArgsSource::from_args(["app", "--set", "server.value=17"]))
    .load()
    .unwrap();
    assert_eq!(loaded.server.as_ref().unwrap().value, 17);
    assert_eq!(loaded.ports.as_deref(), Some([8080].as_slice()));
    assert_eq!(loaded.names[0].as_ref().unwrap()[0], "updated");
}

#[test]
fn deferred_patches_resolve_aliases_before_choosing_array_indices() {
    let loader = || {
        ConfigLoader::new(json!({"app":{"rows":[{"name":"first"},{"name":"second","id":2}]}}))
            .metadata(ConfigMetadata::from_fields([
                FieldMetadata::new("app.rows").alias("people"),
                FieldMetadata::new("app.rows[1].name")
                    .alias("app.rows[1].old_name")
                    .alias("secondary"),
            ]))
    };
    for path in ["people.01.old_name", "people[1].name", "secondary"] {
        for config in [
            loader().patch("change", &SetName(path)),
            loader().args_patch(&SetName(path)),
        ] {
            let loaded = config.unwrap().load().unwrap();
            assert_eq!(
                loaded.config()["app"]["rows"],
                json!([{"name":"first"},{"name":"updated","id":2}]),
                "{path}"
            );
            assert_eq!(loaded.report().traces()["app.rows.0.name"].len(), 1);
        }
    }
}

#[test]
fn deferred_patches_reject_brackets_under_aliased_maps() {
    let result = ConfigLoader::new(json!({"app":{"labels":{"0":"single","00":"double"}}}))
        .metadata(ConfigMetadata::from_fields([FieldMetadata::new(
            "app.labels",
        )
        .alias("labels")]))
        .patch("change", &SetName("labels[0]"))
        .unwrap()
        .load();
    assert!(
        matches!(result, Err(ConfigError::InvalidPatch { .. })),
        "{result:?}"
    );
}

#[test]
fn replacing_a_parent_does_not_supply_missing_nested_array_indices() {
    let defaults = json!({"groups":[{"items":[1,2,3]}]});
    for strategy in [MergeStrategy::Merge, MergeStrategy::Append] {
        let result = ConfigLoader::new(defaults.clone())
            .metadata(ConfigMetadata::from_fields([
                FieldMetadata::new("groups").merge_strategy(strategy)
            ]))
            .args(ArgsSource::from_args([
                "app",
                "--set",
                "groups=[{}]",
                "--set",
                "groups[0].items[2]=new",
            ]))
            .load();
        assert!(
            matches!(result, Err(ConfigError::InvalidArg {message, ..}) if message.contains("requires index 0"))
        );
    }
}

#[test]
fn replacing_an_object_cannot_create_holes_in_its_child_arrays() {
    let result = ConfigLoader::new(json!({"group":{"items":[1,2,3]}}))
        .metadata(ConfigMetadata::from_fields([
            FieldMetadata::new("group").merge_strategy(MergeStrategy::Replace)
        ]))
        .env(EnvSource::from_pairs([("ITEM", "new")]).with_alias("ITEM", "group.items[2]"))
        .load();
    assert!(
        matches!(result, Err(ConfigError::InvalidEnv {message, ..}) if message.contains("requires index 0"))
    );
}

#[test]
fn explicit_nulls_in_a_replacement_count_as_written_indices() {
    let loaded = ConfigLoader::new(json!({"groups":[]}))
        .args(ArgsSource::from_args([
            "app",
            "--set",
            r#"groups=[{"items":[null]}]"#,
            "--set",
            "groups[0].items[1]=new",
        ]))
        .load()
        .unwrap();
    assert_eq!(loaded.config()["groups"][0]["items"], json!([null, "new"]));
}

#[test]
fn replacing_an_array_clears_coercion_from_earlier_env_arrays() {
    #[derive(Debug, Serialize, Deserialize)]
    struct Strings {
        values: Vec<Option<String>>,
    }
    let loaded = ConfigLoader::new(Strings { values: vec![] })
        .env_decoder("values", EnvDecoder::Csv)
        .env(EnvSource::from_pairs([("APP_VALUES", "abc,def")]).prefix("APP"))
        .args(ArgsSource::from_args([
            "app",
            "--set",
            r#"values=["null"]"#,
        ]))
        .load()
        .unwrap();
    assert_eq!(loaded.config().values, vec![Some("null".to_owned())]);
}

#[test]
fn nested_aliases_use_one_destination_for_decoding_and_redacted_history() {
    let loaded = ConfigLoader::new(json!({"old":{"legacy":{"key":["private-original"]}}}))
        .metadata(ConfigMetadata::from_fields([
            FieldMetadata::new("app").alias("old"),
            FieldMetadata::new("app.db").alias("app.legacy"),
            FieldMetadata::new("app.db.tokens")
                .alias("app.db.key")
                .secret(),
        ]))
        .env_decoder("app.db.tokens", EnvDecoder::Csv)
        .env(
            EnvSource::from_pairs([("TOKENS", "private-first,private-second")])
                .with_alias("TOKENS", "old.legacy.key"),
        )
        .load()
        .unwrap();
    assert_eq!(
        loaded.config(),
        &json!({"app":{"db":{"tokens":["private-first","private-second"]}}})
    );
    let explanation = loaded.report().explain("old.legacy.key").unwrap();
    assert_eq!(explanation.path, "app.db.tokens");
    assert_eq!(explanation.steps.len(), 2);
    assert!(explanation.redacted);
    assert!(!format!("{:?}", loaded.report()).contains("private-"));
}

#[test]
fn padded_array_aliases_share_environment_decoders_and_suppress_fallbacks() {
    let metadata =
        ConfigMetadata::from_fields(
            [FieldMetadata::new("users[0].ports").alias("users[0].legacy")],
        );
    for fallback in [false, true] {
        let mut pairs = vec![("PRIMARY", "a,b")];
        if fallback {
            pairs.push(("DEFAULT", "ignored"));
        }
        let loaded = ConfigLoader::new(json!({"users":[{"ports":[]}]}))
            .metadata(metadata.clone())
            .env_decoder("users[0].ports", EnvDecoder::Csv)
            .env(
                EnvSource::from_pairs(pairs)
                    .with_alias("PRIMARY", "users.00.legacy")
                    .with_fallback("DEFAULT", "users[0].ports"),
            )
            .load()
            .unwrap();
        assert_eq!(loaded.config()["users"][0]["ports"], json!(["a", "b"]));
        assert_eq!(
            loaded.report().traces()["users.0.ports"]
                .last()
                .unwrap()
                .source
                .name,
            "PRIMARY"
        );
    }
}

#[test]
fn padded_environment_aliases_use_the_sensitive_destination_for_errors() {
    let error = ConfigLoader::new(json!({"users":[{"token":{}}]}))
        .metadata(ConfigMetadata::from_fields([FieldMetadata::new(
            "users[0].token",
        )
        .alias("users[0].legacy")
        .secret()]))
        .env(
            EnvSource::from_pairs([("PRIMARY", "private-entry")]).with_alias_decoder(
                "PRIMARY",
                "users.00.legacy",
                EnvDecoder::KeyValueMap,
            ),
        )
        .load()
        .unwrap_err();
    assert!(!format!("{error:?}").contains("private-entry"));
    assert!(matches!(error, ConfigError::InvalidEnv {path, ..} if path == "users.0.token"));
}

#[test]
fn wildcard_parents_use_their_own_append_offsets_for_aliases() {
    let loaded = ConfigLoader::new(json!({"groups":{
        "one":{"items":[{}]}, "two":{"items":[]}, "three":{"items":[{}]}
    }}))
    .metadata(ConfigMetadata::from_fields([
        FieldMetadata::new("groups.*.items").merge_strategy(MergeStrategy::Append),
        FieldMetadata::new("groups.*.items[0].name").alias("groups.*.items[0].key"),
        FieldMetadata::new("groups.*.items[1].token")
            .alias("groups.*.items[1].key")
            .secret(),
        FieldMetadata::new("groups.three.items[1].title").alias("groups.three.items[1].key"),
    ]))
    .layer(
        Layer::custom(
            "append",
            json!({"groups":{
                "one":{"items":[{"key":"private-value"}]},
                "two":{"items":[{"key":"public"}]},
                "three":{"items":[{"key":"specific"}]}
            }}),
        )
        .unwrap(),
    )
    .load()
    .unwrap();
    assert_eq!(
        loaded.config()["groups"]["one"]["items"][1],
        json!({"token":"private-value"})
    );
    assert_eq!(
        loaded.config()["groups"]["two"]["items"][0],
        json!({"name":"public"})
    );
    assert_eq!(
        loaded.config()["groups"]["three"]["items"][1],
        json!({"title":"specific"})
    );
    assert!(!format!("{:?}", loaded.report()).contains("private-value"));
}

#[test]
fn outer_append_is_resolved_before_nested_wildcard_aliases() {
    let loaded = ConfigLoader::new(json!({"groups":[{}]}))
        .metadata(ConfigMetadata::from_fields([
            FieldMetadata::new("groups").merge_strategy(MergeStrategy::Append),
            FieldMetadata::new("groups[1].*.items[0].token")
                .alias("groups[1].*.items[0].key")
                .secret(),
        ]))
        .layer(
            Layer::custom(
                "append",
                json!({"groups":[{"one":{"items":[{"key":"private-value"}]}}]}),
            )
            .unwrap(),
        )
        .load()
        .unwrap();
    let path = "groups.1.one.items.0.token";
    assert_eq!(loaded.report().traces()[path][0].source.name, "append");
    assert!(!format!("{:?}", loaded.report()).contains("private-value"));
}

#[test]
fn appending_via_a_container_alias_respects_destination_field_aliases() {
    let loaded = ConfigLoader::new(json!({"groups":{"one":{"items":[{}]}}}))
        .metadata(ConfigMetadata::from_fields([
            FieldMetadata::new("groups").alias("legacy"),
            FieldMetadata::new("groups.*.items").merge_strategy(MergeStrategy::Append),
            FieldMetadata::new("groups.*.items[0].name").alias("groups.*.items[0].key"),
            FieldMetadata::new("groups.*.items[1].token")
                .alias("groups.*.items[1].key")
                .secret(),
        ]))
        .layer(
            Layer::custom(
                "append",
                json!({"legacy":{"one":{"items":[{"key":"private-value"}]}}}),
            )
            .unwrap(),
        )
        .load()
        .unwrap();
    assert_eq!(
        loaded.config()["groups"]["one"]["items"][1],
        json!({"token":"private-value"})
    );
    assert_eq!(
        loaded.report().traces()["groups.one.items.1.token"][0]
            .source
            .name,
        "append"
    );
    assert!(!format!("{:?}", loaded.report()).contains("private-value"));
}

#[test]
fn indexed_cli_edits_of_an_appended_array_use_the_destination_alias() {
    for path in ["groups[0].key", "groups.00.key"] {
        let loaded = ConfigLoader::new(json!({"groups":[{}], "other":[{}]}))
            .metadata(ConfigMetadata::from_fields([
                FieldMetadata::new("other").merge_strategy(MergeStrategy::Append),
                FieldMetadata::new("other[0].name").alias("other[0].key"),
                FieldMetadata::new("other[1].title").alias("other[1].key"),
                FieldMetadata::new("groups").merge_strategy(MergeStrategy::Append),
                FieldMetadata::new("groups[0].name").alias("groups[0].key"),
                FieldMetadata::new("groups[1].token")
                    .alias("groups[1].key")
                    .secret(),
            ]))
            .args(ArgsSource::from_args([
                "app",
                "--set",
                r#"groups=[{"key":"original"}]"#,
                "--set",
                &format!("{path}=private-value"),
                "--set",
                "other[0].key=public",
            ]))
            .load()
            .unwrap();
        assert_eq!(loaded.config()["other"], json!([{"name":"public"}]));
        assert_eq!(
            loaded.config()["groups"][1],
            json!({"token":"private-value"})
        );
        assert_eq!(
            loaded.report().traces()["groups.1.token"][0].source.name,
            format!("--set {path}")
        );
        assert!(!format!("{:?}", loaded.report()).contains("private-value"));
    }
}

#[test]
fn appended_aliases_follow_their_destination_in_both_values_and_reports() {
    let loaded = ConfigLoader::new(json!({"groups":[{}]}))
        .metadata(ConfigMetadata::from_fields([
            FieldMetadata::new("groups").merge_strategy(MergeStrategy::Append),
            FieldMetadata::new("groups[0].name").alias("groups[0].key"),
            FieldMetadata::new("groups[1].token")
                .alias("groups[1].key")
                .secret(),
        ]))
        .layer(Layer::custom("append", json!({"groups":[{"key":"private-value"}]})).unwrap())
        .load()
        .unwrap();
    assert_eq!(
        loaded.config()["groups"][1],
        json!({"token":"private-value"})
    );
    assert_eq!(
        loaded.report().traces()["groups.1.token"][0].source.name,
        "append"
    );
    assert!(!format!("{:?}", loaded.report()).contains("private-value"));
}

#[test]
fn appended_elements_resolve_nested_secrets_at_their_destination() {
    let loaded = ConfigLoader::new(json!({"groups":[{"items":{"00":"public"}}]}))
        .metadata(append_metadata("groups"))
        .secret_path("groups.1.items.00")
        .layer(Layer::custom("append", json!({"groups":[{"items":["private-value"]}]})).unwrap())
        .load()
        .unwrap();
    assert_eq!(loaded.config()["groups"][1]["items"][0], "private-value");
    assert_eq!(
        loaded.report().redacted_final_value()["groups"][0]["items"]["00"],
        "public"
    );
    assert!(!format!("{:?}", loaded.report()).contains("private-value"));
}

#[test]
fn appended_objects_do_not_invalidate_bracket_checks_on_prior_elements() {
    let loaded = ConfigLoader::new(json!({"groups":[{"items":[1]}]}))
        .metadata(append_metadata("groups").at_least_one_of(["groups[0].items[0]"]))
        .layer(Layer::custom("append", json!({"groups":[{"items":{"0":"object-key"}}]})).unwrap())
        .load()
        .unwrap();
    assert_eq!(loaded.config()["groups"][1]["items"]["0"], "object-key");
}

#[test]
fn environment_decoders_use_the_merged_array_index_after_append() {
    let loaded = ConfigLoader::new(json!({"groups":[{}]}))
        .metadata(append_metadata("groups"))
        .layer(Layer::custom("append", json!({"groups":[{"items":[{"ports":[]}]}]})).unwrap())
        .env_decoder("groups.1.items.00.ports", EnvDecoder::Csv)
        .env(EnvSource::from_pairs([("APP_GROUPS__1__ITEMS__0__PORTS", "a,b")]).prefix("APP"))
        .load()
        .unwrap();
    assert_eq!(
        loaded.config()["groups"][1]["items"][0]["ports"],
        json!(["a", "b"])
    );
}

#[test]
fn append_shape_contains_defaults_exactly_once() {
    let loaded = ConfigLoader::new(json!({"values": [{"0": "first"}]}))
        .metadata(append_metadata("values"))
        .layer(Layer::custom("append", json!({"values": [[1]]})).unwrap())
        .args(ArgsSource::from_args(["app", "--set", "values[1][0]=2"]))
        .load()
        .unwrap();
    assert_eq!(loaded.config(), &json!({"values": [{"0": "first"}, ["2"]]}));
}

#[test]
fn reload_diff_distinguishes_missing_and_null_fields_and_elements() {
    for (before, after, path) in [
        (json!({}), json!({"new": null}), "new"),
        (json!({"old": null}), json!({}), "old"),
        (json!({"items": []}), json!({"items": [null]}), "items.0"),
        (json!({"items": [null]}), json!({"items": []}), "items.0"),
    ] {
        let calls = AtomicUsize::new(0);
        let before_clone = before.clone();
        let after_clone = after.clone();
        let handle = ReloadHandle::new(move || {
            ConfigLoader::new(if calls.fetch_add(1, Ordering::SeqCst) == 0 {
                before_clone.clone()
            } else {
                after_clone.clone()
            })
            .load()
        })
        .unwrap();
        let summary = handle.reload_detailed().unwrap();
        assert!(summary.had_changes);
        assert!(summary.changed_paths.iter().any(|changed| changed == path));
        let change = summary
            .changes
            .iter()
            .find(|change| change.path == path)
            .unwrap();
        let pointer = format!("/{}", path.replace('.', "/"));
        assert_eq!(change.before, before.pointer(&pointer).cloned());
        assert_eq!(change.after, after.pointer(&pointer).cloned());
    }
}

#[cfg(feature = "derive")]
#[test]
fn typed_null_array_patch_clears_only_explicit_elements_and_can_extend_with_null() {
    #[derive(tier::TierPatch)]
    struct Clear {
        #[tier(path = "values[1]")]
        middle: tier::Patch<Option<u32>>,
        #[tier(path = "values[3]")]
        last: tier::Patch<Option<u32>>,
    }
    let patch = Clear {
        middle: tier::Patch::Set(None),
        last: tier::Patch::Set(None),
    };
    for deferred in [false, true] {
        let loader = ConfigLoader::new(Numbers {
            values: vec![Some(7), Some(8), Some(9)],
        });
        let loader = if deferred {
            loader.patch("clear", &patch).unwrap()
        } else {
            loader.layer(Layer::from_patch("clear", &patch).unwrap())
        };
        let loaded = loader.load().unwrap();
        assert_eq!(loaded.config().values, vec![Some(7), None, Some(9), None]);
        assert_eq!(
            loaded.report().traces()["values.1"].last().unwrap().value,
            json!(null)
        );
    }
}

#[cfg(feature = "derive")]
#[test]
fn documented_flattened_and_skipped_fields_derive_without_metadata_errors() {
    #[derive(Debug, Serialize, Deserialize, tier::TierConfig)]
    struct Inner {
        /// Listening port.
        port: u16,
    }
    #[derive(Debug, Serialize, Deserialize, tier::TierConfig)]
    struct Outer {
        /// Shared options.
        #[serde(flatten)]
        inner: Inner,
        /// Runtime cache.
        #[serde(skip)]
        cache: String,
    }
    let config = Outer {
        inner: Inner { port: 7 },
        cache: String::new(),
    };
    assert!(config.cache.is_empty());
    let metadata = <Outer as tier::TierMetadata>::metadata();
    assert!(metadata.fields().iter().any(|field| field.path() == "port"));
    assert!(
        !metadata
            .fields()
            .iter()
            .any(|field| field.path() == "cache")
    );
    ConfigLoader::new(config).metadata(metadata).load().unwrap();
}

#[test]
fn append_deprecations_use_destination_paths_without_warning_for_padding() {
    let loaded = ConfigLoader::new(json!({"values": ["old"]}))
        .metadata(ConfigMetadata::from_fields([
            FieldMetadata::new("values").merge_strategy(MergeStrategy::Append),
            FieldMetadata::new("values.0").deprecated("untouched-default"),
            FieldMetadata::new("values.1").deprecated("newly-appended"),
        ]))
        .layer(Layer::custom("append", json!({"values": ["new"]})).unwrap())
        .load()
        .unwrap();
    assert_eq!(loaded.report().warnings().len(), 1);
    let warning = loaded.report().warnings()[0].to_string();
    assert!(warning.contains("newly-appended"));
    assert!(!warning.contains("untouched-default"));
}

#[test]
fn csv_appends_inside_indexed_arrays_coerce_destination_paths() {
    #[derive(Debug, Serialize, Deserialize)]
    struct Groups {
        groups: Vec<Numbers>,
    }
    let loaded = ConfigLoader::new(Groups {
        groups: vec![Numbers {
            values: vec![Some(7)],
        }],
    })
    .metadata(append_metadata("groups.*.values"))
    .env_decoder("groups.*.values", EnvDecoder::Csv)
    .env(EnvSource::from_pairs([("APP_GROUPS__0__VALUES", "8,9")]).prefix("APP"))
    .load()
    .unwrap();
    assert_eq!(
        loaded.config().groups[0].values,
        vec![Some(7), Some(8), Some(9)]
    );
}

#[test]
fn parent_deserializer_errors_cannot_disclose_sensitive_descendants() {
    fn reject<'de, D: serde::Deserializer<'de>>(de: D) -> Result<serde_json::Value, D::Error> {
        let value = serde_json::Value::deserialize(de)?;
        Err(serde::de::Error::custom(format!("invalid object: {value}")))
    }
    #[derive(Debug, Serialize, Deserialize)]
    struct Parent {
        #[serde(deserialize_with = "reject")]
        nested: serde_json::Value,
    }
    let error = ConfigLoader::new(Parent {
        nested: json!({"password": "private-credential"}),
    })
    .secret_path("nested.password")
    .load()
    .unwrap_err();
    assert!(matches!(&error, ConfigError::Deserialize { path, .. } if path == "nested"));
    assert!(!error.to_string().contains("private-credential"));
}

fn replace_root() -> ConfigMetadata {
    ConfigMetadata::from_fields([FieldMetadata::new(".").merge_strategy(MergeStrategy::Replace)])
}

#[test]
fn replacing_the_root_discards_previous_override_conversions() {
    let loaded = ConfigLoader::new(StringConfig { value: None })
        .metadata(replace_root())
        .env(EnvSource::from_pairs([("APP_VALUE", "before")]).prefix("APP"))
        .args(ArgsSource::from_args(["app", "--set", r#"value="null""#]))
        .load()
        .unwrap();
    assert_eq!(loaded.config().value.as_deref(), Some("null"));
}

#[test]
fn replacing_the_root_does_not_use_discarded_indices_to_fill_gaps() {
    let result = ConfigLoader::new(json!({"values":[1,2], "old":true}))
        .metadata(replace_root())
        .args(ArgsSource::from_args(["app", "--set", "values[1]=updated"]))
        .load();
    assert!(
        matches!(result, Err(ConfigError::InvalidArg {message, ..}) if message.contains("index 0"))
    );
}
