use serde_json::{Map, Number, Value};

pub(in crate::schema::example) fn number_example(
    object: &Map<String, Value>,
    preferred: Option<f64>,
    accepts: impl Fn(&Value) -> bool,
) -> Option<Value> {
    let bound = |key| object.get(key).and_then(Value::as_f64);
    let lower = ["minimum", "exclusiveMinimum"]
        .into_iter()
        .filter_map(bound)
        .reduce(f64::max);
    let upper = ["maximum", "exclusiveMaximum"]
        .into_iter()
        .filter_map(bound)
        .reduce(f64::min);
    let step = object
        .get("multipleOf")
        .and_then(Value::as_f64)
        .filter(|step| *step > 0.0);
    let try_candidate = |candidate: f64| {
        Number::from_f64(candidate)
            .map(Value::Number)
            .filter(&accepts)
    };

    if let Some(base) = preferred {
        for attempt in 1..=1024 {
            let offset = step.unwrap_or(1.0) * f64::from(attempt);
            let above = base + offset;
            let below = base - offset;
            if upper.is_some_and(|bound| above > bound) && lower.is_some_and(|bound| below < bound)
            {
                break;
            }
            if let Some(value) = try_candidate(above).or_else(|| try_candidate(below)) {
                return Some(value);
            }
        }
    }

    if let Some(step) = step {
        let starts = [
            lower.map(|bound| ((bound / step).ceil(), 1.0)),
            upper.map(|bound| ((bound / step).floor(), -1.0)),
            Some((0.0, 1.0)),
        ];
        for (start, direction) in starts.into_iter().flatten() {
            for index in 0..=4 {
                let candidate = (start + direction * f64::from(index)) * step;
                // Decimal multiplication (e.g. 3 * 0.1) can round one ULP
                // away from the JSON decimal that satisfies multipleOf.
                if let Some(value) = [candidate, candidate.next_down(), candidate.next_up()]
                    .into_iter()
                    .find_map(try_candidate)
                {
                    return Some(value);
                }
            }
        }
    }

    if let Some(zero) = try_candidate(0.0) {
        return Some(zero);
    }
    for key in ["minimum", "maximum"] {
        if let Some(bound) = object
            .get(key)
            .filter(|value| value.is_number() && accepts(value))
        {
            return Some(bound.clone());
        }
    }

    if let (Some(lower), Some(upper)) = (lower, upper)
        && let Some(value) = try_candidate(lower.midpoint(upper))
    {
        return Some(value);
    }
    lower
        .and_then(|bound| try_candidate(bound.next_up()))
        .or_else(|| upper.and_then(|bound| try_candidate(bound.next_down())))
}
