use std::collections::{BTreeMap, BTreeSet};

use serde_json::Value;

use crate::metadata::{AliasContext, AliasOverrideSpec, resolve_aliases};
use crate::path::{
    get_value_at_path, normalize_external_path_with_explicit_arrays, path_overlaps_pattern,
    segment_parent,
};

use super::model::ResolutionStep;

pub(super) fn normalize_lookup_path(
    path: &str,
    final_value: &Value,
    aliases: &[AliasOverrideSpec],
    traces: &BTreeMap<String, Vec<ResolutionStep>>,
) -> Option<String> {
    let (normalized, explicit) = normalize_external_path_with_explicit_arrays(path).ok()?;
    let (target, indices) = resolve_aliases(
        &normalized,
        &explicit,
        aliases,
        AliasContext::Lookup(final_value),
    );
    // A parent alias can move bracket syntax to a different depth.
    if indices
        .iter()
        .any(|&index| segment_parent(final_value, &target, index).is_some_and(Value::is_object))
    {
        return None;
    }
    // A removed object key can look like a padded index in the new array.
    if normalized.contains(".0")
        && !traces.contains_key(&target)
        && get_value_at_path(final_value, &target).is_none()
    {
        let (historical, _) = resolve_aliases(
            &normalized,
            &explicit,
            aliases,
            AliasContext::Exact(final_value),
        );
        if traces.contains_key(&historical) {
            return Some(historical);
        }
    }
    Some(target)
}

pub(super) fn path_overlaps_secret(path: &str, secret_paths: &BTreeSet<String>) -> bool {
    secret_paths
        .iter()
        .any(|secret| path_overlaps_pattern(path, secret))
}
