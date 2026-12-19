#![allow(clippy::expect_used, clippy::panic, clippy::unwrap_used)]

use serde_json::json;
use tier::{ConfigLoader, ConfigMetadata, FieldMetadata, Layer};

fn aliased_users() -> ConfigMetadata {
    ConfigMetadata::from_fields([
        FieldMetadata::new("app.users").alias("people"),
        FieldMetadata::new("app.users[0].token")
            .alias("app.users[0].legacy")
            .secret(),
    ])
}

#[test]
fn manual_secrets_follow_padded_indices_below_an_alias() {
    let loaded = ConfigLoader::new(json!({"app":{"users":[{"token":"private-value"}]}}))
        .metadata(ConfigMetadata::from_fields([FieldMetadata::new(
            "app.users",
        )
        .alias("people")]))
        .secret_path("people.00.token")
        .load()
        .unwrap();
    assert!(!format!("{:?}", loaded.report()).contains("private-value"));
}

#[test]
fn parent_aliases_preserve_field_decoder_selection_for_padded_indices() {
    let loaded = ConfigLoader::new(json!({"app":{"users":[{"token":[]}]}}))
        .metadata(aliased_users())
        .env_decoder("app.users[0].token", tier::EnvDecoder::Csv)
        .env(
            tier::EnvSource::from_pairs([("TOKENS", "one,two")])
                .with_alias("TOKENS", "people.00.legacy"),
        )
        .load()
        .unwrap();
    assert_eq!(
        loaded.config()["app"]["users"][0]["token"],
        json!(["one", "two"])
    );
}

#[test]
fn reports_resolve_array_indices_after_rewriting_parent_aliases() {
    let loaded = ConfigLoader::new(json!({"app":{"users":[{"token":"private-value"}]}}))
        .metadata(aliased_users())
        .load()
        .unwrap();
    for path in ["people.00.token", "people.00.legacy", "people[0].legacy"] {
        let explanation = loaded.report().explain(path).unwrap();
        assert_eq!(explanation.path, "app.users.0.token");
        assert!(explanation.redacted);
        assert_eq!(explanation.final_value, Some(json!("***redacted***")));
    }
}

#[test]
fn bracket_lookups_cannot_address_object_keys_through_parent_aliases() {
    let loaded = ConfigLoader::new(json!({"app":{"labels":{"0":"single","00":"double"}}}))
        .metadata(ConfigMetadata::from_fields([FieldMetadata::new(
            "app.labels",
        )
        .alias("labels")]))
        .load()
        .unwrap();
    assert!(loaded.report().explain("labels[0]").is_none());
    assert_eq!(
        loaded.report().explain("labels.00").unwrap().final_value,
        Some(json!("double"))
    );
}

#[test]
fn registrations_check_bracket_syntax_after_resolving_a_parent_alias() {
    let loader = || {
        ConfigLoader::new(json!({"app":{"labels":{"0":"value"}}})).metadata(
            ConfigMetadata::from_fields([FieldMetadata::new("app.labels").alias("labels")]),
        )
    };
    for result in [
        loader().secret_path("labels[0]").load(),
        loader()
            .env_decoder("labels[0]", tier::EnvDecoder::Csv)
            .env(
                tier::EnvSource::from_pairs([("LABEL", "one,two")]).with_alias("LABEL", "labels.0"),
            )
            .load(),
    ] {
        assert!(
            matches!(result, Err(tier::ConfigError::MetadataInvalid { message, .. }) if message.contains("array syntax"))
        );
    }
}

#[test]
fn validator_payloads_use_the_same_sensitive_path_as_the_report() {
    let error = ConfigLoader::new(json!({"app":{"users":[{"token":"private-value"}]}}))
        .metadata(aliased_users())
        .validator("check", |config| {
            Err(tier::ValidationErrors::from_error(
                tier::ValidationError::new("people.00.legacy", "invalid token")
                    .with_actual(config["app"]["users"][0]["token"].clone())
                    .with_expected(json!("private-expected")),
            ))
        })
        .load()
        .unwrap_err();
    assert!(!format!("{error:?}").contains("private-"));
    let tier::ConfigError::Validation { failures } = error else {
        panic!("expected validation error")
    };
    let issue = failures
        .iter()
        .next()
        .unwrap()
        .errors
        .iter()
        .next()
        .unwrap();
    assert_eq!(issue.provenance[0].path, "app.users.0.token");
}

#[test]
fn default_aliases_record_new_parent_paths() {
    let loaded = ConfigLoader::new(json!({"old":"value"}))
        .metadata(ConfigMetadata::from_fields([FieldMetadata::new(
            "new.child",
        )
        .alias("old")]))
        .load()
        .unwrap();
    let parent = loaded.report().explain("new").unwrap();
    assert_eq!(parent.steps[0].value, json!({"child":"value"}));
}

#[test]
fn normalized_numeric_keys_record_removals_separately_from_array_writes() {
    let loaded = ConfigLoader::new(json!({"items":{"00":"old"}}))
        .secret_path("items.0")
        .normalizer("replace", |config| {
            config["items"] = json!(["private-value"]);
            Ok::<_, String>(())
        })
        .load()
        .unwrap();
    let report = loaded.report();
    assert!(report.traces()["items.00"].last().unwrap().value.is_null());
    assert_eq!(
        report.traces()["items.0"].last().unwrap().value,
        "***redacted***"
    );
    assert!(!format!("{report:?}").contains("private-value"));
}

#[test]
fn historical_object_paths_remain_explainable_after_array_replacement() {
    let loaded = ConfigLoader::new(json!({"items": {"old": "historical"}}))
        .layer(Layer::custom("replacement", json!({"items": ["new"]})).unwrap())
        .load()
        .unwrap();
    let explanation = loaded.report().explain("items.old").unwrap();
    assert!(explanation.final_value.is_none());
    assert!(
        explanation
            .to_string()
            .starts_with("items.old = <absent>\n")
    );
    assert_eq!(explanation.steps.len(), 1);
    assert_eq!(explanation.steps[0].value, "historical");
    let audit = loaded.report().audit_report();
    assert_eq!(audit.doctor.summary.trace_count, audit.traces.len());
    assert!(audit.traces.contains_key("items.old"));
}

#[test]
fn explicit_null_is_not_rendered_as_a_missing_value() {
    let loaded = ConfigLoader::new(json!({"value":null})).load().unwrap();
    let explanation = loaded.report().explain("value").unwrap();
    assert!(explanation.to_string().starts_with("value = null\n"));
}

#[test]
fn audit_retains_exact_historical_numeric_object_keys() {
    let loaded = ConfigLoader::new(json!({"items": {"00": "historical"}}))
        .layer(Layer::custom("replacement", json!({"items": ["current"]})).unwrap())
        .load()
        .unwrap();
    let audit = loaded.report().audit_report();
    let historical = &audit.traces["items.00"];
    assert_eq!(historical.path, "items.00");
    assert_eq!(historical.steps[0].value, "historical");
    assert!(historical.final_value.is_none());
    assert_eq!(audit.traces["items.0"].steps[0].value, "current");
}

#[test]
fn parent_aliases_can_explain_removed_numeric_object_keys() {
    let loaded = ConfigLoader::new(json!({"items":{"00":"historical"}}))
        .metadata(ConfigMetadata::from_fields([
            FieldMetadata::new("items").alias("old")
        ]))
        .layer(Layer::custom("replacement", json!({"items":[]})).unwrap())
        .load()
        .unwrap();
    for path in ["items.00", "old.00"] {
        let explanation = loaded.report().explain(path).unwrap();
        assert_eq!(explanation.path, "items.00");
        assert!(explanation.final_value.is_none());
    }
}
