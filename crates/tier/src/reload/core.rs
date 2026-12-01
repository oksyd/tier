use std::sync::Arc;

use crate::{ConfigError, LoadedConfig};

use super::summary::build_reload_summary;
use super::sync::{mutex_lock, write_lock};
use super::{
    ReloadEvent, ReloadFailure, ReloadFailurePolicy, ReloadHandle, ReloadOptions, ReloadState,
    ReloadSummary,
};

impl<T> Clone for ReloadHandle<T> {
    fn clone(&self) -> Self {
        Self {
            shared: Arc::clone(&self.shared),
        }
    }
}

impl<T> ReloadHandle<T>
where
    T: Send + Sync + 'static,
{
    /// Creates a reload handle from a loader closure and performs the initial load.
    pub fn new<F>(loader: F) -> Result<Self, ConfigError>
    where
        F: Fn() -> Result<LoadedConfig<T>, ConfigError> + Send + Sync + 'static,
    {
        let initial = loader()?;
        Ok(Self {
            shared: Arc::new(ReloadState {
                snapshot: std::sync::RwLock::new(Arc::new(initial)),
                loader: Box::new(loader),
                reload_gate: std::sync::Mutex::new(()),
                last_error: std::sync::Mutex::new(None),
                subscribers: std::sync::Mutex::new(Vec::new()),
            }),
        })
    }

    /// Attempts to reload configuration, preserving the previous state on failure.
    pub fn reload(&self) -> Result<(), ConfigError> {
        self.reload_detailed().map(|_| ())
    }

    /// Attempts to reload configuration and returns a structured diff summary.
    pub fn reload_detailed(&self) -> Result<ReloadSummary, ConfigError> {
        self.reload_with_options(&ReloadOptions {
            emit_unchanged: true,
            ..ReloadOptions::default()
        })
    }

    pub(in crate::reload) fn reload_with_options(
        &self,
        options: &ReloadOptions,
    ) -> Result<ReloadSummary, ConfigError> {
        // Reload is a transaction, not merely a synchronized final write. Holding
        // this gate ensures the diff is computed against the state that is
        // actually replaced and prevents a slower stale load from winning later.
        let _reload_guard = mutex_lock(&self.shared.reload_gate);
        let before = self.snapshot();

        match (self.shared.loader)() {
            Ok(next) => {
                let summary = build_reload_summary(&before, &next);
                *write_lock(&self.shared.snapshot) = Arc::new(next);
                *mutex_lock(&self.shared.last_error) = None;
                if options.emit_unchanged || summary.had_changes {
                    self.emit_event(ReloadEvent::Applied(summary.clone()));
                }
                Ok(summary)
            }
            Err(error) => {
                let message = error.to_string();
                self.record_error_message(message.clone());
                self.emit_event(ReloadEvent::Rejected(ReloadFailure {
                    error: message,
                    last_good_retained: true,
                    watcher_stopped: matches!(options.on_error, ReloadFailurePolicy::StopWatcher),
                }));
                Err(error)
            }
        }
    }
}

impl<T> ReloadHandle<T> {
    pub(in crate::reload) fn record_error_message(&self, message: String) {
        *mutex_lock(&self.shared.last_error) = Some(message);
    }

    pub(in crate::reload) fn emit_event(&self, event: ReloadEvent) {
        let mut subscribers = mutex_lock(&self.shared.subscribers);
        subscribers.retain(|subscriber| subscriber.send(event.clone()).is_ok());
    }
}
