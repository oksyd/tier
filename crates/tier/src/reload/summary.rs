use serde_json::Value;

use crate::LoadedConfig;
use crate::path::{collect_diff_paths, get_value_at_path, redact_value_tracking};

#[derive(Debug, Clone, PartialEq, serde::Serialize, serde::Deserialize)]
/// A single redacted configuration change observed during reload.
pub struct ConfigChange {
    /// Dot-delimited path that changed.
    pub path: String,
    /// Previous redacted value, when present.
    pub before: Option<Value>,
    /// New redacted value, when present.
    pub after: Option<Value>,
    /// Whether either side of the change was redacted.
    pub redacted: bool,
}

#[derive(Debug, Clone, PartialEq, serde::Serialize, serde::Deserialize)]
/// Structured summary of a successful reload attempt.
pub struct ReloadSummary {
    /// Whether the effective configuration changed.
    pub had_changes: bool,
    /// Changed paths in normalized order.
    pub changed_paths: Vec<String>,
    /// Structured per-path change details.
    pub changes: Vec<ConfigChange>,
}

impl ReloadSummary {
    /// Returns `true` when the reload was a no-op.
    #[must_use]
    pub fn is_noop(&self) -> bool {
        !self.had_changes
    }
}

pub(super) fn build_reload_summary<T>(
    before: &LoadedConfig<T>,
    after: &LoadedConfig<T>,
) -> ReloadSummary {
    let mut changed_paths = Vec::new();
    collect_diff_paths(
        before.raw_final_value(),
        after.raw_final_value(),
        "",
        &mut changed_paths,
    );
    changed_paths.sort();
    changed_paths.dedup();

    let changes = changed_paths
        .iter()
        .map(|path| {
            let mut redacted = false;
            let mut render = |snapshot: &LoadedConfig<T>| {
                let value = get_value_at_path(snapshot.raw_final_value(), path)?;
                Some(redact_value_tracking(
                    value,
                    path,
                    snapshot.report().secret_paths(),
                    &mut redacted,
                ))
            };
            let before_value = render(before);
            let after_value = render(after);
            ConfigChange {
                path: path.clone(),
                before: before_value,
                after: after_value,
                redacted,
            }
        })
        .collect::<Vec<_>>();

    ReloadSummary {
        had_changes: !changed_paths.is_empty(),
        changed_paths,
        changes,
    }
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::build_reload_summary;

    #[test]
    fn reload_summary_treats_numeric_values_semantically() -> Result<(), crate::ConfigError> {
        let before = json!({ "value": 1 });
        let after = json!({ "value": 1.0 });

        let before = crate::ConfigLoader::new(before).load()?;
        let after = crate::ConfigLoader::new(after).load()?;
        let summary = build_reload_summary(&before, &after);

        assert!(summary.is_noop());
        assert!(summary.changed_paths.is_empty());
        assert!(summary.changes.is_empty());
        Ok(())
    }
}
