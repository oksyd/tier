use crate::ConfigError;
use crate::metadata::ValidationCheckSpec;
use crate::metadata::paths::validate_check_path;

pub(super) fn validate_check(check: &ValidationCheckSpec) -> Result<(), ConfigError> {
    match check {
        ValidationCheckSpec::AtLeastOneOf { paths }
        | ValidationCheckSpec::ExactlyOneOf { paths }
        | ValidationCheckSpec::MutuallyExclusive { paths } => {
            for path in paths {
                validate_check_path(&path.path)?;
            }
        }
        ValidationCheckSpec::RequiredWith { path, requires }
        | ValidationCheckSpec::RequiredIf { path, requires, .. } => {
            validate_check_path(&path.path)?;
            for required in requires {
                validate_check_path(&required.path)?;
            }
        }
    }

    Ok(())
}
