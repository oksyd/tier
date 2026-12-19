use std::fmt::{self, Display, Formatter};

use super::super::{ValidationNumber, ValidationValue};

impl Display for ValidationValue {
    fn fmt(&self, f: &mut Formatter<'_>) -> fmt::Result {
        match &self.0 {
            serde_json::Value::String(value) => write!(f, "{value:?}"),
            value => Display::fmt(value, f),
        }
    }
}

impl From<bool> for ValidationValue {
    fn from(value: bool) -> Self {
        Self(serde_json::Value::Bool(value))
    }
}

impl From<String> for ValidationValue {
    fn from(value: String) -> Self {
        Self(serde_json::Value::String(value))
    }
}

impl From<&str> for ValidationValue {
    fn from(value: &str) -> Self {
        Self(serde_json::Value::String(value.to_owned()))
    }
}

macro_rules! impl_from_number {
    ($($ty:ty),* $(,)?) => {
        $(
            impl From<$ty> for ValidationValue {
                fn from(value: $ty) -> Self {
                    Self(ValidationNumber::from(value).as_json_value())
                }
            }
        )*
    };
}

impl_from_number!(
    i8, i16, i32, i64, i128, isize, u8, u16, u32, u64, u128, usize, f32, f64
);

#[cfg(test)]
mod tests {
    use serde_json::Value;

    use super::ValidationValue;

    #[test]
    fn validation_value_accepts_json_representable_wide_integers() {
        assert!(matches!(
            ValidationValue::from(i128::from(u64::MAX)).0,
            Value::Number(_)
        ));
        assert!(matches!(
            ValidationValue::from(u128::from(u64::MAX)).0,
            Value::Number(_)
        ));
    }

    #[test]
    fn validation_value_falls_back_to_string_for_unrepresentable_wide_integers() {
        assert!(matches!(
            ValidationValue::from(i128::from(i64::MIN) - 1).0,
            Value::String(_)
        ));
        assert!(matches!(
            ValidationValue::from(u128::from(u64::MAX) + 1).0,
            Value::String(_)
        ));
    }
}
