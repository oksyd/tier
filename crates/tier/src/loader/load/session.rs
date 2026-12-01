use serde::de::DeserializeOwned;
use serde_json::Value;

use crate::error::ConfigError;

mod collect;
mod finish;

use crate::loader::args::{ParsedArgOverride, parse_args};
use crate::loader::canonical::{canonicalize_layer_paths, canonicalize_metadata_against_layers};
use crate::loader::merge::ensure_root_object;
use crate::loader::migration_runtime::{
    normalize_version_registration_path, validate_config_migrations,
};
use crate::loader::{ConfigLoader, Layer, LoadOptions, LoadedConfig};

pub(super) struct LoadSession<T> {
    defaults: Value,
    options: LoadOptions<T>,
    arg_overrides: Vec<ParsedArgOverride>,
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
        if let Some((path, _)) = &options.config_version {
            let _ = normalize_version_registration_path(path)?;
        }
        validate_config_migrations(&options.migrations)?;
        if !options.migrations.is_empty() && options.config_version.is_none() {
            return Err(ConfigError::MetadataInvalid {
                path: String::new(),
                message:
                    "configuration migrations require ConfigLoader::config_version(...) to be set"
                        .to_owned(),
            });
        }

        let arg_overrides = if let Some(source) = options.args_source.take() {
            let mut parsed = parse_args(source)?;
            options.files.append(&mut parsed.files);
            options.profile = parsed.profile.or(options.profile);
            parsed.overrides
        } else {
            Vec::new()
        };
        let defaults = defaults?;
        ensure_root_object(&defaults)?;

        Ok(Self {
            defaults,
            options,
            arg_overrides,
            layers: Vec::new(),
        })
    }

    pub(super) fn load(mut self) -> Result<LoadedConfig<T>, ConfigError> {
        self.collect_layers()?;
        self.finish()
    }

    fn push_canonical_layer(&mut self, layer: Layer, shape: &Value) -> Result<(), ConfigError> {
        self.layers.push(canonicalize_layer_paths(
            layer,
            &self.options.metadata,
            shape,
        )?);
        Ok(())
    }

    fn recanonicalize_metadata(&mut self) -> Result<(), ConfigError> {
        self.options.metadata = canonicalize_metadata_against_layers(
            std::mem::take(&mut self.options.metadata),
            &self.layers,
        )?;
        Ok(())
    }
}
