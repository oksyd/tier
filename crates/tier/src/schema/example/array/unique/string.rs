use std::collections::BTreeSet;

use serde_json::Value;

use super::super::super::fallback::MAX_GENERATED_STRING_LENGTH;

pub(super) fn uniquify_string_example(
    text: &str,
    schema: &Value,
    accepts: impl Fn(&Value) -> bool,
) -> Option<Value> {
    let suffixed = (1..=1024).flat_map(|attempt| {
        [
            Value::String(format!("{text}-{attempt}")),
            Value::String(format!("{text}_{attempt}")),
            Value::String(format!("item{attempt}")),
            Value::String(format!("value{attempt}")),
        ]
    });
    constrained_string_unique_candidates(text, schema)
        .into_iter()
        .chain(suffixed)
        .find(accepts)
}

fn constrained_string_unique_candidates(text: &str, schema: &Value) -> Vec<Value> {
    let min_length = schema
        .get("minLength")
        .and_then(Value::as_u64)
        .and_then(|length| usize::try_from(length).ok())
        .unwrap_or(0);
    let max_length = schema
        .get("maxLength")
        .and_then(Value::as_u64)
        .and_then(|length| usize::try_from(length).ok());

    let mut lengths = BTreeSet::new();
    let text_length = text.chars().count();
    if text_length > 0 {
        lengths.insert(text_length);
    }
    if min_length > 0 {
        lengths.insert(min_length);
    }
    if let Some(max_length) = max_length
        && max_length > 0
    {
        lengths.insert(max_length);
    }

    let mut candidates = Vec::new();
    for length in lengths {
        if length > MAX_GENERATED_STRING_LENGTH
            || max_length.is_some_and(|max_length| length > max_length)
            || length < min_length
        {
            continue;
        }
        for seed in ['a', 'b', 'c', 'x', 'y', 'z', '0', '1', '2', 'A', 'B', 'C'] {
            let candidate = std::iter::repeat_n(seed, length).collect::<String>();
            if candidate != text {
                candidates.push(Value::String(candidate));
            }
        }
    }

    candidates
}
