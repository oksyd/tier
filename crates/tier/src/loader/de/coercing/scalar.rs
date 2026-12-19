use serde_json::Value;

pub(super) fn parse_bool(raw: &str) -> Option<bool> {
    let raw = raw.trim();
    if raw.eq_ignore_ascii_case("true")
        || raw.eq_ignore_ascii_case("yes")
        || raw.eq_ignore_ascii_case("y")
        || raw.eq_ignore_ascii_case("on")
        || raw == "1"
    {
        return Some(true);
    }

    if raw.eq_ignore_ascii_case("false")
        || raw.eq_ignore_ascii_case("no")
        || raw.eq_ignore_ascii_case("n")
        || raw.eq_ignore_ascii_case("off")
        || raw == "0"
    {
        return Some(false);
    }

    None
}

pub(in crate::loader::de) fn buffered_scalar(raw: &str, expects_bool: bool) -> Option<Value> {
    if raw == "null" {
        return Some(Value::Null);
    }
    if expects_bool {
        return parse_bool(raw).map(Value::Bool);
    }
    if let Ok(integer) = raw.parse::<i64>() {
        return Some(integer.into());
    }
    if let Ok(integer) = raw.parse::<u64>() {
        return Some(integer.into());
    }
    if let Some(boolean) = parse_bool(raw) {
        return Some(Value::Bool(boolean));
    }
    serde_json::Number::from_f64(raw.parse().ok()?).map(Value::Number)
}
