use std::path::PathBuf;

use super::super::{ArgsSource, ConfigLoader, EnvSource, FileSource, Layer, PendingCustomLayer};

impl<T> ConfigLoader<T> {
    /// Adds a required configuration file.
    #[must_use]
    pub fn file(self, path: impl Into<PathBuf>) -> Self {
        self.with_file(FileSource::new(path))
    }

    /// Adds an optional configuration file.
    #[must_use]
    pub fn optional_file(self, path: impl Into<PathBuf>) -> Self {
        self.with_file(FileSource::optional(path))
    }

    /// Adds a custom file source definition.
    #[must_use]
    pub fn with_file(mut self, file: FileSource) -> Self {
        self.options.files.push(file);
        self
    }

    /// Adds an environment variable source.
    #[must_use]
    pub fn env(mut self, source: EnvSource) -> Self {
        self.options.env_sources.push(source);
        self
    }

    /// Adds CLI overrides from an [`ArgsSource`].
    ///
    /// Sources apply in registration order. Each source checks its own
    /// assignments for conflicts. The last explicit profile applies to all files.
    #[must_use]
    pub fn args(mut self, source: ArgsSource) -> Self {
        self.options.args_sources.push(source);
        self
    }

    /// Adds a custom serializable layer.
    pub fn layer(mut self, layer: Layer) -> Self {
        self.options
            .custom_layers
            .push(PendingCustomLayer::Immediate(layer));
        self
    }
}
