use std::iter::successors;

use serde_json::{Map, Number, Value};

use crate::number::{finite_f64_to_i128, integer_multiple_step_from_json_number};

pub(in crate::schema::example) fn integer_example(
    object: &Map<String, Value>,
    preferred: Option<i128>,
    accepts: impl Fn(&Value) -> bool,
) -> Option<Value> {
    let min = integer_lower_bound(object);
    let lower = min.unwrap_or(i128::MIN);
    let upper = integer_upper_bound(object).unwrap_or(i128::MAX);
    if lower > upper {
        return None;
    }

    let step = object
        .get("multipleOf")
        .and_then(Value::as_number)
        .map_or(Some(1), integer_multiple_step_from_json_number);
    let Some(step) = step else {
        // A positive step larger than i128 leaves zero as the only candidate.
        return Some(Value::from(0)).filter(accepts);
    };

    let origin = preferred.or(min).unwrap_or(0).clamp(lower, upper);
    let remainder = origin.rem_euclid(step);
    let (next, previous) = if remainder == 0 {
        (Some(origin), origin.checked_sub(step))
    } else {
        (
            origin.checked_add(step - remainder),
            origin.checked_sub(remainder),
        )
    };

    // Other constraints (e.g. "not") can reject every multiple. Never scan
    // a whole machine-sized range just to generate an example.
    let above = successors(next, |n| n.checked_add(step)).take_while(|n| *n <= upper);
    let below = successors(previous, |n| n.checked_sub(step)).take_while(|n| *n >= lower);
    above
        .take(10_000)
        .chain(below.take(10_000))
        .chain([upper, 0])
        .filter_map(Number::from_i128)
        .map(Value::Number)
        .find(accepts)
}

fn integer_lower_bound(object: &Map<String, Value>) -> Option<i128> {
    let inclusive = object.get("minimum").and_then(schema_number_ceil);
    let exclusive = object
        .get("exclusiveMinimum")
        .and_then(schema_number_floor)
        .and_then(|minimum| minimum.checked_add(1));
    inclusive.into_iter().chain(exclusive).max()
}

fn integer_upper_bound(object: &Map<String, Value>) -> Option<i128> {
    let inclusive = object.get("maximum").and_then(schema_number_floor);
    let exclusive = object
        .get("exclusiveMaximum")
        .and_then(schema_number_ceil)
        .and_then(|maximum| maximum.checked_sub(1));
    inclusive.into_iter().chain(exclusive).min()
}

fn schema_number_floor(value: &Value) -> Option<i128> {
    let number = value.as_number()?;
    number
        .as_i128()
        .or_else(|| finite_f64_to_i128(number.as_f64()?.floor()))
}

fn schema_number_ceil(value: &Value) -> Option<i128> {
    let number = value.as_number()?;
    number
        .as_i128()
        .or_else(|| finite_f64_to_i128(number.as_f64()?.ceil()))
}
