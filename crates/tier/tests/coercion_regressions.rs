#![allow(clippy::expect_used, clippy::panic, clippy::unwrap_used)]

use serde::{Deserialize, Serialize};
use tier::{ConfigError, ConfigLoader, EnvSource};

#[test]
fn byte_buffers_round_trip_through_serialized_defaults() {
    #[derive(Deserialize, Serialize)]
    struct Binary {
        data: std::ffi::CString,
    }
    let loaded = ConfigLoader::new(Binary {
        data: std::ffi::CString::new([1, 128, 255]).unwrap(),
    })
    .load()
    .unwrap();
    assert_eq!(loaded.data.as_bytes(), &[1, 128, 255]);
    let invalid = ConfigLoader::<Binary>::from_value(serde_json::json!({"data":[1, 256]})).load();
    assert!(matches!(invalid, Err(ConfigError::Deserialize { path, .. }) if path == "data[1]"));
}

#[test]
fn native_numbers_follow_serde_rounding_without_a_text_round_trip() {
    #[derive(Debug, Deserialize, PartialEq)]
    struct Numbers {
        ratio: f32,
        signed: i128,
        unsigned: u128,
    }
    // Exactly halfway between 1.0f32 and its next representable value.
    let input = serde_json::json!({
        "ratio": 1.0 + 2.0_f64.powi(-24),
        "signed": i64::MIN,
        "unsigned": u64::MAX,
    });
    let expected: Numbers = serde_json::from_value(input.clone()).unwrap();
    let loaded = ConfigLoader::<Numbers>::from_value(input).load().unwrap();
    assert_eq!(loaded.config(), &expected);
    assert_eq!(
        loaded.report().redacted_final_value()["ratio"],
        expected.ratio
    );
}

#[test]
fn wide_overrides_must_be_representable_in_the_final_document() {
    #[derive(Debug, Deserialize)]
    struct Settings {
        count: u128,
    }
    for count in [u128::from(u64::MAX), u128::MAX] {
        let result = ConfigLoader::<Settings>::from_value(serde_json::json!({}))
            .env(EnvSource::from_pairs([("COUNT", count.to_string())]))
            .load();
        match serde_json::Number::from_u128(count) {
            Some(number) => {
                let loaded = result.unwrap();
                assert_eq!(loaded.count, count);
                assert_eq!(
                    loaded.report().redacted_final_value()["count"].as_number(),
                    Some(&number)
                );
            }
            None => assert!(matches!(result, Err(ConfigError::Deserialize {
                path, provenance: Some(source), ..
            }) if path == "count" && source.name == "COUNT")),
        }
    }
}

#[test]
fn native_numbers_reject_overflow_and_non_integer_input() {
    #[derive(Debug, Deserialize)]
    struct Numbers {
        port: u16,
        ratio: f32,
    }
    for (input, expected_path) in [
        (serde_json::json!({"port": 65536, "ratio": 0}), "port"),
        (serde_json::json!({"port": 1.0, "ratio": 0}), "port"),
        (serde_json::json!({"port": 80, "ratio": 1e100}), "ratio"),
    ] {
        let result = ConfigLoader::<Numbers>::from_value(input)
            .load()
            .map(|loaded| (loaded.port, loaded.ratio));
        assert!(
            matches!(result, Err(ConfigError::Deserialize { path, .. }) if path == expected_path)
        );
    }
}

#[derive(Debug, Serialize, Deserialize)]
struct Count {
    count: u32,
}
#[derive(Debug, Serialize, Deserialize)]
struct Flat {
    name: String,
    #[serde(flatten)]
    nested: Count,
}

#[test]
fn flatten_retry_preserves_successfully_deserialized_string_fields() {
    for name in ["123", "true", "null", "1.25"] {
        let loaded = ConfigLoader::new(Flat {
            name: "default".into(),
            nested: Count { count: 0 },
        })
        .env(EnvSource::from_pairs([("APP_NAME", name), ("APP_COUNT", "7")]).prefix("APP"))
        .load()
        .unwrap();
        assert_eq!(loaded.config().name, name);
        assert_eq!(loaded.config().nested.count, 7);
        assert_eq!(loaded.report().redacted_final_value()["name"], name);
        assert_eq!(loaded.report().redacted_final_value()["count"], 7);
    }
}

#[test]
fn flatten_retry_preserves_nested_strings_and_numeric_enum_names() {
    #[derive(Debug, Serialize, Deserialize)]
    enum Mode {
        #[serde(rename = "123")]
        Numeric,
    }
    #[derive(Debug, Serialize, Deserialize)]
    struct Names {
        label: String,
        mode: Mode,
    }
    #[derive(Debug, Serialize, Deserialize)]
    struct App {
        names: Names,
        #[serde(flatten)]
        count: Count,
    }
    let loaded = ConfigLoader::new(App {
        names: Names {
            label: "default".into(),
            mode: Mode::Numeric,
        },
        count: Count { count: 0 },
    })
    .env(
        EnvSource::from_pairs([
            ("APP_NAMES__LABEL", "123"),
            ("APP_NAMES__MODE", "123"),
            ("APP_COUNT", "7"),
        ])
        .prefix("APP"),
    )
    .load()
    .unwrap();
    assert_eq!(loaded.config().names.label, "123");
    assert!(matches!(loaded.config().names.mode, Mode::Numeric));
    assert_eq!(loaded.config().count.count, 7);
}

#[test]
fn flatten_retry_does_not_hide_unknown_fields() {
    #[derive(Debug, Serialize, Deserialize)]
    struct Settings {
        name: String,
    }
    #[derive(Debug, Serialize, Deserialize)]
    struct App {
        settings: Settings,
        #[serde(flatten)]
        nested: Count,
    }
    let error = ConfigLoader::new(App {
        settings: Settings {
            name: "default".into(),
        },
        nested: Count { count: 0 },
    })
    .env(
        EnvSource::from_pairs([
            ("APP_SETTINGS__NAME", "123"),
            ("APP_COUNT", "7"),
            ("APP_SETTINGS__TYPO", "extra"),
        ])
        .prefix("APP"),
    )
    .load()
    .unwrap_err();
    assert!(
        matches!(error, ConfigError::UnknownFields { fields } if fields.iter().any(|field| field.path == "settings.typo"))
    );
}

#[test]
fn custom_deserializer_errors_do_not_retry_with_reinterpreted_values() {
    #[derive(Debug, Deserialize)]
    struct App {
        #[serde(deserialize_with = "explicit_number")]
        port: u16,
    }
    fn explicit_number<'de, D: serde::Deserializer<'de>>(de: D) -> Result<u16, D::Error> {
        serde_json::Value::deserialize(de)?
            .as_u64()
            .and_then(|value| u16::try_from(value).ok())
            .ok_or_else(|| serde::de::Error::custom("expected an explicit number"))
    }

    let error = ConfigLoader::<App>::from_value(serde_json::json!({}))
        .env(EnvSource::from_pairs([("APP_PORT", "7001")]).prefix("APP"))
        .load()
        .map(|loaded| loaded.port)
        .unwrap_err();
    assert!(
        matches!(&error, ConfigError::Deserialize { path, message, .. }
        if path == "port" && message == "expected an explicit number"),
        "{error}"
    );
}

#[test]
fn untagged_enum_retry_does_not_reinterpret_unrelated_values() {
    #[derive(Debug, Deserialize)]
    #[serde(untagged)]
    enum Endpoint {
        Tcp { port: u16 },
        Local(String),
    }

    #[derive(Debug, Deserialize)]
    struct App {
        data: serde_json::Value,
        endpoint: Endpoint,
    }

    for data in ["123", "true", "null"] {
        let loaded = ConfigLoader::<App>::from_value(serde_json::json!({}))
            .env(
                EnvSource::from_pairs([("APP_DATA", data), ("APP_ENDPOINT__PORT", "7001")])
                    .prefix("APP"),
            )
            .load()
            .unwrap();
        match &loaded.endpoint {
            Endpoint::Tcp { port } => assert_eq!(*port, 7001),
            Endpoint::Local(path) => panic!("unexpected endpoint {path}"),
        }
        assert_eq!(loaded.data, data);
        assert_eq!(loaded.report().redacted_final_value()["data"], data);
    }
}

#[test]
fn flatten_errors_identify_an_empty_override_in_the_failing_object() {
    #[derive(Debug, Deserialize)]
    struct Ports {
        #[serde(flatten)]
        values: std::collections::BTreeMap<String, u16>,
    }
    #[derive(Debug, Deserialize)]
    struct App {
        data: serde_json::Value,
        ports: Ports,
    }
    let error = ConfigLoader::<App>::from_value(serde_json::json!({"data": ""}))
        .env(EnvSource::from_pairs([("APP_PORTS__HTTP", "")]).prefix("APP"))
        .load()
        .map(|loaded| (loaded.data.clone(), loaded.ports.values.len()))
        .unwrap_err();
    assert!(
        matches!(&error, ConfigError::Deserialize { path, provenance: Some(source), .. }
        if path == "ports.http" && source.name == "APP_PORTS__HTTP"),
        "{error}"
    );
}

#[test]
fn missing_flattened_fields_do_not_trigger_unrelated_scalar_conversions() {
    #[derive(Debug, Deserialize)]
    struct Server {
        label: String,
        port: u16,
    }
    #[derive(Debug, Deserialize)]
    struct App {
        #[serde(flatten)]
        server: Server,
    }
    let error = ConfigLoader::<App>::from_value(serde_json::json!({}))
        .env(EnvSource::from_pairs([("APP_LABEL", "123")]).prefix("APP"))
        .load()
        .map(|loaded| (loaded.server.label.len(), loaded.server.port))
        .unwrap_err();
    assert!(
        matches!(&error, ConfigError::Deserialize { path, message, .. }
        if path == "port" && message.contains("missing field `port`")),
        "{error}"
    );
}

#[test]
fn flatten_reports_the_field_that_still_fails_after_a_successful_conversion() {
    #[derive(Debug, Deserialize)]
    struct App {
        #[serde(flatten)]
        values: std::collections::BTreeMap<String, u32>,
    }

    let result = ConfigLoader::<App>::from_value(serde_json::json!({}))
        .env(EnvSource::from_pairs([("APP_A", "12"), ("APP_B", "invalid")]).prefix("APP"))
        .load();
    let error = result.map(|loaded| loaded.into_inner().values).unwrap_err();
    let ConfigError::Deserialize {
        path,
        provenance,
        message,
    } = error
    else {
        panic!("{error}")
    };
    assert!(
        message.contains("invalid") && !message.contains("12"),
        "{message}"
    );
    assert_eq!(path, "b");
    assert_eq!(provenance.unwrap().name, "APP_B");
}

#[test]
fn flatten_accepts_the_same_scalars_as_direct_fields() {
    #[derive(Deserialize)]
    struct Settings {
        count: u32,
        enabled: bool,
        ratio: f64,
    }
    #[derive(Deserialize)]
    struct App {
        #[serde(flatten)]
        settings: Settings,
    }
    for (raw, expected) in [("ON", true), ("off", false), ("1", true), ("0", false)] {
        let loaded = ConfigLoader::<App>::from_value(serde_json::json!({}))
            .env(
                EnvSource::from_pairs([
                    ("APP_COUNT", "007"),
                    ("APP_ENABLED", raw),
                    ("APP_RATIO", "+01.25"),
                ])
                .prefix("APP"),
            )
            .load()
            .unwrap();
        assert_eq!(loaded.settings.count, 7);
        assert_eq!(loaded.settings.enabled, expected);
        assert_eq!(loaded.settings.ratio, 1.25);
        assert_eq!(loaded.report().redacted_final_value()["enabled"], expected);
    }
}

#[test]
fn equal_scalars_do_not_move_a_sibling_type_error_to_the_previous_override() {
    #[derive(Debug, Deserialize)]
    struct Settings {
        count: u16,
        enabled: bool,
    }
    #[derive(Debug, Deserialize)]
    struct App {
        #[serde(flatten)]
        settings: Settings,
    }
    let error = ConfigLoader::<App>::from_value(serde_json::json!({"enabled": 7}))
        .env(EnvSource::from_pairs([("APP_COUNT", "7")]).prefix("APP"))
        .secret_path("enabled")
        .load()
        .map(|loaded| (loaded.settings.count, loaded.settings.enabled))
        .unwrap_err();
    assert!(
        matches!(&error, ConfigError::Deserialize { path, message, .. }
        if path != "count" && message.contains("redacted")),
        "{error}"
    );
}

#[test]
fn flattened_field_errors_render_array_indices_and_keep_their_source() {
    use std::collections::BTreeMap;

    #[derive(Debug, Deserialize)]
    struct App {
        services: Vec<Ports>,
        labels: BTreeMap<String, Ports>,
    }
    #[derive(Debug, Deserialize)]
    struct Ports {
        #[serde(flatten)]
        ports: BTreeMap<String, u16>,
    }

    for target in ["services[0].http", "labels.0.http"] {
        let error = ConfigLoader::<App>::from_value(serde_json::json!({
            "services": [{}], "labels": {"0": {}}
        }))
        .env(EnvSource::from_pairs([("SERVICE_PORT", "70000")]).with_alias("SERVICE_PORT", target))
        .secret_path(target)
        .load()
        .map(|loaded| (loaded.services[0].ports.len(), loaded.labels.len()))
        .unwrap_err();
        assert!(
            matches!(&error, ConfigError::Deserialize { path, provenance: Some(source), message }
            if path == target && source.name == "SERVICE_PORT" && message.contains("redacted")),
            "{error}"
        );
    }
}

#[test]
fn flatten_keeps_the_failed_override_path_on_overflow() {
    #[derive(Debug, Deserialize)]
    struct App {
        #[serde(flatten)]
        values: std::collections::BTreeMap<String, u16>,
    }

    for value in ["-1", "70000", "1.25", "true"] {
        let error = ConfigLoader::<App>::from_value(serde_json::json!({}))
            .env(
                EnvSource::from_pairs([("APP_A", "7"), ("APP_B", value), ("APP_C", "42")])
                    .prefix("APP"),
            )
            .load()
            .map(|loaded| loaded.into_inner().values)
            .unwrap_err();
        assert!(
            matches!(&error, ConfigError::Deserialize { path, provenance: Some(source), .. }
            if path == "b" && source.name == "APP_B"),
            "{error}"
        );
    }
}
