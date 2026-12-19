use std::collections::{BTreeMap, BTreeSet};

use serde_json::Value;

use crate::loader::SourceTrace;
use crate::metadata::AliasOverrideSpec;
use crate::path::redact_value;

use super::lookup::path_overlaps_secret;
use super::{AppliedMigration, ConfigReport, ConfigWarning, ResolutionStep};

impl ConfigReport {
    pub(crate) fn new(
        secret_paths: BTreeSet<String>,
        alias_overrides: Vec<AliasOverrideSpec>,
    ) -> Self {
        Self {
            // Only deserialization knows the final value after hooks and coercions.
            redacted_final: Value::Null,
            secret_paths,
            alias_overrides,
            traces: BTreeMap::new(),
            applied_sources: Vec::new(),
            validations: Vec::new(),
            warnings: Vec::new(),
            migrations: Vec::new(),
        }
    }

    pub(crate) fn record_source(&mut self, source: SourceTrace) {
        self.applied_sources.push(source);
    }

    pub(crate) fn record_value(
        &mut self,
        path: String,
        value: Option<&Value>,
        source: &SourceTrace,
    ) {
        let redacted = path_overlaps_secret(&path, &self.secret_paths);
        let value = match value {
            Some(value) if redacted => redact_value(value, &path, &self.secret_paths),
            Some(value) => value.clone(),
            None => Value::Null,
        };
        self.traces.entry(path).or_default().push(ResolutionStep {
            source: source.clone(),
            value,
            redacted,
        });
    }

    pub(crate) fn secret_paths(&self) -> &BTreeSet<String> {
        &self.secret_paths
    }

    pub(crate) fn extend_secret_paths(&mut self, paths: impl IntoIterator<Item = String>) {
        let added: BTreeSet<_> = paths
            .into_iter()
            .filter(|path| !self.secret_paths.contains(path))
            .collect();
        if added.is_empty() {
            return;
        }

        for (path, steps) in &mut self.traces {
            if !path_overlaps_secret(path, &added) {
                continue;
            }
            for step in steps {
                step.value = redact_value(&step.value, path, &added);
                step.redacted = true;
            }
        }
        self.secret_paths.extend(added);
    }

    pub(crate) fn record_migrated_value(
        &mut self,
        from: &str,
        to: &str,
        value: &Value,
        source: &SourceTrace,
    ) {
        if !path_overlaps_secret(from, &self.secret_paths) {
            return self.record_value(to.to_owned(), Some(value), source);
        }
        let mut value = redact_value(value, from, &self.secret_paths);
        if path_overlaps_secret(to, &self.secret_paths) {
            value = redact_value(&value, to, &self.secret_paths);
        }
        self.traces
            .entry(to.to_owned())
            .or_default()
            .push(ResolutionStep {
                source: source.clone(),
                value,
                redacted: true,
            });
    }

    pub(crate) fn set_final_value(&mut self, final_value: &Value) {
        self.redacted_final = redact_value(final_value, "", &self.secret_paths);
    }

    pub(crate) fn replace_alias_overrides(&mut self, alias_overrides: Vec<AliasOverrideSpec>) {
        self.alias_overrides = alias_overrides;
    }

    pub(crate) fn record_validation(&mut self, name: String) {
        self.validations.push(name);
    }

    pub(crate) fn record_warning(&mut self, warning: ConfigWarning) {
        self.warnings.push(warning);
    }

    pub(crate) fn record_migration(&mut self, migration: AppliedMigration) {
        self.migrations.push(migration);
    }
}
