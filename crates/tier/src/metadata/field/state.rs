use std::borrow::Cow;
use std::collections::BTreeSet;

use super::super::FieldMetadata;

impl FieldMetadata {
    pub(crate) fn set_path_with_array_intent(
        &mut self,
        path: String,
        explicit_array_segments: BTreeSet<usize>,
    ) {
        self.path = path;
        self.path_explicit_array_segments = explicit_array_segments;
    }

    pub(crate) fn try_map_paths<E>(
        &self,
        map: impl Fn(&str, &BTreeSet<usize>) -> Result<String, E>,
    ) -> Result<Cow<'_, Self>, E> {
        let mut field = Cow::Borrowed(self);
        let path = map(&self.path, &self.path_explicit_array_segments)?;
        if path != self.path {
            field.to_mut().path = path;
        }

        let empty = BTreeSet::new();
        for (index, alias) in self.aliases.iter().enumerate() {
            let intent = self
                .alias_explicit_array_segments
                .get(alias)
                .unwrap_or(&empty);
            let mapped = map(alias, intent)?;
            if mapped != *alias {
                let field = field.to_mut();
                if let Some(indices) = field.alias_explicit_array_segments.remove(alias) {
                    field
                        .alias_explicit_array_segments
                        .insert(mapped.clone(), indices);
                }
                field.aliases[index] = mapped;
            }
        }
        Ok(field)
    }
}

#[cfg(test)]
mod tests {
    use super::FieldMetadata;

    #[test]
    fn mapping_paths_keeps_alias_array_intent_keyed_by_the_mapped_alias() {
        let declared = FieldMetadata::new("users[0].groups.00.password")
            .alias("users[0].groups.00.legacyPassword");

        let field = declared
            .try_map_paths(|path, _| Ok::<_, ()>(path.replace(".00.", ".0.")))
            .expect("path mapping succeeds");

        assert_eq!(declared.path, "users.0.groups.00.password");
        assert_eq!(field.path, "users.0.groups.0.password");
        assert_eq!(field.aliases, ["users.0.groups.0.legacyPassword"]);
        assert_eq!(
            field.alias_explicit_array_segments["users.0.groups.0.legacyPassword"],
            std::collections::BTreeSet::from([1])
        );
    }
}
