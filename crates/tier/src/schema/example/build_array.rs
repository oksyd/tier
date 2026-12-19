use std::collections::BTreeSet;

use serde_json::{Map, Value};

use super::array::{
    additional_example_item_count, additional_items_schema, array_requires_unique_items,
    available_additional_array_slots, count_matching_example_items, fixed_item_count,
    required_contains_item_count, uniquify_array_example_items, uniquify_example_value,
};
use super::{build_example_value, merge_example_value};
use crate::schema::count::{available_slots, keyword_u64};

pub(super) fn merge_array_examples(
    object: &Map<String, Value>,
    root: &Value,
    visited_refs: &mut BTreeSet<String>,
    merged: &mut Option<Value>,
) {
    merge_fixed_array_examples(object, root, visited_refs, merged);
    let Some(schema) = additional_items_schema(object) else {
        return;
    };
    let existing_len = merged
        .as_ref()
        .and_then(Value::as_array)
        .map_or(0, Vec::len);
    if existing_len < fixed_item_count(object) {
        return;
    }

    let count = additional_example_item_count(object, existing_len);
    append_items(merged, schema, root, visited_refs, count, false);
}

pub(super) fn merge_fixed_array_examples(
    object: &Map<String, Value>,
    root: &Value,
    visited_refs: &mut BTreeSet<String>,
    merged: &mut Option<Value>,
) {
    let limit = available_slots(keyword_u64(object, "maxItems"), 0);
    for key in ["prefixItems", "items"] {
        let Some(items) = object.get(key).and_then(Value::as_array) else {
            continue;
        };
        let rendered: Vec<_> = items
            .iter()
            .take(limit)
            .map_while(|child| build_example_value(child, root, visited_refs, None))
            .collect();
        if !rendered.is_empty() {
            merge_example_value(merged, Value::Array(rendered));
        }
    }
}

pub(super) fn merge_contains_array_examples(
    object: &Map<String, Value>,
    root: &Value,
    visited_refs: &mut BTreeSet<String>,
    merged: &mut Option<Value>,
) {
    let Some(contains) = object.get("contains") else {
        return;
    };
    let required = required_contains_item_count(object);
    if required == 0 {
        return;
    }

    let unique = array_requires_unique_items(object);
    let items = merged
        .as_mut()
        .and_then(Value::as_array_mut)
        .map_or(&mut [][..], Vec::as_mut_slice);
    if unique {
        uniquify_array_example_items(items, object, root);
    }
    let matched = count_matching_example_items(items, contains, root, unique);
    let count = required
        .saturating_sub(matched)
        .min(available_additional_array_slots(object, items.len()));
    append_items(merged, contains, root, visited_refs, count, unique);
}

fn append_items(
    merged: &mut Option<Value>,
    schema: &Value,
    root: &Value,
    visited_refs: &mut BTreeSet<String>,
    count: usize,
    unique: bool,
) {
    if count == 0 {
        return;
    }
    let Some(example) = build_example_value(schema, root, visited_refs, None) else {
        merged.get_or_insert_with(|| Value::Array(Vec::new()));
        return;
    };
    let mut items = match merged.take() {
        Some(Value::Array(items)) => items,
        _ => Vec::new(),
    };
    // minItems and minContains can exceed the platform's Vec capacity.
    if items.try_reserve(count).is_err() {
        *merged = Some(Value::Array(items));
        return;
    }
    if unique {
        for _ in 0..count {
            let item = uniquify_example_value(&example, schema, root, &items)
                .unwrap_or_else(|| example.clone());
            items.push(item);
        }
    } else {
        items.extend(std::iter::repeat_n(example, count));
    }
    *merged = Some(Value::Array(items));
}
