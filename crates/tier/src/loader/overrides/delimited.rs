use serde_json::{Map, Value};

pub(super) fn parse_csv(raw: &str) -> Result<Value, String> {
    fields(raw)
        .map(|field| decode_field(field, "csv").map(Value::String))
        .collect::<Result<_, _>>()
        .map(Value::Array)
}

pub(super) fn parse_key_value_map(raw: &str) -> Result<Value, String> {
    let mut map = Map::new();
    for field in fields(raw) {
        let entry;
        let (key, value) = if field.starts_with('"') {
            entry = decode_field(field, "key_value_map")?;
            let (key, value) = split_entry(&entry)?;
            (key, value.to_owned())
        } else {
            let (key, value) = split_entry(field)?;
            if key.contains('"') {
                return Err("unexpected quote in key_value_map key".to_owned());
            }
            (key, decode_field(value.trim(), "key_value_map")?)
        };
        if map.insert(key.to_owned(), Value::String(value)).is_some() {
            return Err(format!("duplicate key_value_map key `{key}`"));
        }
    }
    Ok(Value::Object(map))
}

fn split_entry(entry: &str) -> Result<(&str, &str), String> {
    let (key, value) = entry
        .split_once('=')
        .ok_or_else(|| format!("invalid key_value_map entry `{entry}`, expected key=value"))?;
    let key = key.trim();
    if key.is_empty() {
        return Err("key_value_map entries must not use an empty key".to_owned());
    }
    Ok((key, value))
}

// Escaped quotes occur in pairs and therefore leave the quoting state unchanged.
fn fields(raw: &str) -> impl Iterator<Item = &str> {
    let mut quoted = false;
    raw.split(move |ch| {
        if ch == '"' {
            quoted = !quoted;
        }
        ch == ',' && !quoted
    })
    .map(str::trim)
    .filter(|field| !field.is_empty())
}

fn decode_field(field: &str, context: &str) -> Result<String, String> {
    let Some(mut rest) = field.strip_prefix('"') else {
        if field.contains('"') {
            return Err(format!("unexpected quote in {context} field"));
        }
        return Ok(field.to_owned());
    };
    let mut value = String::new();
    while let Some((part, tail)) = rest.split_once('"') {
        value.push_str(part);
        if tail.is_empty() {
            return Ok(value);
        }
        rest = tail
            .strip_prefix('"')
            .ok_or_else(|| format!("unexpected text after quoted {context} field"))?;
        value.push('"');
    }
    Err(format!("unterminated quoted {context} field"))
}
