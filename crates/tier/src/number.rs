use std::cmp::Ordering;
use std::sync::LazyLock;

use serde_json::Number;

// A downstream crate can enable serde_json/arbitrary_precision. In that
// mode Number preserves decimal text and can represent the full u128 range.
pub(crate) static ARBITRARY_PRECISION: LazyLock<bool> =
    LazyLock::new(|| Number::from_u128(u128::MAX).is_some());

pub(crate) fn compare_json_numbers(left: &Number, right: &Number) -> Option<Ordering> {
    if let (Some(a), Some(b)) = (left.as_i128(), right.as_i128()) {
        return Some(a.cmp(&b));
    }
    if let (Some(a), Some(b)) = (left.as_f64(), right.as_f64()) {
        if a != b || left == right {
            return a.partial_cmp(&b);
        }
        if !*ARBITRARY_PRECISION {
            // The only remaining native tie is an i64/u64 and an integral
            // f64. Both fit in i128, including the float just above u64::MAX.
            return Some(
                left.as_i128()
                    .unwrap_or(a as i128)
                    .cmp(&right.as_i128().unwrap_or(b as i128)),
            );
        }
    }
    // Rounded ties and overflows require the original decimal digits.
    let a = Decimal::parse(left)?;
    let b = Decimal::parse(right)?;
    Some(match a.sign.cmp(&b.sign) {
        Ordering::Equal if a.sign < 0 => b.magnitude().cmp(&a.magnitude()),
        Ordering::Equal => a.magnitude().cmp(&b.magnitude()),
        order => order,
    })
}

#[cfg(feature = "schema")]
pub(crate) fn json_number_is_integer(value: &Number) -> bool {
    value.as_i128().is_some() || Decimal::parse(value).is_some_and(|n| n.exponent >= 0)
}

#[cfg(feature = "schema")]
pub(crate) fn finite_f64_to_i128(value: f64) -> Option<i128> {
    let min = i128::MIN as f64;
    (min..-min).contains(&value).then_some(value as i128)
}

pub(crate) fn json_number_is_multiple_of(value: &Number, factor: &Number) -> Option<bool> {
    if let (Some(value), Some(factor)) = (value.as_i128(), factor.as_i128()) {
        return (factor > 0).then(|| value % factor == 0);
    }

    let value = Decimal::parse(value)?;
    let factor = Decimal::parse(factor)?;
    if factor.sign <= 0 {
        return None;
    }
    if value.sign == 0 {
        return Some(true);
    }
    // The normalized coefficient has no trailing zeros. A finer decimal
    // place than the factor's can never be an exact multiple.
    if value.exponent < factor.exponent {
        return Some(false);
    }
    let step = integer_step(
        factor.digits.parse().ok()?,
        factor.exponent.saturating_sub(value.exponent),
    )?;
    // Keep only the remainder, so a long JSON integer need not fit in u128.
    let remainder = value.digits.bytes().try_fold(0u128, |remainder, digit| {
        let next = remainder
            .checked_mul(10)?
            .checked_add(u128::from(digit - b'0'))?;
        Some(next % step)
    })?;
    Some(remainder == 0)
}

#[cfg(feature = "schema")]
pub(crate) fn integer_multiple_step_from_json_number(number: &Number) -> Option<i128> {
    let factor = Decimal::parse(number)?;
    if factor.sign <= 0 {
        return None;
    }
    i128::try_from(integer_step(factor.digits.parse().ok()?, factor.exponent)?).ok()
}

// An integer is a multiple of a reduced fraction exactly when it is
// divisible by its numerator. Cancel powers of ten without building 10^324.
fn integer_step(mut factor: u128, exponent: i64) -> Option<u128> {
    if exponent >= 0 {
        return factor.checked_mul(10u128.checked_pow(u32::try_from(exponent).ok()?)?);
    }
    for prime in [2, 5] {
        for _ in exponent..0 {
            if !factor.is_multiple_of(prime) {
                break;
            }
            factor /= prime;
        }
    }
    Some(factor)
}

// sign * digits * 10^exponent, without leading or trailing zeros.
struct Decimal {
    sign: i8,
    digits: String,
    exponent: i64,
}

impl Decimal {
    fn parse(number: &Number) -> Option<Self> {
        let mut text = number.to_string();
        let mut exponent = 0_i64;
        if let Some(at) = text.find(['e', 'E']) {
            exponent = text[at + 1..].parse().ok()?;
            text.truncate(at);
        }
        if let Some(at) = text.find('.') {
            text.remove(at);
            exponent = exponent.checked_sub((text.len() - at) as i64)?;
        }
        let digits = text.trim_start_matches(['-', '0']);
        if digits.is_empty() {
            return Some(Self {
                sign: 0,
                digits: "0".into(),
                exponent: 0,
            });
        }
        let significant = digits.trim_end_matches('0');
        Some(Self {
            sign: if text.starts_with('-') { -1 } else { 1 },
            digits: significant.to_owned(),
            exponent: exponent.checked_add((digits.len() - significant.len()) as i64)?,
        })
    }

    fn magnitude(&self) -> (i128, &str) {
        (
            i128::from(self.exponent) + self.digits.len() as i128,
            &self.digits,
        )
    }
}

#[cfg(all(test, feature = "schema"))]
mod tests {
    use std::cmp::Ordering;

    use super::{
        compare_json_numbers, finite_f64_to_i128, json_number_is_integer,
        json_number_is_multiple_of,
    };

    #[test]
    fn finite_f64_to_i128_rejects_non_finite_and_out_of_range_values() {
        assert_eq!(finite_f64_to_i128(42.0), Some(42));
        assert_eq!(finite_f64_to_i128(-42.0), Some(-42));
        assert_eq!(finite_f64_to_i128(f64::NAN), None);
        assert_eq!(finite_f64_to_i128(f64::INFINITY), None);
        assert_eq!(finite_f64_to_i128(2.0_f64.powi(127)), None);
        assert_eq!(finite_f64_to_i128(-2.0_f64.powi(127) * 2.0), None);
    }

    #[test]
    fn json_number_is_integer_accepts_float_encoded_whole_numbers() {
        let whole = serde_json::json!(1.0);
        let fractional = serde_json::json!(1.5);

        assert!(json_number_is_integer(
            whole.as_number().expect("whole number")
        ));
        assert!(!json_number_is_integer(
            fractional.as_number().expect("fractional number")
        ));
    }

    #[test]
    fn compare_json_numbers_keeps_large_integer_float_comparisons_exact() {
        let integer = serde_json::json!(9_007_199_254_740_993_u64);
        let float = serde_json::json!(9_007_199_254_740_992.0_f64);

        assert_eq!(
            compare_json_numbers(
                integer.as_number().expect("integer"),
                float.as_number().expect("float")
            ),
            Some(Ordering::Greater)
        );
    }

    #[test]
    fn non_positive_multiples_are_invalid() {
        for factor in [0, -1] {
            assert_eq!(json_number_is_multiple_of(&1.into(), &factor.into()), None);
        }
    }

    #[test]
    fn json_number_is_multiple_of_preserves_large_integer_precision() {
        let odd = serde_json::Number::from(9_007_199_254_740_993_u64);
        let even = serde_json::Number::from(9_007_199_254_740_994_u64);
        let factor = serde_json::Number::from_f64(2.0).expect("finite factor");

        assert_eq!(json_number_is_multiple_of(&odd, &factor), Some(false));
        assert_eq!(json_number_is_multiple_of(&even, &factor), Some(true));
    }
}
