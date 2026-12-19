use super::super::FieldMetadata;
use super::FieldValidationExport;

impl FieldMetadata {
    pub(crate) fn allowed_source_names(&self) -> Vec<String> {
        self.allowed_sources
            .iter()
            .flatten()
            .map(ToString::to_string)
            .collect()
    }

    pub(crate) fn denied_source_names(&self) -> Vec<String> {
        self.denied_sources
            .iter()
            .flatten()
            .map(ToString::to_string)
            .collect()
    }

    pub(crate) fn validation_export(&self) -> FieldValidationExport {
        let mut export = FieldValidationExport::default();
        for (rule_code, config) in &self.validation_configs {
            export.levels.insert(rule_code.clone(), config.level);
            if let Some(message) = &config.message {
                export.messages.insert(rule_code.clone(), message.clone());
            }
            if !config.tags.is_empty() {
                export.tags.insert(rule_code.clone(), config.tags.clone());
            }
        }
        export
    }
}
