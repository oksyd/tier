use std::collections::{BTreeSet, HashSet};

use serde_json::Value;

use super::super::build_array::merge_fixed_array_examples;
use super::super::matches::example_matches_schema;
use super::constraints::array_requires_unique_items;
use super::unique::uniquify_array_example_items;
use crate::schema::count::{keyword_u64, usize_saturating};
use crate::value::ValueKey;

pub(in crate::schema::example) fn required_contains_item_count(
    object: &serde_json::Map<String, Value>,
) -> usize {
    if !object.contains_key("contains") {
        return 0;
    }

    keyword_u64(object, "minContains").map_or(1, usize_saturating)
}

pub(crate) fn required_contains_additional_items_for_docs(
    object: &serde_json::Map<String, Value>,
    root: &Value,
) -> usize {
    let Some(contains) = object.get("contains") else {
        return 0;
    };

    let required_matches = required_contains_item_count(object);
    if required_matches == 0 {
        return 0;
    }

    let mut merged = None;
    merge_fixed_array_examples(object, root, &mut BTreeSet::new(), &mut merged);
    let Some(Value::Array(mut fixed)) = merged else {
        return required_matches;
    };
    let unique = array_requires_unique_items(object);
    if unique {
        uniquify_array_example_items(&mut fixed, object, root);
    }
    required_matches.saturating_sub(count_matching_example_items(&fixed, contains, root, unique))
}

pub(in crate::schema::example) fn count_matching_example_items(
    values: &[Value],
    schema: &Value,
    root: &Value,
    unique_items: bool,
) -> usize {
    let mut seen = HashSet::new();
    values
        .iter()
        .filter(|value| {
            (!unique_items || seen.insert(ValueKey(value)))
                && example_matches_schema(value, schema, root, &mut BTreeSet::new())
        })
        .count()
}
