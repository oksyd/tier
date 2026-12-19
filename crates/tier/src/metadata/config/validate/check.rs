use crate::ConfigError;
use crate::metadata::ValidationCheckSpec;
use crate::metadata::paths::validate_check_path;

pub(super) fn validate_check(check: &ValidationCheckSpec) -> Result<(), ConfigError> {
    check
        .paths()
        .try_for_each(|spec| validate_check_path(&spec.path))
}
