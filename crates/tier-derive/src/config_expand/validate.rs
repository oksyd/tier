use syn::Type;

use crate::attr::{NumericLiteralValue, TierAttrs};
use crate::ty::supports_append_strategy;

pub(super) fn validate_merge_strategy(attrs: &TierAttrs, ty: &Type) -> syn::Result<()> {
    if attrs.merge.as_deref() == Some("append") && !supports_append_strategy(ty) {
        return Err(syn::Error::new_spanned(
            ty,
            "tier(merge = \"append\") requires a Vec<T> or array-like field",
        ));
    }
    Ok(())
}

pub(super) fn validate_validation_attrs(
    attrs: &TierAttrs,
    field_ident: &syn::Ident,
) -> syn::Result<()> {
    if let (Some(min), Some(max)) = (&attrs.min, &attrs.max)
        && min.value > max.value
    {
        return Err(syn::Error::new_spanned(
            field_ident,
            "tier(min = ...) cannot be greater than tier(max = ...)",
        ));
    }

    for (name, min, max) in [
        ("length", attrs.min_length, attrs.max_length),
        ("items", attrs.min_items, attrs.max_items),
        ("properties", attrs.min_properties, attrs.max_properties),
    ] {
        if let (Some(min), Some(max)) = (min, max)
            && min > max
        {
            return Err(syn::Error::new_spanned(
                field_ident,
                format!("tier(min_{name} = ...) cannot be greater than tier(max_{name} = ...)"),
            ));
        }
    }

    if let Some(multiple_of) = &attrs.multiple_of
        && multiple_of.value <= NumericLiteralValue::Zero
    {
        return Err(syn::Error::new_spanned(
            field_ident,
            "tier(multiple_of = ...) must be greater than 0",
        ));
    }

    if attrs.pattern.as_deref() == Some("") {
        return Err(syn::Error::new_spanned(
            field_ident,
            "tier(pattern = ...) cannot be empty",
        ));
    }

    if !attrs.one_of.is_empty() && (attrs.min.is_some() || attrs.max.is_some()) {
        return Err(syn::Error::new_spanned(
            field_ident,
            "tier(one_of(...)) cannot be combined with tier(min = ...) or tier(max = ...)",
        ));
    }

    Ok(())
}
