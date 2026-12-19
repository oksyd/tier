use std::collections::{BTreeMap, BTreeSet};

use serde_json::Value;

use crate::error::ConfigError;
use crate::metadata::{AliasContext, MetadataPathSpec, resolve_aliases, resolve_checked_aliases};
use crate::path::{
    UnknownNumeric, canonicalize_runtime_path, get_value_at_path, get_value_at_path_mut,
    infer_array_indices, insert_resolved_value, is_array_index_segment, parse_array_index_segment,
    path_starts_with_pattern, resolve_write_path, visit_paths,
};
use crate::report::{AppliedMigration, ConfigReport};

use super::canonical::{canonicalize_value_paths, resolve_metadata_paths, secret_path_variants};
use super::migration::{ConfigMigration, ConfigMigrationKind, MigrationConflictPolicy};
use super::path::parse_registered_path;
use super::{SourceKind, SourceTrace};

fn write_migration_value(
    root: &mut Value,
    spec: &MetadataPathSpec,
    value: Value,
) -> Result<String, String> {
    // The merged document is the base shape. A null parent can be filled,
    // and newly inferred arrays determine the final spelling of the path.
    let (path, arrays) = resolve_write_path(
        None,
        Some(root),
        &spec.path,
        &spec.explicit_array_segments,
        UnknownNumeric::Index,
    )?;
    insert_resolved_value(root, &path, &arrays, value)?;
    Ok(path)
}

// Keep live path metadata separate from the report's historical contributions.
// Both renames and array removals change the meaning of those original paths.
struct MigrationMetadata<'a> {
    string_coercion_paths: &'a mut BTreeSet<String>,
    sources: BTreeMap<String, (Vec<String>, SourceTrace)>,
}

impl<'a> MigrationMetadata<'a> {
    fn new(
        value: &Value,
        string_coercion_paths: &'a mut BTreeSet<String>,
        report: &ConfigReport,
    ) -> Self {
        let mut sources = BTreeMap::new();
        visit_paths(value, "", &mut |path, _| {
            if let Some(source) = report
                .nearest_source(path)
                .or_else(|| report.nearest_source(""))
            {
                sources.insert(path.to_owned(), (Vec::new(), source));
            }
        });
        Self {
            string_coercion_paths,
            sources,
        }
    }

    fn explicit_source_for(&self, path: &str) -> Option<SourceTrace> {
        self.sources.iter().find_map(|(candidate, (_, source))| {
            (subtree_suffix(candidate, path).is_some() && source.kind != SourceKind::Default)
                .then(|| source.clone())
        })
    }

    fn remap(
        &mut self,
        value: &mut Value,
        report: &mut ConfigReport,
        config_metadata: &crate::ConfigMetadata,
        destination: impl Fn(&str) -> Option<String>,
    ) -> Result<(), ConfigError> {
        // A migration can introduce an array for the first time. Resolve indices
        // before checking destination policies and mapping secrets back to history.
        let aliases = resolve_metadata_paths(config_metadata, value)?;
        canonicalize_value_paths(value, &aliases)?;
        let canonical = |path: String| {
            if aliases.is_empty() {
                path
            } else {
                resolve_aliases(
                    &path,
                    &BTreeSet::new(),
                    &aliases,
                    AliasContext::Lookup(value),
                )
                .0
            }
        };
        let destination = |path: &str| destination(path).map(canonical);
        let resolved = report
            .secret_paths()
            .iter()
            .flat_map(|path| secret_path_variants(value, canonicalize_runtime_path(value, path)))
            .map(canonical)
            .collect::<Vec<_>>();
        report.extend_secret_paths(resolved);
        let mut secrets = BTreeSet::new();
        for (path, (mut history, source)) in std::mem::take(&mut self.sources) {
            let Some(target) = destination(&path) else {
                continue;
            };
            let Some(current) = get_value_at_path(value, &target) else {
                continue;
            };
            if target != path {
                super::policy::enforce_source_policy(
                    &target,
                    &source,
                    config_metadata,
                    &crate::path::array_paths_in(value),
                )?;
                report.record_migrated_value(&path, &target, current, &source);
                history.push(path);
                // A later rename can be the first to declare the value secret.
                // Protect every intermediate name, including its recorded steps.
                if report.secret_paths().iter().any(|secret| {
                    path_starts_with_pattern(&target, secret)
                        || history
                            .iter()
                            .any(|old| path_starts_with_pattern(old, secret))
                }) {
                    secrets.insert(target.clone());
                    secrets.extend(history.iter().cloned());
                }
            }
            self.sources.insert(target, (history, source));
        }
        report.extend_secret_paths(secrets);
        *self.string_coercion_paths = self
            .string_coercion_paths
            .iter()
            .filter_map(|path| destination(path))
            .collect();
        report.replace_alias_overrides(aliases);
        Ok(())
    }
}

fn subtree_suffix<'a>(path: &'a str, root: &str) -> Option<&'a str> {
    path.strip_prefix(root)
        .filter(|suffix| suffix.is_empty() || suffix.starts_with('.'))
}

fn removed_array_element(value: &Value, path: &str) -> Option<(String, usize)> {
    let (parent, index) = path.rsplit_once('.')?;
    get_value_at_path(value, parent)?.as_array()?;
    Some((parent.to_owned(), parse_array_index_segment(index).ok()?))
}

fn path_after_removal(
    candidate: &str,
    removed: &str,
    array_element: Option<&(String, usize)>,
) -> Option<String> {
    if subtree_suffix(candidate, removed).is_some() {
        return None;
    }
    if let Some((parent, removed_index)) = array_element
        && let Some(suffix) = subtree_suffix(candidate, parent)
        && let Some(suffix) = suffix.strip_prefix('.')
    {
        let (index, tail) = suffix
            .split_once('.')
            .map_or((suffix, ""), |(index, _)| (index, &suffix[index.len()..]));
        if let Ok(index) = parse_array_index_segment(index)
            && index > *removed_index
        {
            return Some(format!("{parent}.{}{tail}", index - 1));
        }
    }
    Some(candidate.to_owned())
}

pub(super) fn prepare_config_version(
    version: Option<(String, u32)>,
    migrations: &[ConfigMigration],
) -> Result<Option<(MetadataPathSpec, u32)>, ConfigError> {
    let version = version
        .map(|(path, version)| {
            parse_migration_path(&path, "configuration version path").map(|spec| (spec, version))
        })
        .transpose()?;
    for migration in migrations {
        match &migration.kind {
            ConfigMigrationKind::Rename { from, to, .. } => {
                parse_migration_path(from, "migration path")?;
                parse_migration_path(to, "migration path")?;
            }
            ConfigMigrationKind::Remove { path } => {
                parse_migration_path(path, "migration path")?;
            }
        }
    }

    if !migrations.is_empty() && version.is_none() {
        return Err(ConfigError::MetadataInvalid {
            path: String::new(),
            message: "configuration migrations require ConfigLoader::config_version(...) to be set"
                .to_owned(),
        });
    }
    Ok(version)
}

pub(super) fn apply_config_migrations(
    merged: &mut Value,
    version_path: &MetadataPathSpec,
    current_version: u32,
    migrations: &[ConfigMigration],
    config_metadata: &crate::ConfigMetadata,
    string_coercion_paths: &mut BTreeSet<String>,
    report: &mut ConfigReport,
) -> Result<(), ConfigError> {
    let version_path = canonicalize_migration_path(
        merged,
        version_path,
        "configuration version path",
        config_metadata,
    )?;
    let mut working_version = read_config_version(
        merged,
        &version_path.path,
        string_coercion_paths.contains(&version_path.path),
    )?;
    if working_version > current_version {
        return Err(ConfigError::UnsupportedConfigVersion {
            path: version_path.path,
            found: working_version,
            supported: current_version,
        });
    }

    let mut pending = migrations
        .iter()
        .filter(|m| working_version < m.since_version && m.since_version <= current_version)
        .collect::<Vec<_>>();
    if !pending.is_empty() {
        pending.sort_by_key(|migration| migration.since_version);
        let mut metadata = MigrationMetadata::new(merged, string_coercion_paths, report);
        for group in pending.chunk_by(|a, b| a.since_version == b.since_version) {
            for migration in group {
                apply_config_migration(
                    merged,
                    migration,
                    working_version,
                    &mut metadata,
                    config_metadata,
                    report,
                )?;
            }
            working_version = group[0].since_version;
        }
    }

    write_migration_value(merged, &version_path, Value::from(current_version)).map_err(
        |message| ConfigError::InvalidConfigVersion {
            path: version_path.path,
            message,
        },
    )?;

    Ok(())
}

fn apply_config_migration(
    merged: &mut Value,
    migration: &ConfigMigration,
    from_version: u32,
    metadata: &mut MigrationMetadata<'_>,
    config_metadata: &crate::ConfigMetadata,
    report: &mut ConfigReport,
) -> Result<(), ConfigError> {
    match &migration.kind {
        ConfigMigrationKind::Rename {
            from,
            to,
            conflict_policy,
        } => {
            let from = parse_migration_path(from, "migration path")?;
            let to = parse_migration_path(to, "migration path")?;
            let from =
                canonicalize_migration_path(merged, &from, "migration path", config_metadata)?;
            let mut to =
                canonicalize_migration_path(merged, &to, "migration path", config_metadata)?;
            if from.path == to.path || get_value_at_path(merged, &from.path).is_none() {
                return Ok(());
            }
            reject_array_element_rename(merged, &from)?;
            reject_array_element_rename(merged, &to)?;

            let keep_target = match (conflict_policy, metadata.explicit_source_for(&to.path)) {
                (MigrationConflictPolicy::Error, Some(source)) => {
                    return Err(ConfigError::MigrationConflict {
                        from_path: from.path,
                        to_path: to.path,
                        provenance: Some(source),
                    });
                }
                (MigrationConflictPolicy::KeepTarget, Some(_)) => {
                    // The new layout is already present. Removing its parent
                    // would also remove the very field we must retain.
                    if subtree_suffix(&to.path, &from.path).is_some() {
                        return Ok(());
                    }
                    true
                }
                _ => false,
            };
            if !keep_target && config_metadata.has_source_policies() {
                let mut replacement_sources = BTreeMap::new();
                for (path, (_, trace)) in &metadata.sources {
                    if subtree_suffix(path, &from.path).is_some() {
                        replacement_sources.entry(trace.kind).or_insert(trace);
                    }
                }
                for path in metadata.sources.keys() {
                    if let Some(suffix) = subtree_suffix(path, &to.path)
                        && subtree_suffix(path, &from.path).is_none()
                        && get_value_at_path(merged, &format!("{}{suffix}", from.path)).is_none()
                    {
                        // Prior migrations can create a parent with no direct
                        // source entry, or add values below a default parent.
                        // Every contributor to that replacement subtree must
                        // be allowed to delete the target's missing descendants.
                        for trace in replacement_sources.values() {
                            super::policy::enforce_source_policy(
                                path,
                                trace,
                                config_metadata,
                                &crate::path::array_paths_in(merged),
                            )?;
                        }
                    }
                }
            }
            let value = take_value_at_path(merged, &from.path);
            if !keep_target && let Some(value) = value {
                to.path = write_migration_value(merged, &to, value).map_err(|message| {
                    ConfigError::MetadataInvalid {
                        path: to.path.clone(),
                        message: format!("failed to apply migration: {message}"),
                    }
                })?;
            }
            metadata.remap(merged, report, config_metadata, |path| {
                if let Some(suffix) = subtree_suffix(path, &from.path) {
                    (!keep_target).then(|| format!("{}{suffix}", to.path))
                } else if !keep_target && subtree_suffix(path, &to.path).is_some() {
                    None
                } else {
                    Some(path.to_owned())
                }
            })?;
            report.record_migration(AppliedMigration {
                kind: "rename".to_owned(),
                from_version,
                to_version: migration.since_version,
                from_path: from.path,
                to_path: Some(to.path),
                note: migration.note.clone(),
            });
        }
        ConfigMigrationKind::Remove { path } => {
            let path = parse_migration_path(path, "migration path")?;
            let path =
                canonicalize_migration_path(merged, &path, "migration path", config_metadata)?;
            let array_element = removed_array_element(merged, &path.path);
            if take_value_at_path(merged, &path.path).is_some() {
                metadata.remap(merged, report, config_metadata, |candidate| {
                    path_after_removal(candidate, &path.path, array_element.as_ref())
                })?;
                report.record_migration(AppliedMigration {
                    kind: "remove".to_owned(),
                    from_version,
                    to_version: migration.since_version,
                    from_path: path.path,
                    to_path: None,
                    note: migration.note.clone(),
                });
            }
        }
    }
    Ok(())
}

fn reject_array_element_rename(value: &Value, spec: &MetadataPathSpec) -> Result<(), ConfigError> {
    let Some((parent, last)) = spec.path.rsplit_once('.') else {
        return Ok(());
    };
    // Missing and null parents have no shape. Objects can have numeric keys.
    if spec
        .explicit_array_segments
        .contains(&parent.split('.').count())
        || get_value_at_path(value, parent)
            .filter(|parent| !parent.is_null())
            .map_or_else(|| is_array_index_segment(last), Value::is_array)
    {
        return Err(ConfigError::MetadataInvalid {
            path: spec.path.clone(),
            message: format!(
                "rename migrations cannot move entire array element `{last}`; migrate fields within the element or replace the array explicitly"
            ),
        });
    }
    Ok(())
}

fn parse_migration_path(path: &str, kind: &str) -> Result<MetadataPathSpec, ConfigError> {
    let spec = parse_registered_path(path, kind)?;
    if spec.path.split('.').any(|segment| segment == "*") {
        return Err(ConfigError::MetadataInvalid {
            path: spec.path,
            message: format!("invalid {kind}: wildcards are not supported"),
        });
    }
    Ok(spec)
}

fn canonicalize_migration_path(
    value: &Value,
    spec: &MetadataPathSpec,
    kind: &str,
    metadata: &crate::ConfigMetadata,
) -> Result<MetadataPathSpec, ConfigError> {
    let aliases = metadata.alias_override_specs()?;
    let mut target = spec.clone();
    if !aliases.is_empty() {
        infer_array_indices(
            value,
            &mut target.path,
            &spec.path,
            &mut target.explicit_array_segments,
        );
    }
    (target.path, target.explicit_array_segments) = resolve_checked_aliases(
        &target.path,
        &target.explicit_array_segments,
        &aliases,
        value,
    )
    .map_err(|message| ConfigError::MetadataInvalid {
        path: spec.path.clone(),
        message: format!("invalid {kind}: {message}"),
    })?;
    Ok(target)
}

fn read_config_version(
    value: &Value,
    path: &str,
    allow_string_coercion: bool,
) -> Result<u32, ConfigError> {
    let Some(found) = get_value_at_path(value, path) else {
        return Ok(0);
    };

    let version = found.as_u64().or_else(|| {
        allow_string_coercion
            .then(|| found.as_str()?.trim().parse::<u64>().ok())
            .flatten()
    });
    let Some(version) = version else {
        return Err(ConfigError::InvalidConfigVersion {
            path: path.to_owned(),
            message: "expected an unsigned integer".to_owned(),
        });
    };

    u32::try_from(version).map_err(|_| ConfigError::InvalidConfigVersion {
        path: path.to_owned(),
        message: "version must fit in u32".to_owned(),
    })
}

fn take_value_at_path(root: &mut Value, path: &str) -> Option<Value> {
    let (parent, key) = path.rsplit_once('.').unwrap_or(("", path));
    match get_value_at_path_mut(root, parent)? {
        Value::Object(map) => map.remove(key),
        Value::Array(values) => {
            let index = parse_array_index_segment(key).ok()?;
            (index < values.len()).then(|| values.remove(index))
        }
        _ => None,
    }
}
