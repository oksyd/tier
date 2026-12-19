use std::collections::BTreeSet;

use crate::ConfigError;
use crate::path::concrete_paths_overlap;

pub(super) fn claim_patch_path(
    layer_name: &str,
    path: &str,
    claimed_paths: &mut BTreeSet<String>,
) -> Result<(), ConfigError> {
    for existing_path in claimed_paths.iter() {
        if existing_path == path {
            return Err(ConfigError::InvalidPatch {
                name: layer_name.to_owned(),
                path: path.to_owned(),
                message: format!("duplicate patch path `{path}`"),
            });
        }

        if concrete_paths_overlap(existing_path, path) {
            return Err(ConfigError::InvalidPatch {
                name: layer_name.to_owned(),
                path: path.to_owned(),
                message: format!("conflicting patch paths `{existing_path}` and `{path}` overlap"),
            });
        }
    }

    claimed_paths.insert(path.to_owned());
    Ok(())
}

#[cfg(test)]
mod tests {
    use std::collections::BTreeSet;

    use super::claim_patch_path;

    #[test]
    fn patch_path_claims_reject_segment_aware_overlaps() {
        let mut claimed = BTreeSet::from(["users".to_owned()]);

        assert!(claim_patch_path("patch", "users.0.name", &mut claimed).is_err());
        assert!(claim_patch_path("patch", "users_profile.0", &mut claimed).is_ok());
    }

    #[test]
    fn patch_path_claims_reject_root_overlap() {
        let mut claimed = BTreeSet::from(["users".to_owned()]);

        assert!(claim_patch_path("patch", "", &mut claimed).is_err());
    }
}
