use serde_json::Value;

use crate::LoadedConfig;
use crate::path::{redact_value_tracking, value_changes};

#[derive(Debug, Clone, PartialEq, serde::Serialize, serde::Deserialize)]
/// A single redacted configuration change observed during reload.
pub struct ConfigChange {
    /// Dot-delimited path that changed.
    pub path: String,
    /// Previous redacted value, when present.
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "crate::value::deserialize_present_value"
    )]
    pub before: Option<Value>,
    /// New redacted value, when present.
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "crate::value::deserialize_present_value"
    )]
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
    let diff = value_changes(
        before.raw_final_value(),
        after.raw_final_value(),
        crate::value::values_equal,
    );
    let changed_paths = diff.keys().cloned().collect::<Vec<_>>();

    // A change to the sensitivity policy must protect both snapshots,
    // including values nested in a changed parent object.
    let secrets = before.report().secret_paths() | after.report().secret_paths();
    let changes = diff
        .into_iter()
        .map(|(path, (old, new))| {
            let mut redacted = false;
            let mut render =
                |value: &Value| redact_value_tracking(value, &path, &secrets, &mut redacted);
            ConfigChange {
                before: old.map(&mut render),
                after: new.map(render),
                path,
                redacted,
            }
        })
        .collect();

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
    fn replacing_a_numeric_map_does_not_copy_array_values_into_removed_keys()
    -> Result<(), crate::ConfigError> {
        let map = crate::ConfigLoader::new(json!({"items":{"00":"old"}})).load()?;
        let array = crate::ConfigLoader::new(json!({"items":["private-value"]}))
            .secret_path("items[0]")
            .load()?;
        for (before, after) in [(&map, &array), (&array, &map)] {
            let summary = build_reload_summary(before, after);
            assert_eq!(summary.changed_paths, ["items", "items.0", "items.00"]);
            assert_eq!(
                summary.changes[2].before,
                before.config()["items"].get("00").cloned()
            );
            assert_eq!(
                summary.changes[2].after,
                after.config()["items"].get("00").cloned()
            );
            assert!(!format!("{summary:?}").contains("private-value"));
        }
        Ok(())
    }

    #[test]
    fn reloaded_null_is_distinct_from_a_removed_value() -> Result<(), crate::ConfigError> {
        let before = crate::ConfigLoader::new(json!({"a":null})).load()?;
        let after = crate::ConfigLoader::new(json!({"b":null})).load()?;
        let summary = build_reload_summary(&before, &after);
        let restored: super::ReloadSummary =
            serde_json::from_value(serde_json::to_value(&summary)?)?;
        assert_eq!(summary, restored);
        Ok(())
    }

    #[test]
    fn changed_sensitivity_protects_both_sides_of_a_diff() -> Result<(), crate::ConfigError> {
        let before =
            crate::ConfigLoader::new(json!({"db":{"token":"old","name":"public"}})).load()?;
        let after = crate::ConfigLoader::new(json!({"db":{"token":"new","name":"public"}}))
            .secret_path("db.token")
            .load()?;
        for summary in [
            build_reload_summary(&before, &after),
            build_reload_summary(&after, &before),
        ] {
            for change in summary.changes {
                assert!(change.redacted);
                assert_eq!(change.before, change.after);
                if change.path == "db" {
                    assert_eq!(
                        change.before,
                        Some(json!({"token":"***redacted***","name":"public"}))
                    );
                }
            }
        }
        Ok(())
    }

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
