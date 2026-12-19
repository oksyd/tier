use quote::quote;
use syn::{DataStruct, Fields};

use crate::attr::parse_patch_attrs;
use crate::field::named_field_ident;
use crate::serde_attrs::{SerdeContainerAttrs, SerdeFieldContext};

use super::field::expand_patch_bound_field;
use super::validate::ensure_struct_patch_container_attrs;

pub(super) fn expand_patch_struct(
    data_struct: DataStruct,
    container_attrs: &SerdeContainerAttrs,
) -> syn::Result<proc_macro2::TokenStream> {
    ensure_struct_patch_container_attrs(container_attrs)?;

    let field_tokens = match data_struct.fields {
        Fields::Named(fields) => {
            let context = SerdeFieldContext::for_struct(container_attrs);
            fields
                .named
                .into_iter()
                .map(|field| {
                    let field_ident = named_field_ident(&field)?;
                    let attrs = parse_patch_attrs(&field.attrs)?;
                    expand_patch_bound_field(field, &attrs, context, quote! { &self.#field_ident })
                })
                .collect::<syn::Result<Vec<_>>>()?
        }
        Fields::Unnamed(fields) => {
            return Err(syn::Error::new_spanned(
                fields,
                "TierPatch only supports structs with named fields",
            ));
        }
        Fields::Unit => Vec::new(),
    };

    Ok(quote! {
        #(#field_tokens)*
    })
}
