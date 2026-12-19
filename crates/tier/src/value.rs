use std::cmp::Ordering;
use std::collections::HashSet;
use std::hash::{Hash, Hasher};

use serde::Deserialize;
use serde_json::Value;

use crate::number::compare_json_numbers;

// Serde's Option<Value> treats JSON null as absent. The field default
// handles missing keys, so every value seen here is present, including null.
pub(crate) fn deserialize_present_value<'de, D: serde::Deserializer<'de>>(
    deserializer: D,
) -> Result<Option<Value>, D::Error> {
    Value::deserialize(deserializer).map(Some)
}

pub(crate) fn values_equal(left: &Value, right: &Value) -> bool {
    match (left, right) {
        (Value::Number(left), Value::Number(right)) => {
            left == right || compare_json_numbers(left, right) == Some(Ordering::Equal)
        }
        (Value::Array(left), Value::Array(right)) => {
            left.len() == right.len()
                && left
                    .iter()
                    .zip(right)
                    .all(|(left, right)| values_equal(left, right))
        }
        (Value::Object(left), Value::Object(right)) => {
            left.len() == right.len()
                && left.iter().all(|(key, left)| {
                    right
                        .get(key)
                        .is_some_and(|right| values_equal(left, right))
                })
        }
        _ => left == right,
    }
}

// JSON Schema compares numbers by value, including inside arrays and objects.
// serde_json's own Eq and Hash distinguish 1 from 1.0.
pub(crate) struct ValueKey<'a>(pub(crate) &'a Value);

impl PartialEq for ValueKey<'_> {
    fn eq(&self, other: &Self) -> bool {
        values_equal(self.0, other.0)
    }
}

impl Eq for ValueKey<'_> {}

impl Hash for ValueKey<'_> {
    fn hash<H: Hasher>(&self, state: &mut H) {
        std::mem::discriminant(self.0).hash(state);
        match self.0 {
            // Rounding may give distinct large integers the same hash. Eq
            // still compares them exactly. Both signs of zero must hash alike.
            Value::Number(n) => n
                .as_f64()
                .map(|f| if f == 0.0 { 0 } else { f.to_bits() })
                .hash(state),
            Value::Array(items) => {
                items.len().hash(state);
                for item in items {
                    ValueKey(item).hash(state);
                }
            }
            Value::Object(object) => {
                // Object order can vary when a downstream crate enables preserve_order.
                let mut entries = object
                    .iter()
                    .map(|(k, v)| (k, ValueKey(v)))
                    .collect::<Vec<_>>();
                entries.sort_unstable_by_key(|(key, _)| *key);
                entries.hash(state);
            }
            scalar => scalar.hash(state),
        }
    }
}

pub(crate) fn values_are_unique(values: &[Value]) -> bool {
    let mut seen = HashSet::with_capacity(values.len());
    values.iter().all(|value| seen.insert(ValueKey(value)))
}

#[cfg(feature = "schema")]
pub(crate) fn values_contain(values: &[Value], value: &Value) -> bool {
    values.iter().any(|existing| values_equal(existing, value))
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::{values_are_unique, values_equal};

    #[test]
    fn unique_values_use_mathematical_equality_even_inside_objects() {
        let a = json!({ "x": [1, -0.0], "y": true });
        let b = json!({ "y": true, "x": [1.0, 0] });
        assert!(!values_are_unique(&[a, b]));
        assert!(values_are_unique(&[
            json!(9_007_199_254_740_992.0),
            json!(9_007_199_254_740_993_u64),
            json!(u64::MAX),
            json!(18_446_744_073_709_551_616.0),
        ]));
    }

    #[test]
    fn value_equality_treats_numbers_mathematically() {
        assert!(values_equal(&json!(1), &json!(1.0)));
        assert!(values_equal(
            &json!([1, { "port": 8080 }]),
            &json!([1.0, { "port": 8080.0 }])
        ));
        assert!(!values_equal(&json!(1), &json!(1.5)));
    }

    #[test]
    fn an_integral_float_compares_using_the_stored_representation() {
        let binary = 1_000_000_000_000_000_128_u64;
        let decimal = 1_000_000_000_000_000_100_u64;
        let float = json!(binary as f64);
        let (same, different) = if serde_json::Number::from_u128(u128::MAX).is_some() {
            (decimal, binary)
        } else {
            (binary, decimal)
        };
        assert!(values_equal(&float, &json!(same)));
        assert!(!values_equal(&float, &json!(different)));
    }
}
