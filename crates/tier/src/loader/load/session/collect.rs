use serde::de::DeserializeOwned;

use crate::error::ConfigError;

use super::LoadSession;
use crate::loader::args::ParsedArgOverride;
use crate::loader::canonical::canonicalize_layer_paths;
use crate::loader::env_decoder::canonicalize_env_decoders;
use crate::loader::file::load_file_layer;
use crate::loader::layer::OverrideLayer;
use crate::loader::{PendingCustomLayer, SourceKind};

impl<T> LoadSession<T>
where
    T: DeserializeOwned,
{
    pub(super) fn collect_layers(&mut self) -> Result<(), ConfigError> {
        self.add_file_layers()?;
        self.add_custom_layers()?;
        self.add_env_layers()?;
        for overrides in std::mem::take(&mut self.arg_overrides) {
            self.add_arg_layer(overrides)?;
        }
        self.add_typed_arg_layers()
    }

    fn add_file_layers(&mut self) -> Result<(), ConfigError> {
        for file in std::mem::take(&mut self.options.files) {
            if let Some(layer) = load_file_layer(file, self.options.profile.as_deref())? {
                self.apply_layer(layer)?;
            }
        }

        Ok(())
    }

    fn add_custom_layers(&mut self) -> Result<(), ConfigError> {
        for pending in std::mem::take(&mut self.options.custom_layers) {
            let layer = match pending {
                PendingCustomLayer::Immediate(layer) => layer,
                PendingCustomLayer::DeferredPatch(patch) => {
                    patch.into_layer(&self.merged, &self.options.metadata)?
                }
            };
            self.apply_layer(layer)?;
        }

        Ok(())
    }

    fn add_env_layers(&mut self) -> Result<(), ConfigError> {
        let decoders = std::mem::take(&mut self.options.env_decoders);
        let resolve = |session: &Self| {
            canonicalize_env_decoders(&decoders, &session.options.metadata, &session.merged)
        };
        // Validate registrations even when an optional source is disabled.
        if self.options.env_sources.is_empty() {
            self.options.metadata.env_override_specs()?;
            resolve(self)?;
        }
        for env_source in std::mem::take(&mut self.options.env_sources) {
            let env_decoders = resolve(self)?;
            if let Some(layer) =
                env_source.into_layer(&self.options.metadata, &env_decoders, &self.merged)?
            {
                self.apply_layer(layer)?;
            }
        }

        Ok(())
    }

    fn add_arg_layer(&mut self, overrides: Vec<ParsedArgOverride>) -> Result<(), ConfigError> {
        let mut aliases = self.options.metadata.alias_override_specs()?;
        let mut state = OverrideLayer::new(SourceKind::Arguments, "arguments");
        let mut overrides = overrides.into_iter();
        while let Some(override_) = overrides.next() {
            let whole_array = override_.parsed.value.is_array();
            state.insert_override(override_, &self.merged, &aliases)?;
            // Subsequent indexed edits address the new array, including its
            // field aliases and the destination indices of appended elements.
            if whole_array && overrides.len() > 0 && !aliases.is_empty() {
                aliases = canonicalize_layer_paths(
                    &mut state.layer,
                    &self.options.metadata,
                    Some(&self.merged),
                )?;
            }
        }

        if let Some(layer) = state.into_layer() {
            self.apply_layer(layer)?;
        }

        Ok(())
    }

    fn add_typed_arg_layers(&mut self) -> Result<(), ConfigError> {
        for patch in std::mem::take(&mut self.options.typed_arg_layers) {
            let layer = patch.into_layer(&self.merged, &self.options.metadata)?;
            self.apply_layer(layer)?;
        }

        Ok(())
    }
}
