use std::sync::Arc;
use std::sync::atomic::AtomicBool;

use crate::{ConfigError, LoadedConfig};

use super::summary::build_reload_summary;
use super::sync::{ReloadPermit, mutex_lock, write_lock};
use super::{
    Notifications, ReloadEvent, ReloadFailure, ReloadFailurePolicy, ReloadHandle, ReloadOptions,
    ReloadState, ReloadSummary,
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
                reload_gate: Default::default(),
                notifications: Default::default(),
            }),
        })
    }

    /// Attempts to reload configuration, preserving the previous state on failure.
    /// Calling this recursively from the same loader returns [`ConfigError::RecursiveReload`].
    pub fn reload(&self) -> Result<(), ConfigError> {
        self.reload_detailed().map(|_| ())
    }

    /// Attempts to reload configuration and returns a structured diff summary.
    pub fn reload_detailed(&self) -> Result<ReloadSummary, ConfigError> {
        let permit = self
            .shared
            .reload_gate
            .enter(None)
            .ok_or(ConfigError::RecursiveReload)?;
        self.reload_with_options(
            permit,
            &ReloadOptions {
                emit_unchanged: true,
                ..ReloadOptions::default()
            },
        )
    }

    /// Returns whether this worker should keep watching.
    pub(super) fn reload_from_watcher(
        &self,
        options: &ReloadOptions,
        stopped: &AtomicBool,
    ) -> bool {
        let Some(permit) = self.shared.reload_gate.enter(Some(stopped)) else {
            return false;
        };
        self.reload_with_options(permit, options).is_ok()
            || options.on_error == ReloadFailurePolicy::KeepLastGood
    }

    fn reload_with_options(
        &self,
        permit: ReloadPermit<'_>,
        options: &ReloadOptions,
    ) -> Result<ReloadSummary, ConfigError> {
        let next = (self.shared.loader)().inspect_err(|error| {
            self.reject(error.to_string(), options);
        })?;
        let before = self.snapshot();
        let summary = build_reload_summary(&before, &next);
        *write_lock(&self.shared.snapshot) = Arc::new(next);
        {
            let mut notifications = mutex_lock(&self.shared.notifications);
            notifications.last_error = None;
            if options.emit_unchanged || summary.had_changes {
                notifications.send(|| ReloadEvent::Applied(summary.clone()));
            }
        }
        // The old snapshot may run a user-defined destructor on its last drop.
        drop(permit);
        Ok(summary)
    }
}

impl<T> ReloadHandle<T> {
    pub(in crate::reload) fn reject(&self, message: String, options: &ReloadOptions) -> bool {
        let watcher_stopped = options.on_error == ReloadFailurePolicy::StopWatcher;
        let mut notifications = mutex_lock(&self.shared.notifications);
        notifications.send(|| {
            ReloadEvent::Rejected(ReloadFailure {
                error: message.clone(),
                last_good_retained: true,
                watcher_stopped,
            })
        });
        notifications.last_error = Some(message);
        watcher_stopped
    }
}

impl Notifications {
    fn send(&mut self, event: impl Fn() -> ReloadEvent) {
        self.subscribers
            .retain(|subscriber| subscriber.send(event()).is_ok());
    }
}

#[cfg(test)]
mod tests {
    use std::sync::{Arc, OnceLock, Weak};

    use super::{ReloadHandle, ReloadState};
    use crate::ConfigLoader;

    #[test]
    fn recursive_reload_is_rejected_without_interrupting_the_outer_reload() {
        let owner = Arc::new(OnceLock::<Weak<ReloadState<serde_json::Value>>>::new());
        let callback = Arc::clone(&owner);
        let handle = ReloadHandle::new(move || {
            if let Some(shared) = callback.get().and_then(Weak::upgrade) {
                let handle = ReloadHandle { shared };
                assert!(matches!(
                    handle.reload(),
                    Err(crate::ConfigError::RecursiveReload)
                ));
            }
            ConfigLoader::new(serde_json::json!({"ready": callback.get().is_some()})).load()
        })
        .unwrap();
        owner.set(Arc::downgrade(&handle.shared)).unwrap();
        assert_eq!(handle.reload_detailed().unwrap().changed_paths, ["ready"]);
        assert!(handle.last_error().is_none());
    }

    #[derive(serde::Deserialize)]
    struct Probe {
        #[serde(skip)]
        owner: OnceLock<Weak<ReloadState<Self>>>,
    }

    impl Drop for Probe {
        fn drop(&mut self) {
            if let Some(state) = self.owner.get().and_then(Weak::upgrade) {
                assert!(state.reload_gate.enter(None).is_some());
            }
        }
    }

    #[test]
    fn replaced_config_is_dropped_outside_the_reload_gate() -> Result<(), crate::ConfigError> {
        let handle =
            ReloadHandle::new(|| ConfigLoader::<Probe>::from_value(serde_json::json!({})).load())?;
        handle
            .snapshot()
            .owner
            .set(Arc::downgrade(&handle.shared))
            .unwrap();
        handle.reload()
    }
}
