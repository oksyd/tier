mod alias;
mod builder;
mod env;
mod merge;
mod normalize;
mod query;
mod validate;

pub(crate) use alias::canonicalize_path_with_alias_specs_and_array_segments;
