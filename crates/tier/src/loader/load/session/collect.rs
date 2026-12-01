use serde::de::DeserializeOwned;

use crate::error::ConfigError;
use crate::metadata::canonicalize_path_with_alias_specs_and_array_segments;

use super::LoadSession;
use crate::loader::env_decoder::canonicalize_env_decoders;
use crate::loader::file::load_file_layer;
use crate::loader::layer::OverrideLayer;
use crate::loader::merge::merged_shape_from_layers;
use crate::loader::{Layer, PendingCustomLayer, SourceKind, SourceTrace};

impl<T> LoadSession<T>
where
    T: DeserializeOwned,
{
    pub(super) fn collect_layers(&mut self) -> Result<(), ConfigError> {
        self.add_default_layer()?;
        self.add_file_layers()?;
        self.add_custom_layers()?;
        self.prepare_env_metadata()?;
        self.add_env_layers()?;
        self.add_arg_layers()?;
        self.add_typed_arg_layers()
    }

    fn add_default_layer(&mut self) -> Result<(), ConfigError> {
        let layer = Layer::from_value(
            SourceTrace::new(SourceKind::Default, "defaults"),
            self.defaults.clone(),
        )?;
        let shape = merged_shape_from_layers(&self.defaults, &self.layers, &self.options.metadata)?;
        self.push_canonical_layer(layer, &shape)
    }

    fn add_file_layers(&mut self) -> Result<(), ConfigError> {
        for file in std::mem::take(&mut self.options.files) {
            if let Some(layer) = load_file_layer(file, self.options.profile.as_deref())? {
                let shape =
                    merged_shape_from_layers(&self.defaults, &self.layers, &self.options.metadata)?;
                self.push_canonical_layer(layer, &shape)?;
            }
        }

        Ok(())
    }

    fn add_custom_layers(&mut self) -> Result<(), ConfigError> {
        for pending in std::mem::take(&mut self.options.custom_layers) {
            self.recanonicalize_metadata()?;
            let shape =
                merged_shape_from_layers(&self.defaults, &self.layers, &self.options.metadata)?;
            let layer = match pending {
                PendingCustomLayer::Immediate(layer) => layer,
                PendingCustomLayer::DeferredPatch(patch) => {
                    patch.into_layer_with_shape(shape.clone())?
                }
            };
            self.push_canonical_layer(layer, &shape)?;
        }

        Ok(())
    }

    fn prepare_env_metadata(&mut self) -> Result<(), ConfigError> {
        self.recanonicalize_metadata()?;
        let _ = self.options.metadata.env_overrides()?;
        Ok(())
    }

    fn add_env_layers(&mut self) -> Result<(), ConfigError> {
        for env_source in std::mem::take(&mut self.options.env_sources) {
            self.recanonicalize_metadata()?;
            let env_decoders = canonicalize_env_decoders(
                &self.options.env_decoders,
                &self.options.metadata,
                &self.layers,
            )?;
            let runtime_shape =
                merged_shape_from_layers(&self.defaults, &self.layers, &self.options.metadata)?;
            if let Some(layer) = env_source.into_layer(
                &self.options.metadata,
                &env_decoders,
                &self.layers,
                &runtime_shape,
            )? {
                self.push_canonical_layer(layer, &runtime_shape)?;
            }
        }

        Ok(())
    }

    fn add_arg_layers(&mut self) -> Result<(), ConfigError> {
        if self.arg_overrides.is_empty() {
            return Ok(());
        }

        self.recanonicalize_metadata()?;
        let runtime_shape =
            merged_shape_from_layers(&self.defaults, &self.layers, &self.options.metadata)?;
        let aliases = self.options.metadata.alias_override_specs()?;
        let mut state = OverrideLayer::new(SourceKind::Arguments, "arguments");
        for override_ in std::mem::take(&mut self.arg_overrides) {
            let (path, explicit_array_segments) =
                canonicalize_path_with_alias_specs_and_array_segments(
                    &override_.path,
                    &override_.explicit_array_segments,
                    &aliases,
                    Some(&runtime_shape),
                );
            state.insert_override(
                &override_.source_name,
                &path,
                override_.parsed,
                override_.error_arg,
                Some(&runtime_shape),
                &explicit_array_segments,
            )?;
        }

        if let Some(layer) = state.into_layer() {
            self.push_canonical_layer(layer, &runtime_shape)?;
        }

        Ok(())
    }

    fn add_typed_arg_layers(&mut self) -> Result<(), ConfigError> {
        for patch in std::mem::take(&mut self.options.typed_arg_layers) {
            self.recanonicalize_metadata()?;
            let shape =
                merged_shape_from_layers(&self.defaults, &self.layers, &self.options.metadata)?;
            let layer = patch.into_layer_with_shape(shape.clone())?;
            self.push_canonical_layer(layer, &shape)?;
        }

        Ok(())
    }
}
