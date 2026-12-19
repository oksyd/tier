use serde_json::Value;

use super::input::InputValue;

mod delimited;
mod env;

pub(super) use self::env::parse_env_override_value;

pub(super) struct ParsedOverride {
    pub(super) value: Value,
    // Raw text and decoder output may be coerced. Explicit JSON keeps its types.
    pub(super) coerce_strings: bool,
}

pub(super) fn parse_override_value(raw: &str) -> Result<ParsedOverride, String> {
    let trimmed = raw.trim();
    if trimmed.starts_with(['{', '[', '"']) {
        let InputValue(value) = serde_json::from_str(trimmed)
            .map_err(|error| format!("invalid explicit JSON override: {error}"))?;
        return Ok(ParsedOverride {
            value,
            coerce_strings: false,
        });
    }
    Ok(ParsedOverride {
        value: Value::String(raw.to_owned()),
        coerce_strings: true,
    })
}
