#![allow(clippy::expect_used, clippy::panic, clippy::unwrap_used, dead_code)]

use serde::{Deserialize, Serialize};
use serde_json::json;
use tier::{
    ArgsSource, ConfigError, ConfigLoader, ConfigMetadata, ConfigMigration, EnvDecoder, EnvSource,
    FieldMetadata, SourceKind,
};

#[test]
fn debugging_input_sources_omits_values_before_metadata_is_available() {
    let env = EnvSource::from_pairs([("APP_TOKEN", "private-value")]);
    let args = ArgsSource::from_args(["app", "--set", "token=private-value"]);
    for debug in [format!("{env:?}"), format!("{args:#?}")] {
        assert!(!debug.contains("private-value"));
    }
}

#[test]
fn argument_separator_cannot_be_consumed_as_a_flag_value() {
    for flag in ["--config", "--profile", "--set"] {
        let result = ConfigLoader::new(json!({}))
            .args(ArgsSource::from_args(["app", flag, "--", "--set", "a=b"]))
            .load();
        assert!(
            matches!(result, Err(ConfigError::MissingArgValue { flag: missing }) if missing == flag)
        );
    }
}

#[test]
fn replacing_an_array_resets_previous_index_claims() {
    let loaded = ConfigLoader::new(json!({"items": [{"key":"base"}]}))
        .args(ArgsSource::from_args([
            "app",
            "--set",
            "items[0].key=first",
            "--set",
            r#"items=[{"key":"reset"}]"#,
            "--set",
            "items[0].key=last",
        ]))
        .load()
        .unwrap();
    assert_eq!(loaded.config()["items"], json!([{"key":"last"}]));
}

#[test]
fn replacing_an_array_discards_the_previous_element_shapes() {
    let loaded = ConfigLoader::new(json!({"items": [42]}))
        .args(ArgsSource::from_args([
            "app",
            "--set",
            "items=[]",
            "--set",
            "items[0].key=first",
        ]))
        .load()
        .unwrap();
    assert_eq!(loaded.config()["items"], json!([{"key":"first"}]));
}

#[test]
fn wildcard_secrets_preserve_numeric_keys_and_normalize_only_array_indices() {
    let loaded = ConfigLoader::new(json!({"groups":{
        "a":{"items":[{"token":"private-array"}]},
        "b":{"items":{"00":{"token":"private-object"}, "0":{"token":"public"}}}
    }}))
    .secret_path("groups.*.items.00.token")
    .load()
    .unwrap();
    let groups = &loaded.report().redacted_final_value()["groups"];
    assert_eq!(groups["a"]["items"][0]["token"], "***redacted***");
    assert_eq!(groups["b"]["items"]["00"]["token"], "***redacted***");
    assert_eq!(groups["b"]["items"]["0"]["token"], "public");
    assert!(!format!("{:?}", loaded.report()).contains("private-"));
}

#[test]
fn wildcard_paths_keep_the_resolved_array_index_before_a_second_wildcard() {
    let loaded = ConfigLoader::new(json!({"groups": {
        "list": {"items": [{"users": [{"token":"one"}]}]},
        "map": {"items": {"0": {"users": [{"token":"two"}]}}}
    }}))
    .secret_path("groups.*.items.00.users.*.token")
    .load()
    .unwrap();
    let groups = &loaded.report().redacted_final_value()["groups"];
    assert_eq!(
        groups["list"]["items"][0]["users"][0]["token"],
        "***redacted***"
    );
    assert_eq!(groups["map"]["items"]["0"]["users"][0]["token"], "two");
}

#[test]
fn wildcard_aliases_keep_numeric_keys_distinct_from_padded_array_indices() {
    let fields = ConfigMetadata::from_fields([
        FieldMetadata::new("groups.*.items.00.name").alias("groups.*.items.00.old")
    ]);
    let loaded = ConfigLoader::new(json!({"groups": {
        "list":{"items":[{"old":"first"}]},
        "map":{"items":{"0":{"old":"zero"}, "00":{"old":"double"}}}
    }}))
    .metadata(fields.clone())
    .load()
    .unwrap();
    let groups = &loaded.config()["groups"];
    assert_eq!(groups["list"]["items"][0], json!({"name":"first"}));
    assert_eq!(groups["map"]["items"]["0"], json!({"old":"zero"}));
    assert_eq!(groups["map"]["items"]["00"], json!({"name":"double"}));
    let path = "groups.list.items.0.name";
    assert_eq!(
        loaded
            .report()
            .explain("groups.list.items[0].old")
            .unwrap()
            .path,
        path
    );

    for metadata in [
        fields,
        ConfigMetadata::from_fields([
            FieldMetadata::new("groups.*.items.0.name").alias("groups.*.items.0.old")
        ]),
    ] {
        let fresh = ConfigLoader::new(json!({}))
            .metadata(metadata)
            .args(ArgsSource::from_args([
                "app",
                "--set",
                "groups.list.items[0].old=new",
            ]))
            .load()
            .unwrap();
        assert_eq!(
            fresh.config()["groups"]["list"]["items"][0],
            json!({"name":"new"})
        );
        assert!(fresh.report().explain(path).is_some());
    }
}

#[test]
fn wildcard_decoders_respect_bracket_indices_in_new_arrays() {
    let loaded = ConfigLoader::new(json!({}))
        .env_decoder("groups.*.items.00.tags", EnvDecoder::Csv)
        .env(
            EnvSource::from_pairs([("TAGS", "a,b")])
                .with_alias("TAGS", "groups.list.items[0].tags"),
        )
        .load()
        .unwrap();
    assert_eq!(
        loaded.config()["groups"]["list"]["items"][0]["tags"],
        json!(["a", "b"])
    );
}

#[test]
fn inferred_array_indices_select_decoders_before_any_sibling_has_been_written() {
    for (pattern, key) in [
        ("groups.*.items.00.tags", "GROUPS__LIST__ITEMS__0__TAGS"),
        ("groups.*.items.0.tags", "GROUPS__LIST__ITEMS__00__TAGS"),
    ] {
        let loaded = ConfigLoader::new(json!({}))
            .env_decoder(pattern, EnvDecoder::Csv)
            .env(EnvSource::from_pairs([(key, "a,b")]))
            .load()
            .unwrap();
        assert_eq!(
            loaded.config()["groups"]["list"]["items"][0]["tags"],
            json!(["a", "b"])
        );
    }
}

#[test]
fn decoder_conflicts_follow_the_container_inferred_from_the_first_write() {
    for (first, second) in [
        ("groups.a.items.0.tags", "groups.a.items.00.tags"),
        ("groups.*.items.0.tags", "groups.*.items.00.tags"),
    ] {
        let loader = |base| {
            ConfigLoader::new(base)
                .env_decoder(first, EnvDecoder::Csv)
                .env_decoder(second, EnvDecoder::Whitespace)
                .env(EnvSource::from_pairs([(
                    "GROUPS__A__ITEMS__0__TAGS",
                    "a,b",
                )]))
        };
        for base in [json!({}), json!({"groups":{"a":{"items":[]}}})] {
            let result = loader(base).load();
            assert!(matches!(result, Err(ConfigError::MetadataConflict {
                kind: "environment decoder", first_path, second_path, ..
            }) if first_path == first && second_path == second));
        }
        let loaded = loader(json!({"groups":{"a":{"items":{}}}})).load().unwrap();
        assert_eq!(
            loaded.config()["groups"]["a"]["items"]["0"]["tags"],
            json!(["a", "b"])
        );
    }
}

#[test]
fn exact_decoder_wins_over_equally_specific_wildcards_in_field_metadata() {
    let load = |fields| {
        ConfigLoader::new(json!({}))
            .metadata(ConfigMetadata::from_fields(fields))
            .env(EnvSource::from_pairs([(
                "GROUPS__A__ITEMS__0__TAGS",
                "a,b",
            )]))
            .load()
    };
    let mut fields = vec![
        FieldMetadata::new("groups.*.items.0.tags").env_decoder(EnvDecoder::Whitespace),
        FieldMetadata::new("groups.*.items.00.tags").env_decoder(EnvDecoder::KeyValueMap),
    ];
    assert!(matches!(
        load(fields.clone()),
        Err(ConfigError::MetadataConflict {
            kind: "environment decoder",
            ..
        })
    ));
    fields.push(FieldMetadata::new("groups.a.items.0.tags").env_decoder(EnvDecoder::Csv));
    let loaded = load(fields).unwrap();
    assert_eq!(
        loaded.config()["groups"]["a"]["items"][0]["tags"],
        json!(["a", "b"])
    );
}

#[test]
fn a_new_environment_array_resolves_the_alias_before_selecting_its_decoder() {
    let loaded = ConfigLoader::new(json!({}))
        .metadata(ConfigMetadata::from_fields([FieldMetadata::new(
            "items[0].tags",
        )
        .alias("items[0].legacy")]))
        .env_decoder("items[0].tags", EnvDecoder::Csv)
        .env(EnvSource::from_pairs([("ITEMS__00__LEGACY", "a,b")]))
        .load()
        .unwrap();
    assert_eq!(loaded.config()["items"][0], json!({"tags":["a","b"]}));
}

#[test]
fn replacing_an_array_keeps_its_previous_shape_for_removed_paths() {
    let result = ConfigLoader::new(json!({"groups": {"list": {"items": [{"tag":"base"}]}}}))
        .metadata(ConfigMetadata::from_fields([FieldMetadata::new(
            "groups.*.items.00.tag",
        )
        .deny_sources([SourceKind::Arguments])]))
        .args(ArgsSource::from_args([
            "app",
            "--set",
            "groups.list.items=null",
        ]))
        .load();
    assert!(
        matches!(result, Err(ConfigError::SourcePolicyViolation { path, .. }) if path == "groups.list.items.0.tag")
    );
}

#[test]
fn environment_bindings_compare_numeric_segments_using_the_current_container() {
    for items in [
        json!([{"tag": "initial"}]),
        json!({"0": {"tag": "initial"}}),
    ] {
        let result = ConfigLoader::new(json!({"items":items}))
            .metadata(ConfigMetadata::from_fields([FieldMetadata::new(
                "items.00.tag",
            )
            .env("TAG")]))
            .env(EnvSource::from_pairs([("TAG", "set")]).with_alias("TAG", "items.0.tag"))
            .load();
        if items.is_array() {
            assert_eq!(result.unwrap().config()["items"][0]["tag"], "set");
        } else {
            assert!(matches!(result, Err(ConfigError::InvalidEnv { .. })));
        }
    }
}

#[test]
fn metadata_keeps_the_declared_map_key_after_an_array_layer() {
    let loader = || {
        ConfigLoader::new(json!({"items":[{"tag":"first"}]}))
            .metadata(ConfigMetadata::from_fields([FieldMetadata::new(
                "items.00.tag",
            )
            .secret()
            .deny_sources([SourceKind::Arguments])]))
            .layer(tier::Layer::custom("map", json!({"items":{"00":{"tag":"second"}}})).unwrap())
    };
    let loaded = loader().load().unwrap();
    assert_eq!(
        loaded.report().redacted_final_value()["items"]["00"]["tag"],
        "***redacted***"
    );
    assert!(!format!("{:?}", loaded.report()).contains("first"));
    let result = loader()
        .args(ArgsSource::from_args(["app", "--set", "items.00.tag=new"]))
        .load();
    assert!(
        matches!(result, Err(ConfigError::SourcePolicyViolation { path, .. })
        if path == "items.00.tag")
    );
}

#[test]
fn consecutive_normalizers_resolve_aliases_against_their_own_output() {
    let loaded = ConfigLoader::new(json!({}))
        .metadata(ConfigMetadata::from_fields([FieldMetadata::new(
            "items.00.tag",
        )
        .alias("items.00.old")]))
        .normalizer("array", |config| {
            config["items"] = json!([{"old":"array"}]);
            Ok::<_, String>(())
        })
        .normalizer("map", |config| {
            config["items"] = json!({"00":{"old":"map"}});
            Ok::<_, String>(())
        })
        .load()
        .unwrap();
    assert_eq!(loaded.config()["items"]["00"], json!({"tag":"map"}));
    assert_eq!(loaded.report().traces()["items.0.tag"][0].value, "array");
}

#[test]
fn replacing_a_map_with_an_array_does_not_turn_removed_keys_into_indices() {
    for pattern in ["groups.*.items.00.tag", "groups.list.items.00.tag"] {
        for key in ["0", "00"] {
            let loader = || {
                ConfigLoader::new(json!({"groups":{"list":{"items":{(key):{"tag":"base"}}}}}))
                    .metadata(ConfigMetadata::from_fields([FieldMetadata::new(pattern)
                        .deny_sources([
                            SourceKind::Arguments,
                            SourceKind::Normalization,
                        ])]))
            };
            for result in [
                loader()
                    .args(ArgsSource::from_args([
                        "app",
                        "--set",
                        "groups.list.items=[]",
                    ]))
                    .load(),
                loader()
                    .normalizer("empty", |value| {
                        value["groups"]["list"]["items"] = json!([]);
                        Ok::<_, String>(())
                    })
                    .load(),
            ] {
                if key == "0" {
                    assert_eq!(
                        result.unwrap().config()["groups"]["list"]["items"],
                        json!([])
                    );
                } else {
                    assert!(
                        matches!(result, Err(ConfigError::SourcePolicyViolation { path, .. })
                        if path == "groups.list.items.00.tag")
                    );
                }
            }
        }
    }
}

#[test]
fn wildcard_metadata_uses_the_container_type_for_padded_segments() {
    let defaults = json!({"groups": {
        "list": {"items": [{"tags":["base"]}]},
        "map": {"items": {"0":{"tags":["base"]}, "00":{"tags":["base"]}}}
    }});
    let metadata = ConfigMetadata::from_fields([FieldMetadata::new("groups.*.items.00.tags")
        .env_decoder(EnvDecoder::Csv)
        .merge_strategy(tier::MergeStrategy::Append)
        .deprecated("use labels")]);
    let loaded = ConfigLoader::new(defaults)
        .metadata(metadata)
        .env(
            EnvSource::from_pairs([("LIST", "a,b"), ("MAP", "a,b"), ("PAD", "a,b")])
                .with_alias("LIST", "groups.list.items[0].tags")
                .with_alias("MAP", "groups.map.items.0.tags")
                .with_alias("PAD", "groups.map.items.00.tags"),
        )
        .load()
        .unwrap();
    let groups = &loaded.config()["groups"];
    assert_eq!(
        groups["list"]["items"][0]["tags"],
        json!(["base", "a", "b"])
    );
    assert_eq!(
        groups["map"]["items"]["00"]["tags"],
        json!(["base", "a", "b"])
    );
    assert_eq!(groups["map"]["items"]["0"]["tags"], "a,b");
    assert_eq!(loaded.report().warnings().len(), 2);
}

#[test]
fn wildcard_source_policies_also_match_padded_indices() {
    let result = ConfigLoader::new(json!({"groups": {"list": {"items": [{"tag":"base"}]}}}))
        .metadata(ConfigMetadata::from_fields([FieldMetadata::new(
            "groups.*.items.00.tag",
        )
        .deny_sources([SourceKind::Environment])]))
        .env(EnvSource::from_pairs([("TAG", "new")]).with_alias("TAG", "groups.list.items[0].tag"))
        .load();
    assert!(
        matches!(result, Err(ConfigError::SourcePolicyViolation { path, .. }) if path == "groups.list.items.0.tag")
    );
}

#[test]
fn multiple_of_preserves_decimal_precision_at_extreme_scales() {
    for (value, factor, valid) in [
        (1e-100, 1., false),
        (1e100, 3., false),
        (-3e-100, 1e-100, true),
        (1e100, 1e-300, true),
        (0., 1e-310, true),
        (0.3, 0.1, true),
        (0.30000000000000004, 0.1, false),
    ] {
        let result = ConfigLoader::new(json!({"value": value}))
            .metadata(ConfigMetadata::from_fields([
                FieldMetadata::new("value").multiple_of(factor)
            ]))
            .load();
        assert_eq!(result.is_ok(), valid, "{value:e} multiple of {factor:e}");
    }
}

#[test]
fn alternative_spellings_of_one_array_field_count_once_in_group_checks() {
    let paths = ["items[0].id", "items.00.id", "items.0.id"];
    let metadata = ConfigMetadata::new()
        .exactly_one_of(paths)
        .mutually_exclusive(paths);
    ConfigLoader::new(json!({"items":[{"id":1}]}))
        .metadata(metadata)
        .load()
        .unwrap();
}

#[test]
fn wildcard_group_checks_are_scoped_to_each_nested_collection_item() {
    let paths = ["groups.*.endpoints.*.port", "groups.*.endpoints.*.socket"];
    let checks = ConfigMetadata::new()
        .at_least_one_of(paths)
        .exactly_one_of(paths)
        .mutually_exclusive(paths);
    for endpoints in [json!([]), json!([{"port":80}, {"socket":"api.sock"}, null])] {
        ConfigLoader::new(json!({"groups":{"prod":{"endpoints":endpoints}}}))
            .metadata(checks.clone())
            .load()
            .unwrap();
    }
    let error = ConfigLoader::new(json!({"groups":{
        "dev":{"endpoints":[{"port":80},{}]},
        "prod":{"endpoints":[{"port":443,"socket":"api.sock"}]}
    }}))
    .metadata(checks)
    .load()
    .unwrap_err();
    let ConfigError::Validation { failures } = error else {
        panic!("{error}")
    };
    let issues = &failures.iter().next().unwrap().errors;
    let actual: Vec<_> = issues
        .iter()
        .map(|issue| {
            (
                issue.rule.as_deref().unwrap(),
                issue.related_paths[0].as_str(),
            )
        })
        .collect();
    assert_eq!(
        actual,
        [
            ("at_least_one_of", "groups.dev.endpoints.1.port"),
            ("exactly_one_of", "groups.dev.endpoints.1.port"),
            ("exactly_one_of", "groups.prod.endpoints.0.port"),
            ("mutually_exclusive", "groups.prod.endpoints.0.port"),
        ]
    );
    let conflict = issues.iter().last().unwrap();
    assert_eq!(conflict.provenance.len(), 2);
}

#[test]
fn unrelated_wildcards_remain_alternatives_for_the_whole_configuration() {
    let checks = ConfigMetadata::new().exactly_one_of(["primary.*.port", "fallback.*.port"]);
    ConfigLoader::new(json!({"primary":[{"port":80},{"port":81}], "fallback":[]}))
        .metadata(checks)
        .load()
        .unwrap();
}

#[test]
fn wildcard_field_rules_use_the_concrete_path_and_respect_exact_overrides() {
    let value = json!({"groups": {
        "array":{"items":[{"weight": 1}]},
        "map":{"items":{"00":{"weight": 1}, "0":{"weight": 0}}}
    }});
    let metadata = ConfigMetadata::from_fields([
        FieldMetadata::new("groups.*.items.00.weight").min(2),
        FieldMetadata::new("groups.array.items[0].weight").min(1),
    ]);
    let error = ConfigLoader::new(value)
        .metadata(metadata)
        .load()
        .unwrap_err();
    let ConfigError::Validation { failures } = error else {
        panic!("{error}")
    };
    let errors = &failures.iter().next().unwrap().errors;
    let paths = errors
        .iter()
        .map(|issue| issue.path.as_str())
        .collect::<Vec<_>>();
    assert_eq!(paths, ["groups.map.items.00.weight"]);
}

#[test]
fn wildcard_checks_resolve_padded_indices_after_binding_the_parent() {
    let value = json!({"groups": {
        "array":{"items":[{"active": true}]},
        "map":{"items":{"0":{"active":true, "id": 1}, "00":{"active":true}}}
    }});
    let metadata = ConfigMetadata::new()
        .required_with("groups.*.items.00.active", ["groups.*.items.00.id"])
        .exactly_one_of(["groups.*.items.0.active", "groups.*.items.00.active"]);
    let error = ConfigLoader::new(value)
        .metadata(metadata)
        .load()
        .unwrap_err();
    let ConfigError::Validation { failures } = error else {
        panic!("{error}")
    };
    let errors = &failures.iter().next().unwrap().errors;
    let paths = errors
        .iter()
        .map(|error| error.related_paths.clone())
        .collect::<Vec<_>>();
    assert_eq!(
        paths,
        [
            ["groups.array.items.0.active", "groups.array.items.0.id"],
            ["groups.map.items.00.active", "groups.map.items.00.id"],
            ["groups.map.items.0.active", "groups.map.items.00.active"],
        ]
    );
}

#[test]
fn bracket_aliases_in_cross_field_checks_match_dot_indexed_triggers() {
    let metadata = ConfigMetadata::from_fields([
        FieldMetadata::new("items[0].enabled").alias("items[0].active")
    ])
    .required_with("items.0.active", ["items[0].token"]);
    let result = ConfigLoader::new(json!({"items":[{"enabled":true}]}))
        .metadata(metadata)
        .load();
    assert!(matches!(result, Err(ConfigError::Validation { .. })));
}

#[test]
fn bracket_checks_below_a_wildcard_reject_numeric_object_keys() {
    for groups in [
        json!([{"items": {"0": {"id": 1}}}]),
        json!({"prod": {"items": {"0": {"id": 1}}}}),
    ] {
        let result = ConfigLoader::new(json!({"groups":groups}))
            .metadata(
                ConfigMetadata::new().required_with("groups.*.items[0].id", ["groups.*.token"]),
            )
            .load();
        assert!(matches!(result, Err(ConfigError::MetadataInvalid { .. })));
    }
}

#[test]
fn nested_required_paths_use_the_same_map_entry_and_array_index() {
    let error = ConfigLoader::new(json!({
        "groups":{"prod":{"items":[{"id":1, "token":"ok"}, {"id":2}]}}
    }))
    .metadata(ConfigMetadata::new().required_if(
        "groups.*.items.*.id",
        2,
        ["groups.*.items.*.token"],
    ))
    .load()
    .unwrap_err();
    let ConfigError::Validation { failures } = error else {
        panic!("unexpected error")
    };
    let issue = failures
        .iter()
        .next()
        .unwrap()
        .errors
        .iter()
        .next()
        .unwrap();
    assert_eq!(
        issue.related_paths,
        ["groups.prod.items.1.id", "groups.prod.items.1.token"]
    );
}

#[test]
fn custom_validation_redacts_missing_secrets_without_a_trace() {
    let error = ConfigLoader::new(json!({"items":[{}]}))
        .metadata(ConfigMetadata::from_fields([FieldMetadata::new(
            "items.*.token",
        )
        .alias("items.*.old")
        .secret()]))
        .validator("check", |_| {
            let mut issues = tier::ValidationErrors::new();
            for path in ["items[0].token", "items.0.old", "items[0].old"] {
                issues.push(
                    tier::ValidationError::new(path, "missing")
                        .with_actual(json!("private-value"))
                        .with_expected(json!("private-expected")),
                );
            }
            Err(issues)
        })
        .load()
        .unwrap_err();
    let ConfigError::Validation { failures } = error else {
        panic!("unexpected error")
    };
    for issue in failures.iter().next().unwrap().errors.iter() {
        assert_eq!(
            issue.expected,
            Some(json!("***redacted***")),
            "{}",
            issue.path
        );
        assert_eq!(issue.actual, Some(json!("***redacted***")));
        assert!(issue.provenance.is_empty());
    }
}

#[test]
fn audit_and_validation_distinguish_explicit_null_from_missing_fields() {
    let loaded = ConfigLoader::new(json!({"gone": false, "present": null}))
        .normalizer("remove", |value| {
            value.as_object_mut().unwrap().remove("gone");
            Ok::<_, String>(())
        })
        .load()
        .unwrap();
    let json = serde_json::to_string(&loaded.report().audit_report()).unwrap();
    let audit: tier::AuditReport = serde_json::from_str(&json).unwrap();
    assert_eq!(audit.traces["gone"].final_value, None);
    assert_eq!(audit.traces["present"].final_value, Some(json!(null)));

    let issue = tier::ValidationError::new("present", "invalid").with_actual(json!(null));
    let restored: tier::ValidationError =
        serde_json::from_value(serde_json::to_value(&issue).unwrap()).unwrap();
    assert_eq!(restored, issue);
}

#[test]
fn sparse_overrides_use_the_shape_of_each_array_element() {
    let loaded = ConfigLoader::new(json!({"items": [[1], {"name": "old"}]}))
        .args(ArgsSource::from_args([
            "app",
            "--set",
            "items[1].name=new",
            "--set",
            "items[0][0]=changed",
        ]))
        .load()
        .unwrap();
    assert_eq!(
        loaded.config()["items"],
        json!([["changed"], {"name":"new"}])
    );
}

#[test]
fn wildcard_aliases_follow_nested_arrays_created_by_an_override() {
    let loaded = ConfigLoader::new(json!({}))
        .metadata(ConfigMetadata::from_fields([FieldMetadata::new(
            "groups.*.items.*.token",
        )
        .alias("groups.*.items.*.old")
        .secret()]))
        .args(ArgsSource::from_args([
            "app",
            "--set",
            "groups[0].items[0].old=private-value",
        ]))
        .load()
        .unwrap();
    assert_eq!(
        loaded.config()["groups"][0]["items"][0]["token"],
        "private-value"
    );
    assert!(!format!("{:?}", loaded.report()).contains("private-value"));
    assert!(
        loaded
            .report()
            .explain("groups[0].items[0].token")
            .is_some()
    );
}

#[test]
fn concrete_aliases_in_an_array_introduced_by_a_layer_use_canonical_traces() {
    let loaded = ConfigLoader::new(json!({}))
        .metadata(ConfigMetadata::from_fields([FieldMetadata::new(
            "users.0.token",
        )
        .alias("users.0.legacy")
        .secret()]))
        .layer(tier::Layer::custom("users", json!({"users":[{"legacy":"private-value"}]})).unwrap())
        .load()
        .unwrap();
    assert_eq!(loaded.config()["users"][0]["token"], "private-value");
    assert!(loaded.report().explain("users[0].token").is_some());
    assert!(!format!("{:?}", loaded.report()).contains("private-value"));
}

#[test]
fn normalizers_record_alias_writes_on_the_canonical_secret_path() {
    let loaded = ConfigLoader::new(json!({}))
        .metadata(ConfigMetadata::from_fields([FieldMetadata::new("token")
            .alias("old_token")
            .secret()]))
        .normalizer("fill", |value| {
            value["old_token"] = json!("private-value");
            Ok::<_, String>(())
        })
        .load()
        .unwrap();
    assert_eq!(loaded.config()["token"], "private-value");
    assert!(!format!("{:?}", loaded.report()).contains("private-value"));
    assert_eq!(
        loaded.report().explain("token").unwrap().steps[0]
            .source
            .name,
        "fill"
    );
}

#[test]
fn aliases_cannot_replace_a_sibling_subtree_in_either_order() {
    for alias in ["a", "z"] {
        for value in [json!(null), json!(false), json!({}), json!([])] {
            let result = ConfigLoader::new(json!({}))
                .metadata(ConfigMetadata::from_fields([
                    FieldMetadata::new("body").alias(alias)
                ]))
                .layer(
                    tier::Layer::custom("map", json!({(alias): value, "body":{"key":1}})).unwrap(),
                )
                .load();
            assert!(
                matches!(result, Err(ConfigError::PathConflict { .. })),
                "{result:?}"
            );
        }
    }
}

#[test]
fn fixed_numeric_alias_targets_follow_the_destination_shape() {
    let loaded = ConfigLoader::new(json!({"items":[{"key": "old"}]}))
        .metadata(ConfigMetadata::from_fields([FieldMetadata::new(
            "items.0.key",
        )
        .alias("previous.0.key")]))
        .layer(tier::Layer::custom("map", json!({"previous":{"0":{"key": "new"}}})).unwrap())
        .load()
        .unwrap();
    assert_eq!(loaded.config(), &json!({"items":[{"key": "new"}]}));
}

#[test]
fn aliasing_a_map_preserves_numeric_string_keys_and_distinct_spellings() {
    let loaded = ConfigLoader::new(json!({}))
        .metadata(ConfigMetadata::from_fields([
            FieldMetadata::new("body").alias("old")
        ]))
        .layer(tier::Layer::custom("map", json!({"old":{"00": "double", "0": "single"}})).unwrap())
        .load()
        .unwrap();
    assert_eq!(
        loaded.config()["body"],
        json!({"00":"double", "0":"single"})
    );
}

#[test]
fn unrelated_aliases_preserve_numeric_keys_in_custom_layers() {
    let data = json!({"body": {"001": "one", "0": "zero"}});
    let loaded = ConfigLoader::new(json!({}))
        .metadata(ConfigMetadata::from_fields([
            FieldMetadata::new("host").alias("hostname")
        ]))
        .layer(tier::Layer::custom("map", &data).unwrap())
        .load()
        .unwrap();
    assert_eq!(loaded.config(), &data);
}

#[test]
fn serialized_map_keys_round_trip_as_their_declared_types() {
    use std::collections::BTreeMap;

    #[derive(Debug, Deserialize, Serialize, PartialEq)]
    struct Settings {
        ports: BTreeMap<u16, bool>,
        priority: BTreeMap<bool, i32>,
    }
    let loaded = ConfigLoader::new(Settings {
        ports: BTreeMap::from([(443, false)]),
        priority: BTreeMap::from([(true, 10)]),
    })
    .args(ArgsSource::from_args(["app", "--set", "ports.443=true"]))
    .load()
    .unwrap();
    assert!(loaded.ports[&443]);
    assert_eq!(loaded.priority[&true], 10);
    assert_eq!(loaded.report().redacted_final_value()["ports"]["443"], true);
}

#[test]
fn migrations_preserve_secret_values_in_final_and_historical_reports() {
    for secret in ["old.token", "new.token", "current.token"] {
        let loaded = ConfigLoader::new(
            json!({"version":0,"old":{"token":"private-credential","public":"keep"}}),
        )
        .secret_path(secret)
        .config_version("version", 3)
        .migration(ConfigMigration::rename("old", "new", 1))
        .migration(ConfigMigration::rename("new", "intermediate", 2))
        .migration(ConfigMigration::rename("intermediate", "current", 3))
        .normalizer("no-op", |_| Ok::<_, String>(()))
        .load()
        .unwrap();
        assert_eq!(loaded.config()["current"]["token"], "private-credential");
        assert_eq!(
            loaded.report().redacted_final_value()["current"]["public"],
            "keep"
        );
        assert!(!format!("{:?}", loaded.report()).contains("private-credential"));
        assert!(
            !serde_json::to_string_pretty(&loaded.report().audit_report())
                .unwrap()
                .contains("private-credential")
        );
    }
}

#[test]
fn removing_array_entries_preserves_shifted_secrets() {
    let loaded = ConfigLoader::new(
        json!({"version":0,"items":[{"token":"public"},{"token":"private-token"}]}),
    )
    .secret_path("items[1].token")
    .config_version("version", 1)
    .migration(ConfigMigration::remove("items[0]", 1))
    .load()
    .unwrap();
    assert_eq!(
        loaded.report().redacted_final_value()["items"][0]["token"],
        "***redacted***"
    );
    assert!(!format!("{:?}", loaded.report()).contains("private-token"));
}

#[test]
fn renamed_environment_values_obey_target_source_policies() {
    let error = ConfigLoader::new(json!({"version":0,"token":"default"}))
        .metadata(ConfigMetadata::from_fields([
            FieldMetadata::new("token").deny_sources([SourceKind::Environment])
        ]))
        .env(EnvSource::from_pairs([("APP_OLD", "override")]).prefix("APP"))
        .config_version("version", 1)
        .migration(ConfigMigration::rename("old", "token", 1))
        .load()
        .unwrap_err();
    assert!(
        matches!(error,ConfigError::SourcePolicyViolation{path,trace,..} if path=="token" && trace.name=="APP_OLD")
    );
}

#[test]
fn renamed_objects_cannot_remove_protected_target_children() {
    let error = ConfigLoader::new(json!({"version":0,"target":{"token":"protected"}}))
        .metadata(ConfigMetadata::from_fields([FieldMetadata::new(
            "target.token",
        )
        .deny_sources([SourceKind::Environment])]))
        .env(EnvSource::from_pairs([("APP_OLD", "{}")]).prefix("APP"))
        .config_version("version", 1)
        .migration(ConfigMigration::rename("old", "target", 1))
        .load()
        .unwrap_err();
    assert!(matches!(error,ConfigError::SourcePolicyViolation{path,..} if path=="target.token"));
}

#[test]
fn env_decoder_errors_hide_sensitive_input_but_preserve_public_diagnostics() {
    for secret in [true, false] {
        let loader = ConfigLoader::new(json!({"credentials":{}}))
            .env_decoder("credentials", EnvDecoder::KeyValueMap)
            .env(EnvSource::from_pairs([("APP_CREDENTIALS", "private-bad-entry")]).prefix("APP"));
        let error = if secret {
            loader.secret_path("credentials")
        } else {
            loader
        }
        .load()
        .unwrap_err();
        assert_eq!(format!("{error:?}").contains("private-bad-entry"), !secret);
        assert!(error.to_string().contains("APP_CREDENTIALS"));
    }
}

#[test]
fn decoder_diagnostics_distinguish_new_array_indices_from_numeric_object_keys() {
    for (base, sensitive) in [
        (json!({}), true),
        (json!({"groups":{"a":{"items":[]}}}), true),
        (json!({"groups":{"a":{"items":{"00":{}}}}}), false),
    ] {
        let error = ConfigLoader::new(base)
            .secret_path("groups.*.items.00.credentials")
            .env_decoder("groups.*.items.0.credentials", EnvDecoder::KeyValueMap)
            .env(EnvSource::from_pairs([(
                "GROUPS__A__ITEMS__0__CREDENTIALS",
                "bad-entry",
            )]))
            .load()
            .unwrap_err();
        assert!(
            matches!(&error, ConfigError::InvalidEnv { path, .. }
            if path == "groups.a.items.0.credentials"),
            "{error}"
        );
        assert_eq!(
            error.to_string().contains("bad-entry"),
            !sensitive,
            "{error}"
        );
    }
}

#[cfg(feature = "toml")]
#[test]
fn file_parse_errors_hide_source_lines_when_secrets_are_registered() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("config.toml");
    std::fs::write(&path, "token = private-file-secret\n").unwrap();
    for secret in [true, false] {
        let loader = ConfigLoader::new(json!({"token":""})).file(&path);
        let error = if secret {
            loader.secret_path("token")
        } else {
            loader
        }
        .load()
        .unwrap_err();
        assert_eq!(
            format!("{error:?}").contains("private-file-secret"),
            !secret
        );
        assert!(matches!(
            error,
            ConfigError::ParseFile {
                location: Some(_),
                ..
            }
        ));
    }
}

#[cfg(any(feature = "toml", feature = "json", feature = "yaml"))]
#[test]
fn parse_locations_use_one_based_character_columns() {
    let dir = tempfile::tempdir().unwrap();
    let check = |file: &str, input: &str, line, column| {
        let path = dir.path().join(file);
        std::fs::write(&path, input).unwrap();
        let error = ConfigLoader::new(json!({})).file(&path).load().unwrap_err();
        let ConfigError::ParseFile {
            location: Some(at), ..
        } = &error
        else {
            panic!("{error}");
        };
        assert_eq!((at.line, at.column), (line, column), "{error}");
        assert!(!error.to_string().contains("column 0"));
    };
    #[cfg(feature = "toml")]
    check("config.toml", "# test\n\"名称\" = ]\n", 2, 8);
    #[cfg(feature = "json")]
    {
        check("config.json", "{\n\"名称\": ]\n}", 2, 7);
        check("config.json", "{\n", 2, 1);
        check("config.json", "{\"键\": tru", 1, 10);
    }
    #[cfg(feature = "yaml")]
    check("config.yaml", "---\n\"名称\": ]\n", 2, 7);
}

#[derive(Debug, Serialize, Deserialize)]
struct Numbers {
    name: String,
    count: u32,
    second: u32,
    text: String,
    enabled: bool,
}
#[derive(Debug, Serialize, Deserialize)]
struct Flat {
    #[serde(flatten)]
    inner: Numbers,
}

#[test]
fn flatten_coerces_only_rejected_values_even_when_strings_have_identical_contents() {
    let loaded = ConfigLoader::<Flat>::from_value(json!({}))
        .env(
            EnvSource::from_pairs([
                ("APP_NAME", "7"),
                ("APP_COUNT", "7"),
                ("APP_SECOND", "7"),
                ("APP_TEXT", "true"),
                ("APP_ENABLED", "true"),
            ])
            .prefix("APP"),
        )
        .load()
        .unwrap();
    assert_eq!(loaded.config().inner.name, "7");
    assert_eq!(loaded.config().inner.count, 7);
    assert_eq!(loaded.config().inner.second, 7);
    assert_eq!(loaded.config().inner.text, "true");
    assert!(loaded.config().inner.enabled);
    assert_eq!(
        loaded.report().redacted_final_value(),
        &json!({"name":"7","count":7,"second":7,"text":"true","enabled":true})
    );
}

#[test]
fn flatten_keeps_explicit_json_strings_strict() {
    let error = ConfigLoader::<Flat>::from_value(
        json!({"name":"7","count":0,"second":0,"text":"true","enabled":false}),
    )
    .args(ArgsSource::from_args(["app", "--set", r#"count="7""#]))
    .load()
    .unwrap_err();
    assert!(
        matches!(&error, ConfigError::Deserialize { path, provenance: Some(source), .. }
            if path == "count" && source.kind == SourceKind::Arguments),
        "{error}"
    );
}

#[test]
fn normalizers_obey_source_policies_on_writes_and_removals() {
    for next in [
        json!([{"tag":"after"}]),
        json!({"0":{"tag":"after"}}),
        json!([]),
        json!(null),
    ] {
        let error = ConfigLoader::new(json!({"groups":{"a":{"items":[{"tag":"before"}]}}}))
            .metadata(ConfigMetadata::from_fields([FieldMetadata::new(
                "groups.*.items.00.tag",
            )
            .deny_sources([SourceKind::Normalization])]))
            .normalizer("rewrite", move |value| {
                value["groups"]["a"]["items"] = next.clone();
                Ok::<_, String>(())
            })
            .load()
            .unwrap_err();
        assert!(
            matches!(error, ConfigError::SourcePolicyViolation { path, trace, .. }
            if path == "groups.a.items.0.tag"
                && trace.kind == SourceKind::Normalization && trace.name == "rewrite")
        );
    }
}

#[test]
fn changing_a_number_to_an_integer_is_a_normalizer_write() {
    #[derive(Debug, Deserialize)]
    struct Config {
        port: u16,
    }
    let loader = || {
        ConfigLoader::<Config>::from_value(json!({"port": 7.0})).normalizer("integer", |value| {
            value["port"] = json!(7);
            Ok::<_, String>(())
        })
    };
    let loaded = loader().load().unwrap();
    assert_eq!(loaded.port, 7);
    let steps = &loaded.report().traces()["port"];
    assert_eq!(steps.last().unwrap().source.kind, SourceKind::Normalization);

    let result = loader()
        .metadata(ConfigMetadata::from_fields([
            FieldMetadata::new("port").allow_sources([SourceKind::Default])
        ]))
        .load();
    assert!(
        matches!(result, Err(ConfigError::SourcePolicyViolation { path, .. }) if path == "port")
    );
}

#[test]
fn normalizers_check_only_real_writes_after_alias_resolution() {
    let metadata = ConfigMetadata::from_fields([FieldMetadata::new("name")
        .alias("old_name")
        .allow_sources([SourceKind::Default])]);
    for name in ["original", "changed"] {
        let result = ConfigLoader::new(json!({"name":"original"}))
            .metadata(metadata.clone())
            .normalizer("alias", move |value| {
                *value = json!({"old_name":name, "other":true});
                Ok::<_, String>(())
            })
            .load();
        if name == "original" {
            assert_eq!(result.unwrap().config()["other"], true);
        } else {
            assert!(
                matches!(result, Err(ConfigError::SourcePolicyViolation { path, .. }) if path == "name")
            );
        }
    }
}

#[test]
fn normalizer_diagnostics_protect_sensitive_input_and_keep_the_hook_name() {
    let loader = || {
        ConfigLoader::new(json!({"token":"private-value"})).normalizer("decode", |value| {
            Err(format!("bad token {}", value["token"]))
        })
    };
    let err = loader().secret_path("token").load().unwrap_err();
    assert!(matches!(&err, ConfigError::Normalize { name, message }
        if name == "decode" && message.contains("redacted")));
    assert!(!format!("{err:?}").contains("private-value"));
    assert!(
        loader()
            .load()
            .unwrap_err()
            .to_string()
            .contains("bad token")
    );
}

#[test]
fn normalizer_replacements_do_not_inherit_environment_coercion_permission() {
    #[derive(Debug, Serialize, Deserialize)]
    struct Config {
        count: u32,
    }
    for with_env in [true, false] {
        let mut loader = ConfigLoader::new(Config { count: 0 });
        if with_env {
            loader = loader.env(EnvSource::from_pairs([("APP_COUNT", "1")]).prefix("APP"));
        }
        let error = loader
            .normalizer("replace", |value| {
                value["count"] = json!("7");
                Ok::<_, String>(())
            })
            .load()
            .unwrap_err();
        assert!(matches!(error,ConfigError::Deserialize{path,..} if path=="count"));
    }
}

#[test]
fn no_op_normalizers_preserve_environment_coercion() {
    #[derive(Debug, Serialize, Deserialize)]
    struct Config {
        count: u32,
    }
    let loaded = ConfigLoader::new(Config { count: 0 })
        .env(EnvSource::from_pairs([("APP_COUNT", "7")]).prefix("APP"))
        .normalizer("no-op", |_| Ok::<_, String>(()))
        .load()
        .unwrap();
    assert_eq!(loaded.config().count, 7);
}

#[cfg(feature = "derive")]
mod derive {
    use super::*;
    use tier::TierConfig;
    #[derive(Debug, Serialize, Deserialize, TierConfig)]
    struct Directional {
        #[serde(rename(serialize = "out", deserialize = "input"))]
        name: String,
    }
    #[test]
    fn directional_renames_accept_both_input_and_serialized_defaults() {
        for value in [json!({"input":"value"}), json!({"out":"value"})] {
            let loaded = ConfigLoader::<Directional>::from_value(value)
                .derive_metadata()
                .load()
                .unwrap();
            assert_eq!(loaded.config().name, "value");
            assert_eq!(
                loaded.report().redacted_final_value(),
                &json!({"input":"value"})
            );
        }
        let loaded = ConfigLoader::new(Directional {
            name: "default".into(),
        })
        .derive_metadata()
        .load()
        .unwrap();
        assert_eq!(loaded.config().name, "default");
    }
    #[derive(Debug, Serialize, Deserialize, TierConfig)]
    #[serde(rename_all(serialize = "UPPERCASE", deserialize = "lowercase"))]
    enum Choice {
        Old { a: u32 },
        New { b: u32 },
    }
    #[test]
    fn root_enum_defaults_load_and_switch_variants_without_stale_fields() {
        let defaults = ConfigLoader::new(Choice::Old { a: 1 })
            .derive_metadata()
            .load()
            .unwrap();
        assert!(matches!(defaults.config(), Choice::Old { a: 1 }));
        let loaded = ConfigLoader::new(Choice::Old { a: 1 })
            .derive_metadata()
            .args(ArgsSource::from_args(["app", "--set", r#"NEW={"b":2}"#]))
            .load()
            .unwrap();
        assert!(matches!(loaded.config(), Choice::New { b: 2 }));
        assert_eq!(
            loaded.report().redacted_final_value(),
            &json!({"new":{"b":2}})
        );
    }
}

#[cfg(feature = "schema")]
mod schema {
    use super::*;

    #[test]
    fn a_secret_root_schema_redacts_each_top_level_value() {
        type Private = tier::Secret<std::collections::BTreeMap<String, String>>;
        let loaded = ConfigLoader::<Private>::from_value(json!({"key": "private-value"}))
            .discover_secret_paths_from_schema()
            .load()
            .unwrap();
        assert_eq!(loaded.config().expose_ref()["key"], "private-value");
        assert_eq!(
            loaded.report().redacted_final_value()["key"],
            "***redacted***"
        );
        assert!(!format!("{:?}", loaded.report()).contains("private-value"));
    }

    #[test]
    fn conditional_and_dependent_schema_secrets_are_redacted() {
        #[derive(Debug, Deserialize)]
        struct Settings {
            token: String,
            id: String,
            label: String,
        }
        impl schemars::JsonSchema for Settings {
            fn schema_name() -> std::borrow::Cow<'static, str> {
                "Settings".into()
            }
            fn json_schema(_: &mut schemars::SchemaGenerator) -> schemars::Schema {
                schemars::json_schema!({
                    "type": "object",
                    "if": {"required": ["id"]},
                    "then": {"properties": {"token": {"writeOnly": true}}},
                    "dependentSchemas": {"token": {"properties": {"id": {"x-tier-secret": true}}}}
                })
            }
        }
        let loaded = ConfigLoader::<Settings>::from_value(json!({
            "id": "private-id", "token": "private-token", "label": "public"
        }))
        .discover_secret_paths_from_schema()
        .load()
        .unwrap();
        assert_eq!(
            loaded.report().redacted_final_value(),
            &json!({
                "id": "***redacted***", "token": "***redacted***", "label": "public"
            })
        );
        assert!(!format!("{:?}", loaded.report()).contains("private-"));
    }

    #[derive(Debug, Deserialize, schemars::JsonSchema)]
    struct Node {
        token: tier::Secret<String>,
        label: String,
        next: Option<Box<Node>>,
    }
    fn nested() -> serde_json::Value {
        let mut value = serde_json::Value::Null;
        for _ in 0..5 {
            value = json!({"token":"private-recursive-token","label":"public-label","next":value});
        }
        value
    }
    #[test]
    fn recursive_schema_secrets_are_redacted_at_every_depth_without_hiding_public_fields() {
        let loaded = ConfigLoader::<Node>::from_value(nested())
            .discover_secret_paths_from_schema()
            .load()
            .unwrap();
        assert!(!format!("{:?}", loaded.report()).contains("private-recursive-token"));
        assert_eq!(
            loaded.report().redacted_final_value()["next"]["next"]["label"],
            "public-label"
        );
        assert_eq!(
            loaded.report().redacted_final_value()["next"]["next"]["token"],
            "***redacted***"
        );
    }
    #[test]
    fn recursive_secrets_created_by_normalizers_are_redacted_in_traces() {
        let loaded =
            ConfigLoader::<Node>::from_value(json!({"token":"safe","label":"public","next":null}))
                .discover_secret_paths_from_schema()
                .normalizer("extend", |value| {
                    value["next"] = nested();
                    Ok::<_, String>(())
                })
                .load()
                .unwrap();
        assert!(!format!("{:?}", loaded.report()).contains("private-recursive-token"));
    }

    #[test]
    fn intermediate_recursive_secrets_stay_redacted_after_a_second_normalizer() {
        let loaded =
            ConfigLoader::<Node>::from_value(json!({"token":"safe","label":"public","next":null}))
                .discover_secret_paths_from_schema()
                .normalizer("extend", |value| {
                    value["next"] = nested();
                    Ok::<_, String>(())
                })
                .normalizer("remove", |value| {
                    value["next"] = json!(null);
                    Ok::<_, String>(())
                })
                .load()
                .unwrap();
        assert!(!format!("{:?}", loaded.report()).contains("private-recursive-token"));
        assert!(format!("{:?}", loaded.report()).contains("public-label"));
    }
}

#[test]
fn env_decoder_errors_respect_secret_aliases() {
    let error = ConfigLoader::new(json!({"credentials": {}}))
        .metadata(ConfigMetadata::from_fields([FieldMetadata::new(
            "credentials",
        )
        .alias("legacy")]))
        .secret_path("legacy")
        .env_decoder("credentials", EnvDecoder::KeyValueMap)
        .env(EnvSource::from_pairs([("APP_CREDENTIALS", "private-alias-entry")]).prefix("APP"))
        .load()
        .unwrap_err();
    assert!(!format!("{error:?}").contains("private-alias-entry"));
}

#[test]
fn array_migrations_cannot_shift_environment_values_into_restricted_paths() {
    let error =
        ConfigLoader::new(json!({"version":0,"items":[{"token":"protected"},{"token":"old"}]}))
            .metadata(ConfigMetadata::from_fields([FieldMetadata::new(
                "items.0.token",
            )
            .deny_sources([SourceKind::Environment])]))
            .env(EnvSource::from_pairs([("APP_ITEMS__1__TOKEN", "override")]).prefix("APP"))
            .config_version("version", 1)
            .migration(ConfigMigration::remove("items[0]", 1))
            .load()
            .unwrap_err();
    assert!(matches!(error,ConfigError::SourcePolicyViolation{path,..} if path=="items.0.token"));
}
