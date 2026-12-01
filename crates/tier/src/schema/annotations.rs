mod field;
mod redaction;
mod traversal;
mod validation;

use serde_json::Value;

use crate::ConfigMetadata;

use self::traversal::annotate_schema_path;

pub(super) use self::redaction::{
    is_secret_schema_node, redact_example_value, redact_secret_schema_examples,
};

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
        serde_json::to_value(metadata.checks().collect::<Vec<_>>())
            .unwrap_or_else(|_| Value::Array(Vec::new())),
    );
}
