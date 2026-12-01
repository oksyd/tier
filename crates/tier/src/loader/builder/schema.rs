use super::super::{
    ConfigLoader, schema_secrets::schema_secret_paths, secret_path::SecretPathSpec,
};

impl<T> ConfigLoader<T>
where
    T: schemars::JsonSchema,
{
    /// Discovers secret paths from the target type's JSON Schema.
    #[must_use]
    pub fn discover_secret_paths_from_schema(mut self) -> Self {
        let schema = crate::schema::json_schema_for::<T>();
        for path in schema_secret_paths(&schema) {
            self.options.secret_paths.insert(SecretPathSpec::new(path));
        }
        self.options.secret_schema = Some(schema);
        self
    }
}
