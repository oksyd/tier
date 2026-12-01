use std::collections::BTreeSet;

use serde::de::DeserializeOwned;
use serde_json::Value;

use crate::error::ConfigError;
use crate::report::ConfigReport;

use super::LoadSession;
use crate::loader::LoadedConfig;
use crate::loader::canonical::{
    canonicalize_secret_paths_against_layers, canonicalize_value_paths,
};
use crate::loader::de::deserialize_config;
use crate::loader::load::runtime::{merge_layers_into_report, run_normalizers};
use crate::loader::load::secrets::normalize_secret_registration_paths;
use crate::loader::load::validate::validate_loaded_config;
use crate::loader::migration_runtime::{
    apply_config_migrations, normalize_version_registration_path,
};
use crate::loader::unknown::collect_suggestion_paths;

impl<T> LoadSession<T>
where
    T: DeserializeOwned,
{
    pub(super) fn finish(mut self) -> Result<LoadedConfig<T>, ConfigError> {
        self.recanonicalize_metadata()?;
        let alias_overrides = self.options.metadata.alias_lookup_overrides()?;
        let pending_secret_paths = normalize_secret_registration_paths(
            &self.options.secret_paths,
            &self.options.metadata,
        )?;
        let defaults_value = canonicalize_value_paths(&self.defaults, &self.options.metadata)?;
        let secret_paths = canonicalize_secret_paths_against_layers(
            &pending_secret_paths,
            &defaults_value,
            &self.layers,
            &self.options.metadata,
        )?;
        #[cfg(feature = "schema")]
        let secret_paths = {
            let mut secret_paths = secret_paths;
            if let Some(schema) = &self.options.secret_schema {
                use crate::loader::schema_secrets::secret_paths_for_value;
                secret_paths.extend(secret_paths_for_value(schema, &defaults_value));
                for layer in &self.layers {
                    secret_paths.extend(secret_paths_for_value(schema, &layer.value));
                }
            }
            secret_paths
        };
        let pre_deserialize_suggestion_paths = collect_suggestion_paths(
            &self.options.metadata,
            self.options.defaults_are_typed.then_some(&defaults_value),
        );
        let mut report = ConfigReport::new(&defaults_value, secret_paths, alias_overrides);
        let merged_layers = merge_layers_into_report(
            std::mem::take(&mut self.layers),
            defaults_value,
            &self.options.metadata,
            &mut report,
        )?;
        let mut merged = merged_layers.merged;
        let mut string_coercion_paths = merged_layers.string_coercion_paths;

        self.apply_migrations(&mut merged, &mut string_coercion_paths, &mut report)?;
        run_normalizers(
            std::mem::take(&mut self.options.normalizers),
            &mut merged,
            &mut self.options.metadata,
            &pending_secret_paths,
            &mut string_coercion_paths,
            &mut report,
        )?;

        #[cfg(feature = "schema")]
        if let Some(schema) = &self.options.secret_schema {
            report.extend_secret_paths(crate::loader::schema_secrets::secret_paths_for_value(
                schema, &merged,
            ));
        }
        let merged = canonicalize_value_paths(&merged, &self.options.metadata)?;
        report.replace_final_value(&merged);
        let (config, final_value) = deserialize_config(
            merged,
            &mut report,
            &string_coercion_paths,
            &self.options.metadata,
            &pre_deserialize_suggestion_paths,
            self.options.unknown_field_policy,
        )?;

        validate_loaded_config(
            &config,
            &final_value,
            &self.options.metadata,
            &mut report,
            std::mem::take(&mut self.options.validators),
        )?;

        Ok(LoadedConfig {
            config,
            report,
            raw_final: final_value,
        })
    }

    fn apply_migrations(
        &self,
        merged: &mut Value,
        string_coercion_paths: &mut BTreeSet<String>,
        report: &mut ConfigReport,
    ) -> Result<(), ConfigError> {
        if let Some((version_path, current_version)) = &self.options.config_version {
            let version_path = normalize_version_registration_path(version_path)?;
            apply_config_migrations(
                merged,
                &version_path,
                *current_version,
                &self.options.migrations,
                &self.options.metadata,
                string_coercion_paths,
                report,
            )?;
        }

        Ok(())
    }
}
