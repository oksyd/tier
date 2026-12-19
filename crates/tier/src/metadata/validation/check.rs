use std::collections::BTreeSet;
use std::fmt::{self, Display, Formatter};

use super::super::paths::{
    normalize_check_path, normalize_check_path_group_specs, path_spec_to_public_path,
};
use super::super::{
    ConfigMetadata, MetadataPathSpec, ValidationCheck, ValidationCheckSpec, resolve_checked_aliases,
};
use crate::ConfigError;
use serde_json::Value;

impl ValidationCheck {
    /// Returns a stable machine-readable rule identifier.
    #[must_use]
    pub fn code(&self) -> &'static str {
        match self {
            Self::AtLeastOneOf { .. } => "at_least_one_of",
            Self::ExactlyOneOf { .. } => "exactly_one_of",
            Self::MutuallyExclusive { .. } => "mutually_exclusive",
            Self::RequiredWith { .. } => "required_with",
            Self::RequiredIf { .. } => "required_if",
        }
    }
}

impl ValidationCheckSpec {
    pub(in crate::metadata) fn from_public(check: ValidationCheck) -> Option<Self> {
        match check {
            ValidationCheck::AtLeastOneOf { paths } => {
                normalize_check_path_group_specs(paths).map(|paths| Self::AtLeastOneOf { paths })
            }
            ValidationCheck::ExactlyOneOf { paths } => {
                normalize_check_path_group_specs(paths).map(|paths| Self::ExactlyOneOf { paths })
            }
            ValidationCheck::MutuallyExclusive { paths } => normalize_check_path_group_specs(paths)
                .map(|paths| Self::MutuallyExclusive { paths }),
            ValidationCheck::RequiredWith { path, requires } => {
                let path = normalize_check_path(&path);
                let requires = normalize_check_path_group_specs(requires)?;
                Some(Self::RequiredWith { path, requires })
            }
            ValidationCheck::RequiredIf {
                path,
                equals,
                requires,
            } => {
                let path = normalize_check_path(&path);
                let requires = normalize_check_path_group_specs(requires)?;
                Some(Self::RequiredIf {
                    path,
                    equals,
                    requires,
                })
            }
        }
    }

    pub(crate) fn to_public(&self) -> ValidationCheck {
        match self {
            Self::AtLeastOneOf { paths } => ValidationCheck::AtLeastOneOf {
                paths: path_specs_to_public(paths),
            },
            Self::ExactlyOneOf { paths } => ValidationCheck::ExactlyOneOf {
                paths: path_specs_to_public(paths),
            },
            Self::MutuallyExclusive { paths } => ValidationCheck::MutuallyExclusive {
                paths: path_specs_to_public(paths),
            },
            Self::RequiredWith { path, requires } => ValidationCheck::RequiredWith {
                path: path_spec_to_public_path(path),
                requires: path_specs_to_public(requires),
            },
            Self::RequiredIf {
                path,
                equals,
                requires,
            } => ValidationCheck::RequiredIf {
                path: path_spec_to_public_path(path),
                equals: equals.clone(),
                requires: path_specs_to_public(requires),
            },
        }
    }

    pub(crate) fn paths(&self) -> impl Iterator<Item = &MetadataPathSpec> {
        let (trigger, paths) = match self {
            Self::AtLeastOneOf { paths }
            | Self::ExactlyOneOf { paths }
            | Self::MutuallyExclusive { paths } => (None, paths),
            Self::RequiredWith { path, requires } | Self::RequiredIf { path, requires, .. } => {
                (Some(path), requires)
            }
        };
        trigger.into_iter().chain(paths)
    }

    pub(crate) fn paths_mut(
        &mut self,
    ) -> (Option<&mut MetadataPathSpec>, &mut Vec<MetadataPathSpec>) {
        match self {
            Self::AtLeastOneOf { paths }
            | Self::ExactlyOneOf { paths }
            | Self::MutuallyExclusive { paths } => (None, paths),
            Self::RequiredWith { path, requires } | Self::RequiredIf { path, requires, .. } => {
                (Some(path), requires)
            }
        }
    }

    pub(in crate::metadata) fn prefixed(mut self, prefix: &MetadataPathSpec) -> Self {
        let (trigger, paths) = self.paths_mut();
        for spec in trigger.into_iter().chain(paths) {
            *spec = prefix.join(&spec.path, &spec.explicit_array_segments);
        }
        self
    }
}

impl ConfigMetadata {
    // Only the final configuration can establish whether a dotted numeric
    // component and a bracket index refer to the same field.
    pub(crate) fn resolve_check_aliases(&mut self, value: &Value) -> Result<(), ConfigError> {
        if self.check_specs.is_empty() {
            return Ok(());
        }
        let aliases = self.alias_override_specs()?;
        for check in &mut self.check_specs {
            let (trigger, paths) = check.paths_mut();
            for spec in trigger.into_iter().chain(paths.iter_mut()) {
                (spec.path, spec.explicit_array_segments) = resolve_checked_aliases(
                    &spec.path,
                    &spec.explicit_array_segments,
                    &aliases,
                    value,
                )
                .map_err(|message| ConfigError::MetadataInvalid {
                    path: spec.path.clone(),
                    message: format!("invalid metadata path: {message}"),
                })?;
            }
            let mut seen = BTreeSet::new();
            paths.retain(|spec| seen.insert(spec.path.clone()));
        }
        let checks = std::mem::take(&mut self.check_specs);
        self.extend_check_specs(checks);
        Ok(())
    }
}

fn path_specs_to_public(paths: &[MetadataPathSpec]) -> Vec<String> {
    paths.iter().map(path_spec_to_public_path).collect()
}

impl Display for ValidationCheck {
    fn fmt(&self, f: &mut Formatter<'_>) -> fmt::Result {
        match self {
            Self::AtLeastOneOf { paths } => {
                write!(f, "at_least_one_of({})", paths.join(", "))
            }
            Self::ExactlyOneOf { paths } => {
                write!(f, "exactly_one_of({})", paths.join(", "))
            }
            Self::MutuallyExclusive { paths } => {
                write!(f, "mutually_exclusive({})", paths.join(", "))
            }
            Self::RequiredWith { path, requires } => {
                write!(f, "required_with({path} -> {})", requires.join(", "))
            }
            Self::RequiredIf {
                path,
                equals,
                requires,
            } => write!(
                f,
                "required_if({path} == {equals} -> {})",
                requires.join(", ")
            ),
        }
    }
}
