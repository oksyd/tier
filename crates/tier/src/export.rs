use serde::Serialize;

pub(crate) fn json_pretty<T>(value: &T, fallback: &str) -> String
where
    T: Serialize,
{
    serde_json::to_string_pretty(value).unwrap_or_else(|_| fallback.to_owned())
}
