use std::collections::{BTreeSet, HashSet};

use serde_json::{Map, Value, json};

mod string;

use self::string::uniquify_string_example;
use super::super::matches::example_matches_schema;
use super::super::numeric::{integer_example, number_example};
use super::constraints::additional_items_schema;
use crate::value::{ValueKey, values_are_unique, values_contain};

fn array_item_schema(object: &Map<String, Value>, index: usize) -> Option<&Value> {
    for key in ["prefixItems", "items"] {
        if let Some(tuple) = object.get(key).and_then(Value::as_array)
            && let Some(schema) = tuple.get(index)
        {
            return Some(schema);
        }
    }
    additional_items_schema(object).filter(|schema| !matches!(schema, Value::Bool(false)))
}

pub(in crate::schema::example) fn uniquify_array_example_items(
    items: &mut [Value],
    object: &Map<String, Value>,
    root: &Value,
) {
    if values_are_unique(items) {
        return;
    }
    for index in 1..items.len() {
        let seen = &items[..index];
        let item = &items[index];
        if !values_contain(seen, item) {
            continue;
        }
        let Some(schema) = array_item_schema(object, index) else {
            continue;
        };
        // The duplicate is already in the prefix, so the entire slice can
        // reserve later tuple values without copying or removing this item.
        if index + 1 < items.len()
            && let Some(unique) = uniquify_example_value(item, schema, root, items)
        {
            items[index] = unique;
        } else if let Some(unique) = uniquify_example_value(item, schema, root, seen) {
            items[index] = unique;
        }
    }
}

pub(in crate::schema::example) fn uniquify_example_value(
    value: &Value,
    schema: &Value,
    root: &Value,
    existing: &[Value],
) -> Option<Value> {
    let taken: HashSet<_> = existing.iter().map(ValueKey).collect();
    if !taken.contains(&ValueKey(value)) {
        return Some(value.clone());
    }
    let accepts = |candidate: &Value| {
        !taken.contains(&ValueKey(candidate))
            && example_matches_schema(candidate, schema, root, &mut BTreeSet::new())
    };

    if let Some(values) = schema.get("enum").and_then(Value::as_array) {
        return values.iter().find(|value| accepts(value)).cloned();
    }

    let specialized = match value {
        Value::String(text) => uniquify_string_example(text, schema, accepts),
        Value::Number(number) => {
            let empty = Map::new();
            let object = schema.as_object().unwrap_or(&empty);
            number
                .as_i128()
                .and_then(|base| integer_example(object, Some(base), accepts))
                .or_else(|| number_example(object, number.as_f64(), accepts))
        }
        Value::Bool(flag) => Some(Value::Bool(!flag)).filter(accepts),
        _ => None,
    };

    specialized.or_else(|| {
        [
            Value::Null,
            false.into(),
            true.into(),
            0.into(),
            1.into(),
            "example".into(),
            "value".into(),
            json!([]),
            json!([null]),
            json!({}),
            json!({"example": true}),
        ]
        .into_iter()
        .find(accepts)
    })
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use crate::schema::example::config_example_from_schema;

    #[test]
    fn unique_examples_use_enum_values_of_any_type() {
        for allowed in [json!([4, 50_000]), json!([{"id": 1}, {"id": 2}])] {
            let schema = json!({
                "type": "array", "minItems": 2, "uniqueItems": true, "items": {"enum": allowed}
            });
            assert_eq!(config_example_from_schema(&schema), allowed);
        }
    }

    #[test]
    fn examples_redact_nested_fields_after_selecting_distinct_items() {
        let schema = json!({
            "type": "array", "minItems": 2, "uniqueItems": true,
            "items": {
                "type": "object",
                "properties": {"token": {"type": "string", "writeOnly": true}},
                "enum": [{"id": 1, "token": "one"}, {"id": 2, "token": "two"}]
            }
        });
        assert_eq!(
            config_example_from_schema(&schema),
            json!([
                {"id": 1, "token": "<secret>"}, {"id": 2, "token": "<secret>"}
            ])
        );
    }
}
