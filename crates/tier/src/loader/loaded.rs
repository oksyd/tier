use std::fmt::{self, Debug, Formatter};

use serde_json::Value;

use crate::report::ConfigReport;

/// Loaded configuration plus its diagnostic report.
pub struct LoadedConfig<T> {
    pub(super) config: T,
    pub(super) report: ConfigReport,
    pub(super) raw_final: Value,
}

impl<T> Debug for LoadedConfig<T> {
    fn fmt(&self, formatter: &mut Formatter<'_>) -> fmt::Result {
        formatter
            .debug_struct("LoadedConfig")
            .field("report", &self.report)
            .finish_non_exhaustive()
    }
}

impl<T> LoadedConfig<T> {
    /// Returns the loaded configuration value.
    #[must_use]
    pub fn config(&self) -> &T {
        &self.config
    }

    /// Returns the diagnostic report associated with the load.
    #[must_use]
    pub fn report(&self) -> &ConfigReport {
        &self.report
    }

    /// Splits the loaded configuration into its value and report.
    pub fn into_parts(self) -> (T, ConfigReport) {
        (self.config, self.report)
    }

    /// Returns the loaded configuration value, discarding the report.
    pub fn into_inner(self) -> T {
        self.config
    }
}

impl<T> Clone for LoadedConfig<T>
where
    T: Clone,
{
    fn clone(&self) -> Self {
        Self {
            config: self.config.clone(),
            report: self.report.clone(),
            raw_final: self.raw_final.clone(),
        }
    }
}

impl<T> LoadedConfig<T> {
    pub(crate) fn raw_final_value(&self) -> &Value {
        &self.raw_final
    }
}

impl<T> std::ops::Deref for LoadedConfig<T> {
    type Target = T;

    fn deref(&self) -> &Self::Target {
        &self.config
    }
}

#[cfg(feature = "schema")]
impl<T> LoadedConfig<T>
where
    T: crate::JsonSchema + crate::TierMetadata,
{
    /// Builds a versioned machine-readable export bundle for downstream tools.
    #[must_use]
    pub fn export_bundle(&self, options: &crate::EnvDocOptions) -> crate::ExportBundleReport {
        let schema = crate::json_schema_for::<T>();
        let metadata = T::metadata();
        let entries = crate::docs::env_docs_from_schema(&schema, &metadata, options);
        let annotated_schema = crate::schema::annotate_json_schema(&schema, &metadata);
        let example = crate::schema::config_example_from_schema(&annotated_schema);
        let audit = self.report.audit_report();

        crate::ExportBundleReport {
            format_version: crate::EXPORT_BUNDLE_FORMAT_VERSION,
            audit,
            env_docs: crate::EnvDocsReport {
                format_version: crate::ENV_DOCS_FORMAT_VERSION,
                entries,
            },
            json_schema: crate::JsonSchemaReport {
                format_version: crate::SCHEMA_EXPORT_FORMAT_VERSION,
                schema,
            },
            annotated_json_schema: crate::JsonSchemaReport {
                format_version: crate::SCHEMA_EXPORT_FORMAT_VERSION,
                schema: annotated_schema,
            },
            example: crate::ConfigExampleReport {
                format_version: crate::SCHEMA_EXPORT_FORMAT_VERSION,
                example,
            },
        }
    }
}
