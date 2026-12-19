use std::cmp::Reverse;

use syn::{Expr, Lit, LitStr, punctuated::Punctuated, spanned::Spanned};

use super::attr::{NumericLiteral, NumericLiteralValue};

pub(crate) fn parse_expr_value(meta: syn::meta::ParseNestedMeta<'_>) -> syn::Result<Expr> {
    meta.value()?.parse()
}

pub(crate) fn parse_string_value(meta: syn::meta::ParseNestedMeta<'_>) -> syn::Result<String> {
    let literal: LitStr = meta.value()?.parse()?;
    Ok(literal.value())
}

pub(crate) fn parse_usize_value(meta: syn::meta::ParseNestedMeta<'_>) -> syn::Result<usize> {
    let literal: syn::LitInt = meta.value()?.parse()?;
    literal.base10_parse()
}

pub(crate) fn parse_string_list_call(
    meta: syn::meta::ParseNestedMeta<'_>,
) -> syn::Result<Vec<String>> {
    let content;
    syn::parenthesized!(content in meta.input);
    let values = Punctuated::<LitStr, syn::Token![,]>::parse_terminated(&content)?;
    if values.is_empty() {
        return Err(meta.error("expected at least one string literal"));
    }
    Ok(values.into_iter().map(|value| value.value()).collect())
}

pub(crate) fn parse_expr_list_call(meta: syn::meta::ParseNestedMeta<'_>) -> syn::Result<Vec<Expr>> {
    let content;
    syn::parenthesized!(content in meta.input);
    let values = Punctuated::<Expr, syn::Token![,]>::parse_terminated(&content)?;
    if values.is_empty() {
        return Err(meta.error("expected at least one expression"));
    }
    Ok(values.into_iter().collect())
}

pub(crate) fn parse_literal_expr_list(
    meta: syn::meta::ParseNestedMeta<'_>,
) -> syn::Result<Vec<Expr>> {
    let content;
    syn::parenthesized!(content in meta.input);
    let values = Punctuated::<Expr, syn::Token![,]>::parse_terminated(&content)?;
    if values.is_empty() {
        return Err(meta.error("expected at least one literal value"));
    }
    values.into_iter().map(prepare_value_expr).collect()
}

pub(crate) fn parse_rule_key_string_value(
    meta: syn::meta::ParseNestedMeta<'_>,
) -> syn::Result<(String, String)> {
    let mut rule = None::<String>;
    let mut value = None::<String>;
    meta.parse_nested_meta(|nested| {
        if nested.path.is_ident("rule") {
            reject_duplicate_option(&rule, &nested, "validation rule config option `rule`")?;
            rule = Some(parse_string_value(nested)?);
            return Ok(());
        }
        if nested.path.is_ident("value") {
            reject_duplicate_option(&value, &nested, "validation rule config option `value`")?;
            value = Some(parse_string_value(nested)?);
            return Ok(());
        }
        Err(nested.error("unsupported validation rule config option"))
    })?;

    let Some(rule) = rule else {
        return Err(meta.error("validation rule config requires `rule = \"...\"`"));
    };
    let Some(value) = value else {
        return Err(meta.error("validation rule config requires `value = \"...\"`"));
    };
    Ok((rule, value))
}

pub(crate) fn parse_rule_key_string_list(
    meta: syn::meta::ParseNestedMeta<'_>,
) -> syn::Result<(String, Vec<String>)> {
    let mut rule = None::<String>;
    let mut values = None::<Vec<String>>;
    meta.parse_nested_meta(|nested| {
        if nested.path.is_ident("rule") {
            reject_duplicate_option(&rule, &nested, "validation tag config option `rule`")?;
            rule = Some(parse_string_value(nested)?);
            return Ok(());
        }
        if nested.path.is_ident("values") {
            reject_duplicate_option(&values, &nested, "validation tag config option `values`")?;
            values = Some(parse_string_list_call(nested)?);
            return Ok(());
        }
        Err(nested.error("unsupported validation tag config option"))
    })?;

    let Some(rule) = rule else {
        return Err(meta.error("validation tag config requires `rule = \"...\"`"));
    };
    let Some(values) = values else {
        return Err(meta.error("validation tag config requires `values(\"...\")`"));
    };
    Ok((rule, values))
}

pub(crate) fn parse_numeric_literal(
    meta: syn::meta::ParseNestedMeta<'_>,
) -> syn::Result<NumericLiteral> {
    let expr: Expr = meta.value()?.parse()?;
    parse_numeric_expr(expr, meta.path.span())
}

fn parse_numeric_expr(mut expr: Expr, span: proc_macro2::Span) -> syn::Result<NumericLiteral> {
    let (text, negative) = match prepare_literal(&mut expr) {
        Some((Lit::Int(lit), negative)) => (lit.base10_digits(), negative),
        Some((Lit::Float(lit), negative)) => (lit.base10_digits(), negative),
        _ => {
            return Err(syn::Error::new(
                span,
                "expected an integer or float literal",
            ));
        }
    };
    let (mantissa, exponent) = match text.split_once(['e', 'E']) {
        Some((mantissa, exponent)) => (
            mantissa,
            exponent
                .parse::<i32>()
                .map_err(|_| syn::Error::new(span, "numeric exponent is out of range"))?,
        ),
        None => (text, 0),
    };
    let (whole, fraction) = mantissa.split_once('.').unwrap_or((mantissa, ""));
    let digits = format!("{whole}{fraction}");
    let digits = digits.trim_start_matches('0');
    let value = if digits.is_empty() {
        NumericLiteralValue::Zero
    } else {
        // For example, 0.00120 and 12e-4 both have position -2 and digits "12".
        let position = i64::from(exponent) + digits.len() as i64 - fraction.len() as i64;
        let digits = digits.trim_end_matches('0').to_owned();
        if negative {
            NumericLiteralValue::Negative(Reverse((position, digits)))
        } else {
            NumericLiteralValue::Positive(position, digits)
        }
    };
    Ok(NumericLiteral { expr, value })
}

// The generated calls accept Into<ValidationNumber> or Into<ValidationValue>.
// Without a concrete type the compiler would default unsuffixed integers to i32.
fn prepare_literal(expr: &mut Expr) -> Option<(&Lit, bool)> {
    let (literal, negative) = match expr {
        Expr::Lit(literal) => (literal, false),
        Expr::Unary(unary) if matches!(unary.op, syn::UnOp::Neg(_)) => {
            let Expr::Lit(literal) = &mut *unary.expr else {
                return None;
            };
            (literal, true)
        }
        _ => return None,
    };
    if let Lit::Int(integer) = &mut literal.lit
        && integer.suffix().is_empty()
    {
        let suffix = if negative { "i64" } else { "u64" };
        *integer = syn::LitInt::new(
            &format!("{}{suffix}", integer.base10_digits()),
            integer.span(),
        );
    }
    Some((&literal.lit, negative))
}

pub(crate) fn parse_value_expr(meta: syn::meta::ParseNestedMeta<'_>) -> syn::Result<Expr> {
    prepare_value_expr(meta.value()?.parse()?)
}

fn prepare_value_expr(mut expr: Expr) -> syn::Result<Expr> {
    match prepare_literal(&mut expr) {
        Some((Lit::Str(_) | Lit::Bool(_), false) | (Lit::Int(_) | Lit::Float(_), _)) => Ok(expr),
        _ => Err(syn::Error::new_spanned(
            expr,
            "expected a string, bool, integer, or float literal",
        )),
    }
}

pub(crate) fn parse_flag(meta: syn::meta::ParseNestedMeta<'_>) -> syn::Result<()> {
    if meta.input.peek(syn::Token![=]) {
        return Err(meta.error("flag attribute does not take a value"));
    }

    if meta.input.peek(syn::token::Paren) {
        return Err(meta.error("flag attribute does not take arguments"));
    }

    Ok(())
}

pub(crate) fn parse_bare_or_string_value(meta: syn::meta::ParseNestedMeta<'_>) -> syn::Result<()> {
    if meta.input.peek(syn::Token![=]) {
        let _: LitStr = meta.value()?.parse()?;
        return Ok(());
    }

    if meta.input.peek(syn::token::Paren) {
        return Err(meta.error("attribute does not take arguments"));
    }

    Ok(())
}

pub(crate) fn reject_duplicate_flag(
    enabled: bool,
    meta: &syn::meta::ParseNestedMeta<'_>,
    label: &str,
) -> syn::Result<()> {
    if enabled {
        return Err(meta.error(format!("duplicate {label}")));
    }

    Ok(())
}

pub(crate) fn reject_duplicate_option<T>(
    slot: &Option<T>,
    meta: &syn::meta::ParseNestedMeta<'_>,
    label: &str,
) -> syn::Result<()> {
    if slot.is_some() {
        return Err(meta.error(format!("duplicate {label}")));
    }

    Ok(())
}

pub(crate) fn reject_duplicate_slice<T>(
    values: &[T],
    meta: &syn::meta::ParseNestedMeta<'_>,
    label: &str,
) -> syn::Result<()> {
    if !values.is_empty() {
        return Err(meta.error(format!("duplicate {label}")));
    }

    Ok(())
}

pub(crate) fn unraw(ident: &syn::Ident) -> String {
    ident.to_string().trim_prefix("r#").to_owned()
}

pub(crate) fn consume_unused_meta(meta: syn::meta::ParseNestedMeta<'_>) -> syn::Result<()> {
    if meta.input.peek(syn::Token![=]) {
        let _: Expr = meta.value()?.parse()?;
        return Ok(());
    }

    if meta.input.peek(syn::token::Paren) {
        meta.parse_nested_meta(consume_unused_meta)?;
    }

    Ok(())
}

#[cfg(test)]
mod tests {
    use syn::Expr;

    use super::{NumericLiteralValue, parse_numeric_expr};

    fn parse(value: &str) -> NumericLiteralValue {
        let expr = syn::parse_str::<Expr>(value).expect("valid numeric expression");
        parse_numeric_expr(expr, proc_macro2::Span::call_site())
            .expect("numeric literal parses")
            .value
    }

    #[test]
    fn numeric_literal_comparison_preserves_large_integer_precision() {
        assert!(parse("9007199254740993") > parse("9007199254740992"));
        assert_eq!(parse("0xff"), parse("255"));
    }

    #[test]
    fn numeric_literal_comparison_preserves_decimal_precision() {
        assert_eq!(parse("0.10"), parse("0.1"));
        assert!(parse("-1.5") < parse("-1.4"));
        assert_eq!(parse("0.00120"), parse("12e-4"));
        assert!(parse("1e300") > parse("9.9e299"));
        assert!(parse("1.00000000000000000001e-120") > parse("1e-120"));
        assert!(parse("-1.0e-170") > parse("-1e-150"));
    }

    #[test]
    fn numeric_literal_positivity_is_exact() {
        assert!(parse("0.0001") > NumericLiteralValue::Zero);
        assert_eq!(parse("0"), parse("-0.0e+10"));
        assert!(parse("-0.0001") < NumericLiteralValue::Zero);
    }
}
