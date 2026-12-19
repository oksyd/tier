use std::ffi::OsStr;

use serde_json::Value;

use crate::EnvDecoder;

use super::delimited::{parse_csv, parse_key_value_map};
use super::{ParsedOverride, parse_override_value};
use crate::loader::env_decoder::RegisteredEnvDecoder;

pub(in crate::loader) fn parse_env_override_value(
    raw: &str,
    decoder: Option<&RegisteredEnvDecoder>,
) -> Result<ParsedOverride, String> {
    let value = match decoder {
        Some(RegisteredEnvDecoder::Custom(decoder)) => decoder(raw)?,
        Some(RegisteredEnvDecoder::BuiltIn(decoder)) => decode_env_override_value(raw, *decoder)?,
        None => return parse_override_value(raw),
    };
    Ok(ParsedOverride {
        value,
        coerce_strings: true,
    })
}

fn decode_env_override_value(raw: &str, decoder: EnvDecoder) -> Result<Value, String> {
    match decoder {
        EnvDecoder::Csv => parse_csv(raw),
        EnvDecoder::KeyValueMap => parse_key_value_map(raw),
        EnvDecoder::Whitespace => Ok(Value::Array(
            raw.split_whitespace()
                .map(|segment| Value::String(segment.to_owned()))
                .collect(),
        )),
        EnvDecoder::PathList => {
            let values = std::env::split_paths(OsStr::new(raw))
                .map(|path| Value::String(path.to_string_lossy().into_owned()))
                .collect();
            Ok(Value::Array(values))
        }
    }
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::decode_env_override_value;
    use crate::EnvDecoder;

    #[test]
    fn csv_decoder_supports_quoted_commas_and_escaped_quotes() {
        let decoded = decode_env_override_value(
            r##"localhost,"api,internal","quote ""ok""""##,
            EnvDecoder::Csv,
        )
        .expect("csv decodes");

        assert_eq!(
            decoded,
            json!(["localhost", "api,internal", "quote \"ok\""])
        );
    }

    #[test]
    fn csv_decoder_ignores_unquoted_empty_segments_but_keeps_quoted_empty_values() {
        let decoded = decode_env_override_value(r#"alpha,, "", beta,"#, EnvDecoder::Csv)
            .expect("csv decodes");

        assert_eq!(decoded, json!(["alpha", "", "beta"]));
    }

    #[test]
    fn csv_decoder_rejects_unterminated_quotes() {
        let error = decode_env_override_value(r#""alpha,beta"#, EnvDecoder::Csv)
            .expect_err("unterminated quote should fail");

        assert!(error.contains("unterminated quoted csv field"));
    }

    #[test]
    fn key_value_map_decoder_supports_quoted_entries() {
        let decoded = decode_env_override_value(
            r#"http=80,"description=api, internal","quote=a ""quoted"" value""#,
            EnvDecoder::KeyValueMap,
        )
        .expect("key value map decodes");

        assert_eq!(
            decoded,
            json!({
                "http": "80",
                "description": "api, internal",
                "quote": "a \"quoted\" value"
            })
        );
    }

    #[test]
    fn key_value_map_decoder_supports_quoted_values() {
        let decoded = decode_env_override_value(
            r#"http=80,description="api, internal",quote="a ""quoted"" value""#,
            EnvDecoder::KeyValueMap,
        )
        .expect("key value map decodes quoted values");

        assert_eq!(
            decoded,
            json!({
                "http": "80",
                "description": "api, internal",
                "quote": "a \"quoted\" value"
            })
        );
    }

    #[test]
    fn key_value_map_preserves_quoted_whitespace_and_embedded_equals() {
        let decoded = decode_env_override_value(
            r#"a = "  x=y, z  ", b = " ", c=,,"d=  padded  ", e= plain  "#,
            EnvDecoder::KeyValueMap,
        )
        .unwrap();
        assert_eq!(
            decoded,
            json!({"a":"  x=y, z  ","b":" ","c":"","d":"  padded  ","e":"plain"})
        );
    }

    #[test]
    fn key_value_map_rejects_duplicates_and_malformed_quotes() {
        for raw in [r#"a=one, a =two"#, r#"a="one"two"#, r#"a"=one,b=two"#] {
            let error = decode_env_override_value(raw, EnvDecoder::KeyValueMap).unwrap_err();
            assert!(!error.contains("one") && !error.contains("two"));
        }
    }

    #[test]
    fn key_value_map_decoder_rejects_unterminated_quoted_values() {
        let error =
            decode_env_override_value(r#"description="api, internal"#, EnvDecoder::KeyValueMap)
                .expect_err("unterminated key value quote should fail");

        assert!(error.contains("unterminated quoted key_value_map field"));
    }
}
