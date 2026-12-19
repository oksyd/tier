mod check;
mod field;

use crate::ConfigError;

use self::check::validate_check;
use self::field::validate_field;
use super::super::ConfigMetadata;

impl ConfigMetadata {
    pub(crate) fn validate_paths(&self) -> Result<(), ConfigError> {
        self.env_override_specs()?;

        for field in &self.fields {
            validate_field(self, field)?;
        }

        for check in &self.check_specs {
            validate_check(check)?;
        }

        Ok(())
    }
}
