use crate::export::json_pretty;

use super::{
    AuditReport, ConfigReport, DoctorReport, REPORT_FORMAT_VERSION, render::render_doctor,
};

impl ConfigReport {
    /// Returns the final redacted configuration rendered as pretty JSON.
    #[must_use]
    pub fn redacted_pretty_json(&self) -> String {
        json_pretty(
            self.redacted_final_value(),
            "{\"error\":\"failed to render report\"}",
        )
    }

    /// Builds a machine-readable operational summary of the loaded configuration.
    #[must_use]
    pub fn doctor_report(&self) -> DoctorReport {
        DoctorReport {
            format_version: REPORT_FORMAT_VERSION,
            summary: self.summary(),
            sources: self.applied_sources.clone(),
            validations: self.validations.clone(),
            warnings: self.warnings.clone(),
            migrations: self.migrations.clone(),
            redacted_final: self.redacted_value(),
        }
    }

    /// Builds a machine-readable audit payload including all path traces.
    #[must_use]
    pub fn audit_report(&self) -> AuditReport {
        let traces = self
            .traces
            .keys()
            .filter_map(|path| {
                // Trace keys are already canonical historical paths. Re-resolving
                // them against the final shape can drop or redirect old entries.
                self.explain_recorded_path(path)
                    .map(|explanation| (path.clone(), explanation))
            })
            .collect();

        AuditReport {
            format_version: REPORT_FORMAT_VERSION,
            doctor: self.doctor_report(),
            traces,
        }
    }

    /// Renders a human-readable operational summary of the loaded configuration.
    #[must_use]
    pub fn doctor(&self) -> String {
        render_doctor(&self.doctor_report())
    }
}
