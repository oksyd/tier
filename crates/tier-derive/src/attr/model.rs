use std::cmp::Reverse;

use quote::quote;
use syn::Expr;

#[derive(Debug, Default, PartialEq)]
pub(crate) struct TierAttrs {
    pub(crate) secret: bool,
    pub(crate) leaf: bool,
    pub(crate) sources: Vec<TierSourceKind>,
    pub(crate) deny_sources: Vec<TierSourceKind>,
    pub(crate) env: Option<String>,
    pub(crate) doc: Option<String>,
    pub(crate) example: Option<String>,
    pub(crate) deprecated: Option<String>,
    pub(crate) merge: Option<String>,
    pub(crate) non_empty: bool,
    pub(crate) min: Option<NumericLiteral>,
    pub(crate) max: Option<NumericLiteral>,
    pub(crate) min_length: Option<usize>,
    pub(crate) max_length: Option<usize>,
    pub(crate) min_items: Option<usize>,
    pub(crate) max_items: Option<usize>,
    pub(crate) min_properties: Option<usize>,
    pub(crate) max_properties: Option<usize>,
    pub(crate) multiple_of: Option<NumericLiteral>,
    pub(crate) pattern: Option<String>,
    pub(crate) unique_items: bool,
    pub(crate) one_of: Vec<Expr>,
    pub(crate) hostname: bool,
    pub(crate) url: bool,
    pub(crate) email: bool,
    pub(crate) ip_addr: bool,
    pub(crate) socket_addr: bool,
    pub(crate) absolute_path: bool,
    pub(crate) env_decode: Option<String>,
    pub(crate) validation_messages: Vec<(String, String)>,
    pub(crate) validation_levels: Vec<(String, String)>,
    pub(crate) validation_tags: Vec<(String, Vec<String>)>,
}

impl TierAttrs {
    pub(crate) fn has_any(&self) -> bool {
        self != &Self::default()
    }
}

#[derive(Debug, Default)]
pub(crate) struct PatchAttrs {
    pub(crate) path: Option<String>,
    pub(crate) path_expr: Option<Expr>,
    pub(crate) nested: bool,
    pub(crate) skip: bool,
}

impl PatchAttrs {
    pub(crate) fn has_any(&self) -> bool {
        self.skip || self.has_non_skip()
    }

    pub(crate) fn has_non_skip(&self) -> bool {
        self.path.is_some() || self.path_expr.is_some() || self.nested
    }
}

#[derive(Debug, Default)]
pub(crate) struct TierContainerAttrs {
    pub(crate) checks: Vec<ContainerValidationCheck>,
}

#[derive(Debug, PartialEq)]
pub(crate) struct NumericLiteral {
    pub(crate) expr: Expr,
    pub(crate) value: NumericLiteralValue,
}

// Magnitudes are ordered first by the decimal point position and then by
// significant digits. Reversing both keys orders negative values correctly.
#[derive(Debug, PartialEq, Eq, PartialOrd, Ord)]
pub(crate) enum NumericLiteralValue {
    Negative(Reverse<(i64, String)>),
    Zero,
    Positive(i64, String),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum TierSourceKind {
    Default,
    File,
    Environment,
    Arguments,
    Normalization,
    Custom,
}

impl TierSourceKind {
    pub(super) fn parse(value: &str, span: proc_macro2::Span) -> syn::Result<Self> {
        match value {
            "default" => Ok(Self::Default),
            "file" => Ok(Self::File),
            "env" | "environment" => Ok(Self::Environment),
            "cli" | "arguments" => Ok(Self::Arguments),
            "normalize" | "normalization" => Ok(Self::Normalization),
            "custom" => Ok(Self::Custom),
            _ => Err(syn::Error::new(
                span,
                "unsupported tier source kind, expected default|file|env|cli|normalize|custom",
            )),
        }
    }

    pub(crate) fn tokens(self) -> proc_macro2::TokenStream {
        match self {
            Self::Default => quote! { ::tier::SourceKind::Default },
            Self::File => quote! { ::tier::SourceKind::File },
            Self::Environment => quote! { ::tier::SourceKind::Environment },
            Self::Arguments => quote! { ::tier::SourceKind::Arguments },
            Self::Normalization => quote! { ::tier::SourceKind::Normalization },
            Self::Custom => quote! { ::tier::SourceKind::Custom },
        }
    }
}

#[derive(Debug, Clone)]
pub(crate) enum ContainerPathSpec {
    String(String),
    Expr(Expr),
}

#[derive(Debug, Clone)]
pub(crate) enum ContainerPathListSpec {
    Strings(Vec<String>),
    Exprs(Vec<Expr>),
}

#[derive(Debug, Clone)]
pub(crate) enum ContainerValidationCheck {
    AtLeastOneOf(ContainerPathListSpec),
    ExactlyOneOf(ContainerPathListSpec),
    MutuallyExclusive(ContainerPathListSpec),
    RequiredWith {
        path: ContainerPathSpec,
        requires: ContainerPathListSpec,
    },
    RequiredIf {
        path: ContainerPathSpec,
        equals: Expr,
        requires: ContainerPathListSpec,
    },
}
