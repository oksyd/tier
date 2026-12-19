use super::{
    AuditReport, ConfigReport, DoctorReport, REPORT_FORMAT_VERSION, render::render_doctor,
};

impl ConfigReport {
    /// Returns the final redacted configuration rendered as pretty JSON.
    #[must_use]
    pub fn redacted_pretty_json(&self) -> String {
        format!("{:#}", self.redacted_final_value())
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
            .iter()
            .map(|(path, steps)| (path.clone(), self.explain_recorded_path(path, steps)))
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
