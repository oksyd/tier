use serde_json::{Number, Value};

use crate::number::{compare_json_numbers, json_number_is_multiple_of};

mod integer;
mod real;

pub(super) use self::integer::integer_example;
pub(super) use self::real::number_example;

pub(super) fn number_matches_numeric_schema(
    number: &Number,
    object: &serde_json::Map<String, Value>,
) -> bool {
    if let Some(minimum) = object.get("minimum").and_then(Value::as_number)
        && compare_json_numbers(number, minimum).is_some_and(|ordering| ordering.is_lt())
    {
        return false;
    }
    if let Some(maximum) = object.get("maximum").and_then(Value::as_number)
        && compare_json_numbers(number, maximum).is_some_and(|ordering| ordering.is_gt())
    {
        return false;
    }
    if let Some(minimum) = object.get("exclusiveMinimum").and_then(Value::as_number)
        && compare_json_numbers(number, minimum).is_some_and(|ordering| !ordering.is_gt())
    {
        return false;
    }
    if let Some(maximum) = object.get("exclusiveMaximum").and_then(Value::as_number)
        && compare_json_numbers(number, maximum).is_some_and(|ordering| !ordering.is_lt())
    {
        return false;
    }

    object
        .get("multipleOf")
        .and_then(Value::as_number)
        .is_none_or(|factor| json_number_is_multiple_of(number, factor) == Some(true))
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use crate::schema::example::config_example_from_schema;

    #[test]
    fn integer_examples_follow_the_step_in_both_directions() {
        let negative = json!({"type":"integer", "maximum":-3, "multipleOf":2});
        assert_eq!(config_example_from_schema(&negative), -4);

        let sparse = json!({
            "type":"integer", "minimum":1, "multipleOf":20_000, "not":{"const":20_000}
        });
        assert_eq!(config_example_from_schema(&sparse), 40_000);
    }

    #[test]
    fn decimal_examples_can_use_an_interior_multiple() {
        let schema = json!({
            "type":"number", "exclusiveMinimum":0.2, "maximum":0.39, "multipleOf":0.1
        });
        assert_eq!(config_example_from_schema(&schema), 0.3);
    }

    #[test]
    fn unique_number_examples_can_move_from_an_integer_to_a_fraction() {
        let schema = json!({
            "type":"array", "minItems":2, "uniqueItems":true,
            "items":{"type":"number","example":1,"minimum":1,"maximum":1.5,"multipleOf":0.5}
        });
        assert_eq!(config_example_from_schema(&schema), json!([1, 1.5]));
    }
}
