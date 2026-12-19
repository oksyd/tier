use std::collections::BTreeSet;

use serde::de::DeserializeOwned;
use serde_json::Value;

use crate::error::ConfigError;
use crate::metadata::MetadataPathSpec;

mod collect;
mod finish;

use super::secrets::{normalize_secret_registration_paths, redact_source_error};
use crate::loader::args::{ParsedArgOverride, parse_args};
use crate::loader::canonical::{canonicalize_layer_paths, resolve_metadata_paths};
use crate::loader::indexed_array::validate_indexed_array_paths;
use crate::loader::merge::merge_layer;
use crate::loader::migration_runtime::prepare_config_version;
use crate::loader::policy::enforce_source_policies;
use crate::loader::{ConfigLoader, Layer, LoadOptions, LoadedConfig, SourceKind, SourceTrace};

pub(super) struct LoadSession<T> {
    merged: Value,
    string_coercion_paths: BTreeSet<String>,
    options: LoadOptions<T>,
    config_version: Option<(MetadataPathSpec, u32)>,
    arg_overrides: Vec<Vec<ParsedArgOverride>>,
    layers: Vec<Layer>,
}

impl<T> LoadSession<T>
where
    T: DeserializeOwned,
{
    pub(super) fn prepare(loader: ConfigLoader<T>) -> Result<Self, ConfigError> {
        let ConfigLoader {
            defaults,
            mut options,
        } = loader;

        options.metadata.canonicalize_env_decoder_paths()?;
        options.metadata.validate_paths()?;
        let config_version =
            prepare_config_version(options.config_version.take(), &options.migrations)?;

        let mut arg_overrides = Vec::new();
        for source in std::mem::take(&mut options.args_sources) {
            let parsed = parse_args(source)?;
            options.files.extend(parsed.files);
            if let Some(profile) = parsed.profile {
                options.profile = Some(profile);
            }
            if !parsed.overrides.is_empty() {
                arg_overrides.push(parsed.overrides);
            }
        }
        let mut defaults =
            Layer::from_value(SourceTrace::new(SourceKind::Default, "defaults"), defaults?)?;
        canonicalize_layer_paths(&mut defaults, &options.metadata, None)?;
        defaults.expand_entry_traces();
        let mut session = Self {
            merged: defaults.value.clone(),
            string_coercion_paths: BTreeSet::new(),
            options,
            config_version,
            arg_overrides,
            layers: Vec::new(),
        };
        session.record_layer(defaults)?;
        Ok(session)
    }

    pub(super) fn load(mut self) -> Result<LoadedConfig<T>, ConfigError> {
        let secrets = normalize_secret_registration_paths(
            &self.options.secret_paths,
            &self.options.metadata,
        )?;
        self.collect_layers().map_err(|error| {
            redact_source_error(error, &secrets, &self.options.metadata, &self.merged)
        })?;
        self.finish(&secrets)
    }

    fn apply_layer(&mut self, mut layer: Layer) -> Result<(), ConfigError> {
        canonicalize_layer_paths(&mut layer, &self.options.metadata, Some(&self.merged))?;
        // Only explicit writes count toward sparse index validation.
        validate_indexed_array_paths(&self.merged, &layer, &self.options.metadata)?;
        layer.expand_entry_traces();
        let effects = merge_layer(&mut self.merged, &layer, &self.options.metadata)?;
        effects.align_layer(&mut layer, &mut self.string_coercion_paths);
        self.record_layer(layer)
    }

    fn record_layer(&mut self, layer: Layer) -> Result<(), ConfigError> {
        // Resolve metadata against the destination indices, including appends.
        resolve_metadata_paths(&self.options.metadata, &self.merged)?;
        enforce_source_policies(&layer, &self.options.metadata)?;
        self.layers.push(layer);
        Ok(())
    }
}
