use serde_json::Value;

use crate::path::parse_array_index_segment;

use super::{ConfigReport, Explanation, ResolutionStep, lookup::path_overlaps_secret};

impl ConfigReport {
    /// Returns the final configuration value with secret paths redacted.
    #[must_use]
    pub fn redacted_value(&self) -> Value {
        self.redacted_final.clone()
    }

    /// Explains how a configuration path was resolved.
    #[must_use]
    pub fn explain(&self, path: &str) -> Option<Explanation> {
        let path = self.resolve_path(path)?;
        Some(self.explain_recorded_path(&path, self.traces.get(&path)?))
    }

    pub(super) fn explain_recorded_path(
        &self,
        path: &str,
        steps: &[ResolutionStep],
    ) -> Explanation {
        Explanation {
            path: path.to_owned(),
            final_value: recorded_value(&self.redacted_final, path).cloned(),
            steps: steps.to_vec(),
            redacted: path_overlaps_secret(path, &self.secret_paths),
        }
    }
}

// Trace keys are already canonical. A historical object key such as "00"
// must never pick up the current value of array index 0.
fn recorded_value<'a>(mut value: &'a Value, path: &str) -> Option<&'a Value> {
    for segment in path.split_terminator('.') {
        value = if let Value::Array(items) = value {
            if segment.len() > 1 && segment.starts_with('0') {
                return None;
            }
            items.get(parse_array_index_segment(segment).ok()?)?
        } else {
            value.get(segment)?
        };
    }
    Some(value)
}
