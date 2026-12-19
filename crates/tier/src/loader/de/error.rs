use std::fmt;

use serde::de::{Expected, Unexpected};
use serde_json::Value;

#[derive(Debug)]
pub(in crate::loader) struct ValueDeError {
    message: String,
    pub(super) rejected: Rejected,
    pub(super) expected: String,
}

// Serde's flatten buffer preserves the identity of borrowed strings but
// reports errors at the parent object, including overflows after conversion.
#[derive(Debug)]
pub(super) enum Rejected {
    String(usize),
    Scalar(Value),
    Field(&'static str),
    Untagged,
    Other,
}

impl ValueDeError {
    fn invalid(kind: &str, unexpected: Unexpected<'_>, expected: &dyn Expected) -> Self {
        let expected = expected.to_string();
        let rejected = match unexpected {
            Unexpected::Str(raw) => Rejected::String(raw.as_ptr().addr()),
            Unexpected::Signed(n) => Rejected::Scalar(n.into()),
            Unexpected::Unsigned(n) => Rejected::Scalar(n.into()),
            Unexpected::Float(n) => Rejected::Scalar(n.into()),
            Unexpected::Bool(b) => Rejected::Scalar(b.into()),
            Unexpected::Unit => Rejected::Scalar(Value::Null),
            _ => Rejected::Other,
        };
        Self {
            message: format!("invalid {kind}: {unexpected}, expected {expected}"),
            rejected,
            expected,
        }
    }
}

impl fmt::Display for ValueDeError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.message)
    }
}

impl std::error::Error for ValueDeError {}

impl serde::de::Error for ValueDeError {
    fn custom<T: fmt::Display>(message: T) -> Self {
        let message = message.to_string();
        // Serde discards the individual variant errors and exposes only this
        // diagnostic. Other custom errors must remain authoritative.
        let rejected = if message.starts_with("data did not match any variant of untagged enum ") {
            Rejected::Untagged
        } else {
            Rejected::Other
        };
        Self {
            message,
            rejected,
            expected: String::new(),
        }
    }

    fn invalid_type(unexpected: Unexpected<'_>, expected: &dyn Expected) -> Self {
        Self::invalid("type", unexpected, expected)
    }

    fn invalid_value(unexpected: Unexpected<'_>, expected: &dyn Expected) -> Self {
        Self::invalid("value", unexpected, expected)
    }

    fn missing_field(field: &'static str) -> Self {
        Self {
            rejected: Rejected::Field(field),
            ..Self::custom(format_args!("missing field `{field}`"))
        }
    }

    fn duplicate_field(field: &'static str) -> Self {
        Self {
            rejected: Rejected::Field(field),
            ..Self::custom(format_args!("duplicate field `{field}`"))
        }
    }
}
