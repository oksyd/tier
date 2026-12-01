use proc_macro2::Span;
use quote::quote_spanned;
use syn::Type;

use crate::ty::{option_inner_type, patch_inner_type};

pub(super) fn generate_patch_tokens(
    field_ty: &Type,
    mut field_access: proc_macro2::TokenStream,
    path_expr: proc_macro2::TokenStream,
    nested: bool,
) -> proc_macro2::TokenStream {
    let span = Span::mixed_site();
    let is_patch = patch_inner_type(field_ty).is_some();
    let optional = is_patch || option_inner_type(field_ty).is_some();
    let value = if optional {
        quote_spanned! {span=> __tier_value }
    } else {
        field_access.clone()
    };
    let write = if nested {
        quote_spanned! {span=> ::tier::TierPatch::write_layer(#value, __tier_builder, &__tier_path)?; }
    } else {
        quote_spanned! {span=> __tier_builder.insert_serialized(&__tier_path, #value)?; }
    };
    let body = quote_spanned! {span=>
        let __tier_path = #path_expr;
        #write
    };

    if optional {
        if is_patch {
            field_access = quote_spanned! {span=> (#field_access).as_ref() };
        }
        quote_spanned! {span=>
            if let ::std::option::Option::Some(__tier_value) = #field_access {
                #body
            }
        }
    } else {
        quote_spanned! {span=>
            {
                #body
            }
        }
    }
}
