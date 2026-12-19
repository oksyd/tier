#![allow(clippy::expect_used, clippy::panic, clippy::unwrap_used)]

use serde_json::{Value, json};
use tier::ConfigLoader;

mod deserialization {
    use std::cell::Cell;

    use serde::{Deserialize, Deserializer};
    use serde_json::json;
    use tier::{ConfigError, ConfigLoader, ConfigWarning, Layer, UnknownFieldPolicy};

    thread_local! {
        static CALLS: Cell<(usize, usize)> = const { Cell::new((0, 0)) };
    }

    fn next_marker() -> u16 {
        CALLS.with(|calls| {
            let (deserialize, defaults) = calls.get();
            calls.set((deserialize, defaults + 1));
            (defaults + 1) as u16
        })
    }

    #[derive(Debug, Deserialize)]
    struct Fields {
        port: u16,
        #[serde(default = "next_marker")]
        marker: u16,
    }

    #[derive(Debug)]
    struct CountedConfig(Fields);

    impl<'de> Deserialize<'de> for CountedConfig {
        fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
            CALLS.with(|calls| {
                let (deserialize, defaults) = calls.get();
                calls.set((deserialize + 1, defaults));
            });
            Fields::deserialize(deserializer).map(Self)
        }
    }

    #[test]
    fn unknown_field_policies_do_not_repeat_successful_deserialization() {
        for policy in [
            UnknownFieldPolicy::Deny,
            UnknownFieldPolicy::Warn,
            UnknownFieldPolicy::Allow,
        ] {
            CALLS.with(|calls| calls.set((0, 0)));
            let overrides = if policy == UnknownFieldPolicy::Deny {
                json!({"port": 8080})
            } else {
                json!({"port": 8080, "prt": 9000})
            };
            let loaded = ConfigLoader::<CountedConfig>::from_value(json!({"port": 3000}))
                .layer(Layer::custom("override", overrides).unwrap())
                .unknown_field_policy(policy)
                .load()
                .unwrap();
            assert_eq!(loaded.config().0.port, 8080);
            assert_eq!(loaded.config().0.marker, 1);
            assert_eq!(CALLS.with(Cell::get), (1, 1), "policy: {policy:?}");
            let warnings: Vec<_> = loaded
                .report()
                .warnings()
                .iter()
                .filter_map(|warning| match warning {
                    ConfigWarning::UnknownField(field) => Some(field),
                    _ => None,
                })
                .collect();
            if policy == UnknownFieldPolicy::Warn {
                assert_eq!(warnings.len(), 1);
                assert_eq!(warnings[0].path, "prt");
                assert_eq!(warnings[0].suggestion.as_deref(), Some("port"));
            } else {
                assert!(warnings.is_empty());
            }
        }
    }

    #[test]
    fn raw_defaults_do_not_declare_unknown_keys_as_valid_fields() {
        let defaults = json!({"port": 3000, "porrt": 100});
        let error = ConfigLoader::<Fields>::from_value(defaults.clone())
            .load()
            .unwrap_err();
        let ConfigError::UnknownFields { fields } = error else {
            panic!("{error}")
        };
        assert_eq!(fields[0].path, "porrt");
        assert_eq!(fields[0].suggestion.as_deref(), Some("port"));
        assert_eq!(
            fields[0].source.as_ref().unwrap().kind,
            tier::SourceKind::Default
        );
        let loaded = ConfigLoader::<Fields>::from_value(defaults)
            .warn_unknown_fields()
            .load()
            .unwrap();
        assert_eq!(loaded.report().warnings().len(), 1);
    }

    #[test]
    fn ignored_fields_inside_wrappers_keep_their_input_path_and_source() {
        #[derive(Debug, Deserialize)]
        struct Wrapped(Option<Vec<Choice>>);
        #[derive(Debug, Deserialize)]
        enum Choice {
            Named { port: u16 },
        }
        #[derive(Debug, Deserialize)]
        struct Config {
            nested: Wrapped,
        }
        let loaded = ConfigLoader::<Config>::from_value(json!({}))
            .args(tier::ArgsSource::from_args([
                "app",
                "--set",
                r#"nested=[{"Named":{"port":1}}]"#,
                "--set",
                "nested[0].Named.extra=true",
            ]))
            .warn_unknown_fields()
            .load()
            .unwrap();
        assert!(matches!(
            loaded.nested.0.as_deref(),
            Some([Choice::Named { port: 1 }])
        ));
        let [ConfigWarning::UnknownField(field)] = loaded.report().warnings() else {
            panic!("expected a single warning")
        };
        assert_eq!(field.path, "nested.0.Named.extra");
        assert_eq!(
            field.source.as_ref().unwrap().name,
            "--set nested[0].Named.extra"
        );
    }

    #[test]
    fn externally_tagged_enums_require_exactly_one_variant() {
        #[derive(Debug, Deserialize)]
        enum Choice {
            First,
            Second,
        }
        for raw in [json!({}), json!({"First":null, "Second":null})] {
            let result = ConfigLoader::<Choice>::from_value(raw)
                .allow_unknown_fields()
                .load();
            assert!(matches!(result, Err(ConfigError::Deserialize { .. })));
        }
    }

    #[test]
    fn invalid_typed_overrides_do_not_trigger_speculative_retries() {
        CALLS.with(|calls| calls.set((0, 0)));
        let error = ConfigLoader::<CountedConfig>::from_value(json!({}))
            .args(tier::ArgsSource::from_args(["app", "--set", "port=70000"]))
            .load()
            .unwrap_err();
        assert!(matches!(error, ConfigError::Deserialize { path, .. } if path == "port"));
        assert_eq!(CALLS.with(Cell::get).0, 1);
    }

    #[test]
    fn unknown_field_diagnostics_reuse_failed_deserialization() {
        for policy in [
            UnknownFieldPolicy::Deny,
            UnknownFieldPolicy::Warn,
            UnknownFieldPolicy::Allow,
        ] {
            CALLS.with(|calls| calls.set((0, 0)));
            // Visit the typo before the failing field with either serde_json map order.
            let error = ConfigLoader::<CountedConfig>::from_value(json!({}))
                .layer(
                    Layer::custom("override", json!({"a_typo": true, "port": "invalid"})).unwrap(),
                )
                .unknown_field_policy(policy)
                .load()
                .unwrap_err();
            assert_eq!(CALLS.with(Cell::get).0, 1, "policy: {policy:?}");
            if policy == UnknownFieldPolicy::Deny {
                let ConfigError::UnknownFields { fields } = error else {
                    panic!("expected unknown fields: {error}");
                };
                assert_eq!(fields.len(), 1);
                assert_eq!(fields[0].path, "a_typo");
                assert_eq!(fields[0].source.as_ref().unwrap().name, "override");
            } else {
                assert!(
                    matches!(&error, ConfigError::Deserialize { path, provenance: Some(source), .. }
                    if path == "port" && source.name == "override"),
                    "{error}"
                );
            }
        }
    }
}

#[cfg(feature = "toml")]
#[test]
fn file_search_does_not_resolve_unused_profile_fallbacks() {
    let directory = tempfile::tempdir().unwrap();
    let selected = directory.path().join("config.toml");
    let fallback = directory.path().join("config.{profile}.toml");
    std::fs::write(&selected, "port = 7000").unwrap();

    for source in [
        tier::FileSource::search([&selected, &fallback]),
        tier::FileSource::optional_search([&selected, &fallback]),
    ] {
        let loaded = ConfigLoader::new(json!({"port": 3000}))
            .with_file(source)
            .load()
            .unwrap();
        assert_eq!(loaded.config()["port"], 7000);
    }
}

#[cfg(unix)]
#[test]
fn file_sources_do_not_hide_invalid_parent_paths() {
    let directory = tempfile::tempdir().unwrap();
    let parent = directory.path().join("not-a-directory");
    let blocked = parent.join("config.toml");
    let fallback = directory.path().join("fallback.toml");
    std::fs::write(&parent, "regular file").unwrap();
    std::fs::write(&fallback, "port = 7000").unwrap();

    for source in [
        tier::FileSource::new(&blocked),
        tier::FileSource::optional(&blocked),
        tier::FileSource::search([&blocked, &fallback]),
        tier::FileSource::optional_search([&blocked, &fallback]),
    ] {
        let error = ConfigLoader::new(json!({"port": 3000}))
            .with_file(source)
            .load()
            .unwrap_err();
        let tier::ConfigError::ReadFile { path, source } = error else {
            panic!("expected a read error: {error}");
        };
        assert_eq!(path, blocked);
        assert_ne!(source.kind(), std::io::ErrorKind::NotFound);
    }
}

#[cfg(all(unix, feature = "toml"))]
#[test]
fn file_profile_substitution_preserves_non_unicode_path_bytes() {
    use std::ffi::OsString;
    use std::os::unix::ffi::OsStringExt;

    let directory = tempfile::tempdir().unwrap();
    let template = directory.path().join(OsString::from_vec(
        b"config-\xff-{profile}-{profile}.toml".to_vec(),
    ));
    let lossy_path = directory.path().join("config-\u{fffd}-生产-生产.toml");
    let actual = directory.path().join(OsString::from_vec(
        [b"config-\xff-".as_slice(), "生产-生产.toml".as_bytes()].concat(),
    ));
    std::fs::write(&lossy_path, "port = 1").unwrap();
    std::fs::write(&actual, "port = 7000").unwrap();

    let loaded = ConfigLoader::new(json!({"port": 3000}))
        .file(&template)
        .profile("生产")
        .load()
        .unwrap();
    assert_eq!(loaded.config()["port"], 7000);
    let error = ConfigLoader::new(json!({"port": 3000}))
        .file(&template)
        .load()
        .unwrap_err();
    assert!(matches!(error, tier::ConfigError::MissingProfile { path } if path == template));
}

#[test]
fn secret_history_survives_numeric_path_changes_across_normalizers() {
    let loaded = ConfigLoader::new(json!({
        "items": {"00": {"token": "private-original"}}
    }))
    .secret_path("items.00.token")
    .normalizer("to-array", |value| {
        value["items"] = json!([{"token": "private-array"}]);
        Ok::<_, String>(())
    })
    .normalizer("to-object", |value| {
        value["items"] = json!({"00": {"token": "private-final"}});
        Ok::<_, String>(())
    })
    .load()
    .unwrap();
    assert_eq!(loaded.config()["items"]["00"]["token"], "private-final");
    let audit = loaded.report().audit_report();
    for path in ["items.00.token", "items.0.token"] {
        let explanation = &audit.traces[path];
        assert!(explanation.redacted);
        assert!(explanation.steps.iter().all(|step| step.redacted));
    }
    let serialized = serde_json::to_string(&audit).unwrap();
    let debug = format!("{:?}", loaded.report());
    for secret in ["private-original", "private-array", "private-final"] {
        assert!(!serialized.contains(secret));
        assert!(!debug.contains(secret));
    }
}

#[test]
fn validation_uses_secret_paths_discovered_during_normalization() {
    let error = ConfigLoader::new(json!({"items": {"00": {"token": "private-original"}}}))
        .secret_path("items.00.token")
        .normalizer("to-array", |value| {
            value["items"] = json!([{"token": "private-array"}]);
            Ok::<_, String>(())
        })
        .validator("reject", |value| {
            Err(tier::ValidationErrors::from_error(
                tier::ValidationError::new("items.0.token", "rejected")
                    .with_actual(value["items"][0]["token"].clone())
                    .with_expected(json!("private-expected")),
            ))
        })
        .load()
        .unwrap_err();
    let tier::ConfigError::Validation { failures } = &error else {
        panic!("unexpected error: {error}");
    };
    let issue = failures
        .iter()
        .next()
        .unwrap()
        .errors
        .iter()
        .next()
        .unwrap();
    assert_eq!(issue.actual, Some(json!("***redacted***")));
    assert_eq!(issue.expected, Some(json!("***redacted***")));
    assert_eq!(issue.provenance.len(), 1);
    assert_eq!(
        issue.provenance[0].source.kind,
        tier::SourceKind::Normalization
    );
    assert_eq!(issue.provenance[0].source.name, "to-array");
    let debug = format!("{error:?}");
    for secret in ["private-original", "private-array", "private-expected"] {
        assert!(!debug.contains(secret));
    }
}

#[test]
fn environment_decoder_specificity_is_shared_by_builtin_and_custom_decoders() {
    let loaded = ConfigLoader::new(json!({
        "services": {"api": {"hosts": []}, "worker": {"hosts": []}}
    }))
    .env_decoder_with("services.*.hosts", |raw| {
        Ok(json!([format!("custom:{raw}")]))
    })
    .env_decoder("services.api.hosts", tier::EnvDecoder::Csv)
    .env(tier::EnvSource::from_pairs([
        ("SERVICES__API__HOSTS", "alpha,beta"),
        ("SERVICES__WORKER__HOSTS", "gamma,delta"),
    ]))
    .load()
    .unwrap();
    assert_eq!(
        loaded.config()["services"]["api"]["hosts"],
        json!(["alpha", "beta"])
    );
    assert_eq!(
        loaded.config()["services"]["worker"]["hosts"],
        json!(["custom:gamma,delta"])
    );

    // Equal-length patterns with the same number of concrete segments prefer
    // concrete segments earlier in the path, across both decoder kinds.
    let loaded = ConfigLoader::new(json!({"services": {"api": {"hosts": []}}}))
        .env_decoder_with("*.api.hosts", |raw| Ok(json!([format!("custom:{raw}")])))
        .env_decoder("services.*.hosts", tier::EnvDecoder::Csv)
        .env(tier::EnvSource::from_pairs([(
            "SERVICES__API__HOSTS",
            "alpha,beta",
        )]))
        .load()
        .unwrap();
    assert_eq!(
        loaded.config()["services"]["api"]["hosts"],
        json!(["alpha", "beta"])
    );
}

#[test]
fn environment_decoder_replacement_follows_registration_order_across_kinds() {
    for builtin_last in [false, true] {
        let loader = ConfigLoader::new(json!({"hosts": []}));
        let loaded = if builtin_last {
            loader
                .env_decoder_with("hosts", |raw| Ok(json!([format!("custom:{raw}")])))
                .env_decoder("hosts", tier::EnvDecoder::Csv)
        } else {
            loader
                .env_decoder("hosts", tier::EnvDecoder::Csv)
                .env_decoder_with("hosts", |raw| Ok(json!([format!("custom:{raw}")])))
        }
        .env(tier::EnvSource::from_pairs([("HOSTS", "alpha,beta")]))
        .load()
        .unwrap();
        let expected = if builtin_last {
            json!(["alpha", "beta"])
        } else {
            json!(["custom:alpha,beta"])
        };
        assert_eq!(loaded.config()["hosts"], expected);
    }
}

#[test]
fn environment_decoder_alias_collisions_are_rejected_across_kinds() {
    let error = ConfigLoader::new(json!({"hosts": []}))
        .metadata(tier::ConfigMetadata::from_fields([
            tier::FieldMetadata::new("hosts").alias("legacy_hosts"),
        ]))
        .env_decoder("hosts", tier::EnvDecoder::Csv)
        .env_decoder_with("legacy_hosts", |raw| Ok(json!([raw])))
        .env(tier::EnvSource::from_pairs([("HOSTS", "alpha,beta")]))
        .load()
        .unwrap_err();
    assert!(matches!(error, tier::ConfigError::MetadataConflict {
        kind: "environment decoder", name, first_path, second_path
    } if name == "hosts" && first_path == "hosts" && second_path == "legacy_hosts"));
}

#[test]
fn equivalent_array_spellings_do_not_silently_replace_custom_decoders() {
    let error = ConfigLoader::new(json!({"services": [{"hosts": []}]}))
        .env_decoder_with("services.0.hosts", |raw| Ok(json!([raw])))
        .env_decoder_with("services.00.hosts", |raw| {
            Ok(json!([format!("other:{raw}")]))
        })
        .env(tier::EnvSource::from_pairs([(
            "SERVICES__0__HOSTS",
            "alpha,beta",
        )]))
        .load()
        .unwrap_err();
    assert!(matches!(error, tier::ConfigError::MetadataConflict {
        kind: "environment decoder", name, ..
    } if name == "services.0.hosts"));
}

#[test]
fn pretty_reports_preserve_payloads_and_secret_redaction() {
    let loaded = ConfigLoader::new(json!({"token": "private-token", "port": 3000}))
        .secret_path("token")
        .load()
        .unwrap();
    let report = loaded.report();
    for (pretty, value) in [
        (report.redacted_pretty_json(), report.redacted_value()),
        (
            serde_json::to_string_pretty(&report.doctor_report()).unwrap(),
            serde_json::to_value(report.doctor_report()).unwrap(),
        ),
        (
            serde_json::to_string_pretty(&report.audit_report()).unwrap(),
            serde_json::to_value(report.audit_report()).unwrap(),
        ),
    ] {
        assert_eq!(serde_json::from_str::<Value>(&pretty).unwrap(), value);
        assert!(!pretty.contains("private-token"));
    }
}

#[test]
fn audit_exports_keep_one_summary_and_direct_path_explanations() {
    let loaded = ConfigLoader::new(json!({"token": "private-token", "port": 3000}))
        .secret_path("token")
        .load()
        .unwrap();
    let value = serde_json::to_value(loaded.report().audit_report()).unwrap();
    assert_eq!(value["format_version"], tier::REPORT_FORMAT_VERSION);
    assert!(value.get("summary").is_none());
    assert_eq!(value["doctor"]["summary"]["source_count"], 1);
    assert_eq!(value["traces"]["token"]["final_value"], "***redacted***");
    assert!(value["traces"]["token"].get("explanation").is_none());
    assert!(value["traces"]["token"].get("last_source").is_none());
    assert!(value["traces"]["token"].get("step_count").is_none());
    assert!(!value.to_string().contains("private-token"));
    let restored: tier::AuditReport = serde_json::from_value(value).unwrap();
    assert_eq!(restored.doctor.summary.trace_count, restored.traces.len());
    assert_eq!(restored.traces["port"].final_value, Some(json!(3000)));
    assert_eq!(
        restored.traces["port"].steps[0].source.kind,
        tier::SourceKind::Default
    );
}

#[test]
fn typed_arguments_work_without_a_clap_dependency_and_keep_cli_precedence() {
    struct ParsedArguments {
        port: u16,
    }

    impl tier::TierPatch for ParsedArguments {
        fn write_layer(
            &self,
            builder: &mut tier::patch::PatchLayerBuilder,
            prefix: &str,
        ) -> Result<(), tier::ConfigError> {
            builder.insert_value(
                &tier::patch::join_patch_prefix(prefix, "port"),
                json!(self.port),
            )
        }
    }

    let loaded = ConfigLoader::new(json!({"port": 10}))
        .metadata(tier::ConfigMetadata::from_fields([
            tier::FieldMetadata::new("port").allow_sources([
                tier::SourceKind::Default,
                tier::SourceKind::Environment,
                tier::SourceKind::Arguments,
            ]),
        ]))
        .env(tier::EnvSource::from_pairs([("PORT", "20")]))
        .args(tier::ArgsSource::from_args(["app", "--set", "port=30"]))
        .args_patch(&ParsedArguments { port: 40 })
        .unwrap()
        .load()
        .unwrap();
    assert_eq!(loaded.config()["port"], 40);
    let explanation = loaded.report().explain("port").unwrap();
    let source = &explanation.steps.last().unwrap().source;
    assert_eq!(source.kind, tier::SourceKind::Arguments);
    assert_eq!(source.name, "typed-args");
}

#[test]
fn metadata_merges_keep_declaration_order_and_array_path_identity() {
    let mut metadata = tier::ConfigMetadata::from_fields([tier::FieldMetadata::new("port")
        .env("APP_PORT")
        .example("3000")
        .secret()]);
    metadata.extend_fields((0..32).flat_map(|version| {
        [
            tier::FieldMetadata::new("port")
                .doc(format!("port-{version}"))
                .min(version),
            tier::FieldMetadata::new("items[0].token").doc(format!("array-{version}")),
            tier::FieldMetadata::new("items.0.token").doc(format!("object-{version}")),
        ]
    }));
    assert_eq!(metadata.fields().len(), 3);
    let port = metadata.field("port").unwrap();
    assert_eq!(port.documentation(), Some("port-31"));
    assert_eq!(port.env_name(), Some("APP_PORT"));
    assert_eq!(port.example_value(), Some("3000"));
    assert!(port.is_secret());
    assert_eq!(port.validations(), &[tier::ValidationRule::Min(31.into())]);
    assert_eq!(
        metadata.field("items[0].token").unwrap().documentation(),
        Some("array-31")
    );
    assert_eq!(
        metadata.field("items.0.token").unwrap().documentation(),
        Some("object-31")
    );
    metadata.push(tier::FieldMetadata::new("port").doc("last override"));
    assert_eq!(
        metadata.field("port").unwrap().documentation(),
        Some("last override")
    );
    assert!(metadata.field("port").unwrap().is_secret());
}

#[test]
fn sparse_environment_placeholders_leave_other_indices_available_for_fallbacks() {
    let source = tier::EnvSource::from_pairs([("MAIN", "second"), ("ALT", "first")])
        .with_alias("MAIN", "rows[1]")
        .with_fallback("ALT", "rows[0]");
    let loaded = ConfigLoader::new(json!({"rows": []}))
        .env(source)
        .load()
        .unwrap();
    assert_eq!(loaded.config()["rows"], json!(["first", "second"]));
}

#[test]
fn patch_indices_can_be_filled_in_reverse_order() {
    struct Rows;
    impl tier::TierPatch for Rows {
        fn write_layer(
            &self,
            builder: &mut tier::patch::PatchLayerBuilder,
            _: &str,
        ) -> Result<(), tier::ConfigError> {
            builder.insert_value("rows[1].key", json!("second"))?;
            builder.insert_value("rows[0][0]", json!("first"))
        }
    }
    let defaults = json!({"rows": []});
    let standalone = tier::Layer::from_patch("rows", &Rows).unwrap();
    let immediate = ConfigLoader::new(defaults.clone()).layer(standalone);
    let deferred = ConfigLoader::new(defaults).patch("rows", &Rows).unwrap();
    for loader in [immediate, deferred] {
        assert_eq!(
            loader.load().unwrap().config()["rows"],
            json!([["first"], {"key":"second"}])
        );
    }
}

#[test]
fn deferred_patch_resolves_mixed_dot_and_bracket_indices_against_the_base() {
    struct Rows;
    impl tier::TierPatch for Rows {
        fn write_layer(
            &self,
            builder: &mut tier::patch::PatchLayerBuilder,
            _: &str,
        ) -> Result<(), tier::ConfigError> {
            builder.insert_value("rows.00.key", json!("first"))?;
            builder.insert_value("rows[1].key", json!("second"))
        }
    }
    let loaded = ConfigLoader::new(json!({"rows": []}))
        .args_patch(&Rows)
        .unwrap()
        .load()
        .unwrap();
    assert_eq!(
        loaded.config()["rows"],
        json!([{"key": "first"}, {"key": "second"}])
    );
}

#[test]
fn consecutive_patch_writes_preserve_sparse_arrays_and_numeric_object_keys() {
    struct NestedPatch;

    impl tier::TierPatch for NestedPatch {
        fn write_layer(
            &self,
            builder: &mut tier::patch::PatchLayerBuilder,
            prefix: &str,
        ) -> Result<(), tier::ConfigError> {
            for (path, value) in [
                ("rows[0].cells[0].name", json!("patched-name")),
                ("rows.00.cells.00.enabled", json!(true)),
                ("rows[0].values[2].value", json!(300)),
                ("lookup.00.status", json!("changed")),
            ] {
                builder.insert_value(&tier::patch::join_patch_prefix(prefix, path), value)?;
            }
            Ok(())
        }
    }

    let defaults = json!({
        "rows": [{"cells": {}, "values": [{"value": 10}, {"value": 20}, {"value": 30}]}],
        "lookup": {
            "0": {"status": "zero"},
            "00": {"status": "double-zero"}
        }
    });
    let mut builder = tier::patch::PatchLayerBuilder::from_trace_with_shape(
        tier::SourceTrace {
            kind: tier::SourceKind::Custom,
            name: "immediate".to_owned(),
            location: None,
        },
        defaults.clone(),
    );
    assert!(
        builder
            .insert_value("lookup[0].status", json!("invalid"))
            .is_err()
    );
    assert!(
        builder
            .insert_value("lookup.00.status.child", json!("invalid"))
            .is_err()
    );
    tier::TierPatch::write_layer(&NestedPatch, &mut builder, "").unwrap();
    assert!(
        builder
            .insert_value("rows[00].cells[00].name", json!("duplicate"))
            .is_err()
    );

    let immediate = ConfigLoader::new(defaults.clone())
        .layer(builder.finish())
        .load()
        .unwrap();
    let deferred = ConfigLoader::new(defaults)
        .patch("deferred", &NestedPatch)
        .unwrap()
        .load()
        .unwrap();
    for loaded in [immediate, deferred] {
        assert_eq!(
            loaded.config(),
            &json!({
                "rows": [{
                    "cells": [{"name": "patched-name", "enabled": true}],
                    "values": [{"value": 10}, {"value": 20}, {"value": 300}]
                }],
                "lookup": {"0": {"status": "zero"}, "00": {"status": "changed"}}
            })
        );
        assert_eq!(
            loaded
                .report()
                .explain("rows[0].cells[0].name")
                .unwrap()
                .path,
            "rows.0.cells.0.name"
        );
    }
}

#[cfg(feature = "schema")]
mod schema {
    use std::borrow::Cow;
    use std::sync::atomic::{AtomicUsize, Ordering};

    use schemars::{JsonSchema, Schema, SchemaGenerator};
    use serde::{Deserialize, Serialize};
    use tier::{ConfigMetadata, EnvDocOptions, EnvSource, FieldMetadata, Layer, TierMetadata};

    use super::*;

    #[test]
    fn schema_annotations_cover_collections_and_preserve_redacted_annotation_payloads() {
        struct Collections;

        impl JsonSchema for Collections {
            fn schema_name() -> Cow<'static, str> {
                "Collections".into()
            }

            fn json_schema(_: &mut SchemaGenerator) -> Schema {
                let record = json!({
                    "type": "object",
                    "properties": {
                        "token": {"type": "string"},
                        "label": {"type": "string"}
                    }
                });
                let example = json!({
                    "modern": [{"token": "private-modern", "label": "public-modern"}],
                    "legacy": [{"token": "private-legacy", "label": "public-legacy"}],
                    "dynamic": {"svc-api": {"token": "private-dynamic", "label": "public-dynamic"}},
                    "payload": {"writeOnly": true, "$ref": "#/ordinary-data", "default": "public-data"}
                });
                schemars::json_schema!({
                    "type": "object",
                    "properties": {
                        "modern": {
                            "type": "array",
                            "prefixItems": [record.clone()],
                            "items": record.clone(),
                            "contains": record.clone()
                        },
                        "legacy": {
                            "type": "array",
                            "items": [record.clone()],
                            "additionalItems": record.clone()
                        },
                        "dynamic": {
                            "type": "object",
                            "properties": {"fixed": record.clone()},
                            "patternProperties": {"^svc-": record.clone()},
                            "additionalProperties": record
                        },
                        "payload": {"type": "object", "additionalProperties": true}
                    },
                    "default": example.clone(),
                    "example": example.clone(),
                    "examples": [example]
                })
            }
        }

        impl TierMetadata for Collections {
            fn metadata() -> ConfigMetadata {
                ConfigMetadata::from_fields(
                    ["modern.*.token", "legacy.*.token", "dynamic.*.token"]
                        .map(|path| FieldMetadata::new(path).secret().doc("Service token")),
                )
            }
        }

        let schema = tier::annotated_json_schema_for::<Collections>();
        for pointer in [
            "/properties/modern/prefixItems/0/properties/token",
            "/properties/modern/items/properties/token",
            "/properties/modern/contains/properties/token",
            "/properties/legacy/items/0/properties/token",
            "/properties/legacy/additionalItems/properties/token",
            "/properties/dynamic/properties/fixed/properties/token",
            "/properties/dynamic/patternProperties/^svc-/properties/token",
            "/properties/dynamic/additionalProperties/properties/token",
        ] {
            let token = schema.pointer(pointer).unwrap();
            assert_eq!(token["description"], "Service token", "{pointer}");
            assert_eq!(token["writeOnly"], true, "{pointer}");
        }
        for example in [
            &schema["default"],
            &schema["example"],
            &schema["examples"][0],
        ] {
            assert_eq!(example["modern"][0]["token"], "<secret>");
            assert_eq!(example["legacy"][0]["token"], "<secret>");
            assert_eq!(example["dynamic"]["svc-api"]["token"], "<secret>");
            assert_eq!(example["modern"][0]["label"], "public-modern");
            assert_eq!(example["legacy"][0]["label"], "public-legacy");
            assert_eq!(example["dynamic"]["svc-api"]["label"], "public-dynamic");
            assert_eq!(
                example["payload"],
                json!({
                    "writeOnly": true, "$ref": "#/ordinary-data", "default": "public-data"
                })
            );
        }
        assert!(!schema.to_string().contains("private-"));
    }

    #[test]
    fn layered_secret_discovery_generates_the_schema_once() {
        static SCHEMA_BUILDS: AtomicUsize = AtomicUsize::new(0);

        #[derive(Deserialize, Serialize)]
        struct CountedConfig {
            token: String,
        }

        impl JsonSchema for CountedConfig {
            fn schema_name() -> Cow<'static, str> {
                "CountedConfig".into()
            }

            fn json_schema(_: &mut SchemaGenerator) -> Schema {
                SCHEMA_BUILDS.fetch_add(1, Ordering::SeqCst);
                schemars::json_schema!({
                    "type": "object",
                    "properties": {"token": {"type": "string", "writeOnly": true}},
                    "required": ["token"]
                })
            }
        }

        let loader = ConfigLoader::new(CountedConfig {
            token: "private-default".into(),
        })
        .discover_secret_paths_from_schema()
        .layer(Layer::custom("first", json!({"token": "private-first"})).unwrap())
        .layer(Layer::custom("second", json!({"token": "private-second"})).unwrap())
        .env(EnvSource::from_pairs([("TOKEN", "private-env")]))
        .normalizer("normalize-token", |value| {
            value["token"] = json!("private-normalized");
            Ok::<_, String>(())
        });
        assert_eq!(SCHEMA_BUILDS.load(Ordering::SeqCst), 1);
        let loaded = loader.load().unwrap();
        assert_eq!(SCHEMA_BUILDS.load(Ordering::SeqCst), 1);
        assert_eq!(loaded.token, "private-normalized");
        let audit = serde_json::to_string_pretty(&loaded.report().audit_report()).unwrap();
        for secret in [
            "private-default",
            "private-first",
            "private-second",
            "private-env",
            "private-normalized",
        ] {
            assert!(!audit.contains(secret));
        }
    }

    #[test]
    fn pretty_schema_exports_preserve_machine_readable_payloads() {
        #[derive(Deserialize, JsonSchema)]
        #[allow(dead_code)]
        struct ExportConfig {
            token: String,
            port: u16,
        }

        impl TierMetadata for ExportConfig {
            fn metadata() -> ConfigMetadata {
                ConfigMetadata::from_fields([
                    FieldMetadata::new("token").secret().example("private-doc"),
                    FieldMetadata::new("port").example("4500"),
                ])
            }
        }

        let options = EnvDocOptions::prefixed("APP");
        let loaded = ConfigLoader::<ExportConfig>::from_value(json!({
            "token": "private-token", "port": 3000
        }))
        .metadata(ExportConfig::metadata())
        .load()
        .unwrap();
        for (pretty, value) in [
            (
                serde_json::to_string_pretty(&tier::env_docs_for::<ExportConfig>(&options))
                    .unwrap(),
                serde_json::to_value(tier::env_docs_for::<ExportConfig>(&options)).unwrap(),
            ),
            (
                serde_json::to_string_pretty(&tier::env_docs_report::<ExportConfig>(&options))
                    .unwrap(),
                serde_json::to_value(tier::env_docs_report::<ExportConfig>(&options)).unwrap(),
            ),
            (
                serde_json::to_string_pretty(&tier::json_schema_report::<ExportConfig>()).unwrap(),
                serde_json::to_value(tier::json_schema_report::<ExportConfig>()).unwrap(),
            ),
            (
                serde_json::to_string_pretty(&tier::annotated_json_schema_report::<ExportConfig>())
                    .unwrap(),
                serde_json::to_value(tier::annotated_json_schema_report::<ExportConfig>()).unwrap(),
            ),
            (
                serde_json::to_string_pretty(&tier::config_example_report::<ExportConfig>())
                    .unwrap(),
                serde_json::to_value(tier::config_example_report::<ExportConfig>()).unwrap(),
            ),
            (
                serde_json::to_string_pretty(&loaded.export_bundle(&options)).unwrap(),
                serde_json::to_value(loaded.export_bundle(&options)).unwrap(),
            ),
        ] {
            assert_eq!(serde_json::from_str::<Value>(&pretty).unwrap(), value);
            assert!(!pretty.contains("private-token"));
            assert!(!pretty.contains("private-doc"));
        }
    }

    #[test]
    fn export_bundle_generates_schema_and_metadata_once() {
        static SCHEMA_BUILDS: AtomicUsize = AtomicUsize::new(0);
        static METADATA_BUILDS: AtomicUsize = AtomicUsize::new(0);

        #[derive(Deserialize)]
        #[allow(dead_code)]
        struct CountedExport {
            token: String,
            port: u16,
        }

        impl JsonSchema for CountedExport {
            fn schema_name() -> Cow<'static, str> {
                "CountedExport".into()
            }

            fn json_schema(_: &mut SchemaGenerator) -> Schema {
                SCHEMA_BUILDS.fetch_add(1, Ordering::SeqCst);
                schemars::json_schema!({
                    "type": "object",
                    "properties": {
                        "token": {"type": "string"},
                        "port": {"type": "integer", "minimum": 0, "maximum": 65535}
                    },
                    "required": ["token", "port"]
                })
            }
        }

        impl TierMetadata for CountedExport {
            fn metadata() -> ConfigMetadata {
                METADATA_BUILDS.fetch_add(1, Ordering::SeqCst);
                ConfigMetadata::from_fields([
                    FieldMetadata::new("token")
                        .secret()
                        .example("private-example"),
                    FieldMetadata::new("port")
                        .env("CUSTOM_PORT")
                        .example("4500"),
                ])
            }
        }

        let options = EnvDocOptions::prefixed("APP");
        let loaded = ConfigLoader::<CountedExport>::from_value(json!({
            "token": "private-token", "port": 3000
        }))
        .secret_path("token")
        .load()
        .unwrap();
        let bundle = loaded.export_bundle(&options);
        assert_eq!(SCHEMA_BUILDS.load(Ordering::SeqCst), 1);
        assert_eq!(METADATA_BUILDS.load(Ordering::SeqCst), 1);

        assert_eq!(
            bundle.json_schema.schema,
            tier::json_schema_for::<CountedExport>()
        );
        assert_eq!(
            bundle.annotated_json_schema.schema,
            tier::annotated_json_schema_for::<CountedExport>()
        );
        assert_eq!(
            bundle.example.example,
            tier::config_example_for::<CountedExport>()
        );
        assert_eq!(
            serde_json::to_value(&bundle.env_docs).unwrap(),
            serde_json::to_value(tier::env_docs_report::<CountedExport>(&options)).unwrap()
        );
        let payload = serde_json::to_value(&bundle).unwrap();
        assert_eq!(
            payload["format_version"],
            tier::EXPORT_BUNDLE_FORMAT_VERSION
        );
        assert!(payload.get("doctor").is_none());
        assert!(payload["audit"].get("summary").is_none());
        assert_eq!(
            payload["audit"]["traces"]["token"]["final_value"],
            "***redacted***"
        );
        let restored: tier::ExportBundleReport = serde_json::from_value(payload.clone()).unwrap();
        assert_eq!(
            restored.audit.doctor.redacted_final,
            bundle.audit.doctor.redacted_final
        );
        let rendered = payload.to_string();
        assert!(!rendered.contains("private-token"));
        assert!(!rendered.contains("private-example"));

        #[cfg(feature = "toml")]
        {
            SCHEMA_BUILDS.store(0, Ordering::SeqCst);
            METADATA_BUILDS.store(0, Ordering::SeqCst);
            let example = tier::config_example_toml::<CountedExport>();
            assert_eq!(SCHEMA_BUILDS.load(Ordering::SeqCst), 1);
            assert_eq!(METADATA_BUILDS.load(Ordering::SeqCst), 1);
            assert!(example.contains("4500"));
            assert!(!example.contains("private-example"));
        }
    }
}

#[test]
fn sparse_cli_writes_only_warn_for_contributing_indices() {
    use tier::{ArgsSource, ConfigMetadata, ConfigWarning, FieldMetadata};

    let loaded = ConfigLoader::new(json!({"items": [1, 2]}))
        .metadata(ConfigMetadata::from_fields([
            FieldMetadata::new("items.*").deprecated("legacy")
        ]))
        .args(ArgsSource::from_args(["app", "--set", "items[1]=3"]))
        .load()
        .unwrap();
    let warnings: Vec<_> = loaded
        .report()
        .warnings()
        .iter()
        .filter_map(|warning| match warning {
            ConfigWarning::DeprecatedField(field) => Some((
                field.path.as_str(),
                field.source.as_ref().unwrap().name.as_str(),
            )),
            _ => None,
        })
        .collect();
    assert_eq!(warnings, [("items.1", "--set items[1]")]);
}

#[test]
fn cli_array_replacement_records_its_own_descendant_sources() {
    let loaded = ConfigLoader::new(json!({"rows": []}))
        .args(tier::ArgsSource::from_args([
            "app",
            "--set",
            "rows[0].cells[0]=1",
            "--set",
            r#"rows=[{"cells":[2,3]}]"#,
        ]))
        .load()
        .unwrap();
    for index in [0, 1] {
        let explanation = loaded
            .report()
            .explain(&format!("rows[0].cells[{index}]"))
            .unwrap();
        assert_eq!(explanation.steps.last().unwrap().source.name, "--set rows");
    }
}

#[test]
fn reload_distinguishes_literal_markers_and_absent_secret_children() {
    use std::sync::atomic::{AtomicBool, Ordering};
    let initial = AtomicBool::new(true);
    let handle = tier::ReloadHandle::new(move || {
        let value = if initial.swap(false, Ordering::Relaxed) {
            json!({"public": "***redacted***", "secret": {}})
        } else {
            json!({"public": {"child": true}, "secret": {"child": "***redacted***"}})
        };
        ConfigLoader::new(value).secret_path("secret").load()
    })
    .unwrap();
    let summary = handle.reload_detailed().unwrap();
    let change = |path| {
        summary
            .changes
            .iter()
            .find(|change| change.path == path)
            .unwrap()
    };
    assert!(!change("public").redacted);
    assert_eq!(change("public.child").before, None);
    assert_eq!(change("secret.child").before, None);
    assert_eq!(change("secret.child").after, Some(json!("***redacted***")));
    assert!(change("secret.child").redacted);
}

#[test]
fn whole_array_cli_writes_apply_field_aliases_before_recording_history() {
    use tier::{ArgsSource, ConfigMetadata, FieldMetadata};
    let loaded = ConfigLoader::new(json!({"rows": []}))
        .metadata(ConfigMetadata::from_fields([FieldMetadata::new(
            "rows.*.current",
        )
        .alias("rows.*.old")
        .secret()]))
        .args(ArgsSource::from_args([
            "app",
            "--set",
            r#"rows=[{"old":"example-value","map":{"00":"key"}}]"#,
        ]))
        .load()
        .unwrap();
    assert_eq!(
        loaded.config(),
        &json!({"rows":[{"current":"example-value","map":{"00":"key"}}]})
    );
    let explanation = loaded.report().explain("rows[0].current").unwrap();
    assert_eq!(explanation.steps.last().unwrap().source.name, "--set rows");
    assert!(
        !serde_json::to_string(&loaded.report().audit_report())
            .unwrap()
            .contains("example-value")
    );
}
