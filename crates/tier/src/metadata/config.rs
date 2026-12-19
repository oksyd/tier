mod alias;
mod builder;
mod env;
mod merge;
mod normalize;
mod query;
mod validate;

pub(crate) use alias::{AliasContext, resolve_aliases, resolve_checked_aliases};
