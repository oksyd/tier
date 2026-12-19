mod field;
mod redaction;
mod traversal;
mod validation;

use serde_json::Value;

use crate::ConfigMetadata;

use self::traversal::annotate_schema_path;

pub(crate) use self::redaction::is_secret_schema_node;
pub(super) use self::redaction::{redact_secret_schema_examples, redact_value_for_schema};

/// A diagnostic may outlive the condition that selected a branch. Protect
/// fields marked sensitive in any schema applying to the same instance.
pub(crate) fn schema_branches(
    object: &serde_json::Map<String, Value>,
) -> impl Iterator<Item = &Value> {
    let alternatives = ["allOf", "anyOf", "oneOf"]
        .into_iter()
        .filter_map(|key| object.get(key)?.as_array())
        .flatten();
    let conditions = ["if", "then", "else"]
        .into_iter()
        .filter_map(|key| object.get(key));
    let dependencies = ["dependentSchemas", "dependencies"]
        .into_iter()
        .filter_map(|key| object.get(key)?.as_object())
        .flat_map(|schemas| schemas.values().filter(|schema| schema.is_object()));
    alternatives.chain(conditions).chain(dependencies)
}

pub(crate) fn annotate_json_schema(schema: &Value, metadata: &ConfigMetadata) -> Value {
    let mut annotated = schema.clone();
    apply_root_checks(&mut annotated, metadata);

    for field in metadata.fields() {
        let effective = metadata
            .effective_field_for_path_with_intent(&field.path, &field.path_explicit_array_segments)
            .unwrap_or_else(|| field.clone());
        annotate_schema_path(
            &mut annotated,
            schema,
            &field.path,
            &field.path_explicit_array_segments,
            &effective,
        );
    }

    let snapshot = annotated.clone();
    redact_secret_schema_examples(&mut annotated, &snapshot);
    annotated
}

fn apply_root_checks(schema: &mut Value, metadata: &ConfigMetadata) {
    let Some(object) = schema.as_object_mut() else {
        return;
    };
    if metadata.check_specs().is_empty() {
        return;
    }

    object.insert(
        "x-tier-checks".to_owned(),
        serde_json::json!(metadata.checks().collect::<Vec<_>>()),
    );
}
