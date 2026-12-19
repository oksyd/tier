use std::collections::{BTreeMap, BTreeSet};

use crate::ConfigError;
use crate::loader::layer::overlapping_claims;
use crate::path::{direct_child_array_index, path_is_at_or_below};

pub(super) fn claim_arg_path(
    arg: &str,
    path: &str,
    is_direct_array: bool,
    direct_array_paths: &BTreeSet<String>,
    claimed_paths: &mut BTreeMap<String, String>,
) -> Result<(), ConfigError> {
    for (existing_path, existing_arg) in overlapping_claims(claimed_paths, path) {
        if existing_path == path {
            return Err(ConfigError::InvalidArg {
                arg: arg.to_owned(),
                message: format!(
                    "conflicting CLI overrides `{existing_arg}` and `{arg}` both target `{path}`"
                ),
            });
        }

        // A whole array and its indexed edits may appear in either order.
        if (is_direct_array && direct_child_array_index(path, existing_path).is_some())
            || (direct_array_paths.contains(existing_path)
                && direct_child_array_index(existing_path, path).is_some())
        {
            continue;
        }
        return Err(ConfigError::InvalidArg {
            arg: arg.to_owned(),
            message: format!(
                "conflicting CLI overrides `{existing_arg}` and `{arg}` target overlapping configuration paths `{existing_path}` and `{path}`"
            ),
        });
    }

    if is_direct_array {
        claimed_paths.retain(|old, _| !path_is_at_or_below(old, path));
    }
    claimed_paths.insert(path.to_owned(), arg.to_owned());
    Ok(())
}
