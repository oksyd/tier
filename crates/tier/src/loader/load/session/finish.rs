use std::collections::BTreeSet;

use serde::de::DeserializeOwned;

use crate::error::ConfigError;
use crate::report::ConfigReport;

use super::LoadSession;
use crate::loader::LoadedConfig;
use crate::loader::canonical::canonicalize_secret_paths_against_layers;
use crate::loader::de::deserialize_config;
use crate::loader::load::runtime::run_normalizers;
use crate::loader::load::validate::validate_loaded_config;
use crate::loader::migration_runtime::apply_config_migrations;
use crate::loader::trace::{record_deprecation_warnings, record_layer_steps};
use crate::metadata::MetadataPathSpec;

impl<T> LoadSession<T>
where
    T: DeserializeOwned,
{
    pub(super) fn finish(
        mut self,
        pending_secret_paths: &BTreeSet<MetadataPathSpec>,
    ) -> Result<LoadedConfig<T>, ConfigError> {
        let aliases = self.options.metadata.alias_override_specs()?;
        let secret_paths = canonicalize_secret_paths_against_layers(
            pending_secret_paths,
            &self.merged,
            &self.layers,
            &aliases,
        )?;
        #[cfg(feature = "schema")]
        let secret_paths = {
            let mut secret_paths = secret_paths;
            if let Some(schema) = &self.options.secret_schema {
                use crate::loader::schema_secrets::secret_paths_for_value;
                secret_paths.extend(secret_paths_for_value(schema, &self.merged));
                for layer in &self.layers {
                    secret_paths.extend(secret_paths_for_value(schema, &layer.value));
                }
            }
            secret_paths
        };
        let mut typed_defaults = None;
        let mut report = ConfigReport::new(secret_paths, aliases);
        for layer in self.layers {
            record_deprecation_warnings(&mut report, &layer, &self.options.metadata);
            record_layer_steps(&mut report, &layer);
            if self.options.defaults_are_typed && layer.trace.kind == crate::SourceKind::Default {
                typed_defaults = Some(layer.value);
            }
            report.record_source(layer.trace);
        }
        let mut merged = self.merged;
        let mut string_coercion_paths = self.string_coercion_paths;

        if let Some((version_path, current_version)) = self.config_version {
            apply_config_migrations(
                &mut merged,
                &version_path,
                current_version,
                &self.options.migrations,
                &self.options.metadata,
                &mut string_coercion_paths,
                &mut report,
            )?;
        }
        #[cfg(feature = "schema")]
        if let Some(schema) = &self.options.secret_schema {
            report.extend_secret_paths(crate::loader::schema_secrets::secret_paths_for_value(
                schema, &merged,
            ));
        }
        run_normalizers(
            &self.options,
            &mut merged,
            pending_secret_paths,
            &mut string_coercion_paths,
            &mut report,
        )?;

        let (config, final_value) = deserialize_config(
            merged,
            &mut report,
            &string_coercion_paths,
            &self.options.metadata,
            typed_defaults.as_ref(),
            self.options.unknown_field_policy,
        )?;

        self.options.metadata.resolve_check_aliases(&final_value)?;
        validate_loaded_config(
            &config,
            &final_value,
            &self.options.metadata,
            &mut report,
            self.options.validators,
        )?;

        Ok(LoadedConfig {
            config,
            report,
            raw_final: final_value,
        })
    }
}
