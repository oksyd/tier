use std::fmt::{self, Display, Formatter};

use serde_json::Number;

use super::super::ValidationNumber;

impl ValidationNumber {
    /// Returns the numeric value as `f64`, when representable.
    #[must_use]
    pub fn as_f64(&self) -> Option<f64> {
        match self {
            Self::Finite(number) => number.as_f64(),
            Self::Invalid(_) => None,
        }
    }

    /// Returns `true` when the bound is a finite JSON-compatible number.
    #[must_use]
    pub fn is_finite(&self) -> bool {
        matches!(self, Self::Finite(_))
    }

    /// Returns the bound rendered as a JSON value.
    #[must_use]
    pub fn as_json_value(&self) -> serde_json::Value {
        match self {
            Self::Finite(number) => serde_json::Value::Number(number.clone()),
            Self::Invalid(value) => serde_json::Value::String(value.clone()),
        }
    }
}

impl Display for ValidationNumber {
    fn fmt(&self, f: &mut Formatter<'_>) -> fmt::Result {
        match self {
            Self::Finite(number) => Display::fmt(number, f),
            Self::Invalid(value) => Display::fmt(value, f),
        }
    }
}

macro_rules! impl_from_integer {
    ($($ty:ty),* $(,)?) => {
        $(
            impl From<$ty> for ValidationNumber {
                fn from(value: $ty) -> Self {
                    Self::Finite(value.into())
                }
            }
        )*
    };
}

impl_from_integer!(i8, i16, i32, i64, isize, u8, u16, u32, u64, usize);

impl From<i128> for ValidationNumber {
    fn from(value: i128) -> Self {
        // Keep the public bounds independent of serde_json/arbitrary_precision
        // being selected by another crate in the dependency graph.
        i64::try_from(value)
            .map(Self::from)
            .or_else(|_| u64::try_from(value).map(Self::from))
            .unwrap_or_else(|_| Self::Invalid(value.to_string()))
    }
}

impl From<u128> for ValidationNumber {
    fn from(value: u128) -> Self {
        u64::try_from(value).map_or_else(|_| Self::Invalid(value.to_string()), Self::from)
    }
}

impl From<f32> for ValidationNumber {
    fn from(value: f32) -> Self {
        Self::from(f64::from(value))
    }
}

impl From<f64> for ValidationNumber {
    fn from(value: f64) -> Self {
        Number::from_f64(value).map_or_else(|| Self::Invalid(value.to_string()), Self::Finite)
    }
}

#[cfg(test)]
mod tests {
    use super::ValidationNumber;

    #[test]
    fn validation_number_accepts_json_representable_wide_integers() {
        assert!(matches!(
            ValidationNumber::from(i128::from(u64::MAX)),
            ValidationNumber::Finite(_)
        ));
        assert!(matches!(
            ValidationNumber::from(u128::from(u64::MAX)),
            ValidationNumber::Finite(_)
        ));
    }

    #[test]
    fn validation_number_marks_unrepresentable_wide_integers_invalid() {
        assert!(matches!(
            ValidationNumber::from(i128::from(i64::MIN) - 1),
            ValidationNumber::Invalid(_)
        ));
        assert!(matches!(
            ValidationNumber::from(u128::from(u64::MAX) + 1),
            ValidationNumber::Invalid(_)
        ));
    }
}
