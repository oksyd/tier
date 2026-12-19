use std::path::PathBuf;
use std::sync::mpsc::{self, Receiver, Sender};
use std::sync::{Arc, atomic::AtomicBool};
use std::thread::{self, JoinHandle};
use std::time::Duration;

use super::sync::{ReloadGate, mutex_lock};
use super::{ReloadEvent, ReloadHandle, ReloadOptions};
#[cfg(feature = "watch")]
use crate::ConfigError;

pub(super) enum WatchMessage {
    #[cfg(feature = "watch")]
    Event(notify::Result<notify::Event>),
    Stop,
}

/// Handle for a background configuration watcher, using either backend.
///
/// Keep this handle alive while watching. Dropping it cancels queued work and
/// waits for the watcher's active reload. If the reload callback drops its own
/// watcher, the worker exits after the callback returns.
#[must_use = "dropping the watcher stops background reloads"]
pub struct ConfigWatcher {
    wake: Sender<WatchMessage>,
    stopped: Arc<AtomicBool>,
    gate: Arc<ReloadGate>,
    join: Option<JoinHandle<()>>,
}

impl ConfigWatcher {
    pub(super) fn spawn<T: Send + Sync + 'static>(
        handle: ReloadHandle<T>,
        wake: Sender<WatchMessage>,
        run: impl FnOnce(ReloadHandle<T>, Arc<AtomicBool>) + Send + 'static,
    ) -> Self {
        let gate = Arc::clone(&handle.shared.reload_gate);
        let stopped = Arc::new(AtomicBool::new(false));
        let flag = Arc::clone(&stopped);
        let join = thread::spawn(move || run(handle, flag));
        Self {
            wake,
            stopped,
            gate,
            join: Some(join),
        }
    }

    /// Stops the watcher and joins the background thread.
    pub fn stop(self) {
        drop(self);
    }
}

impl Drop for ConfigWatcher {
    fn drop(&mut self) {
        self.gate.cancel(&self.stopped);
        let _ = self.wake.send(WatchMessage::Stop);
        if let Some(join) = self.join.take()
            && join.thread().id() != std::thread::current().id()
        {
            let _ = join.join();
        }
    }
}

impl<T> ReloadHandle<T>
where
    T: Send + Sync + 'static,
{
    /// Returns the most recent reload error, if any.
    #[must_use]
    pub fn last_error(&self) -> Option<String> {
        mutex_lock(&self.shared.notifications).last_error.clone()
    }

    /// Subscribes to future reload events.
    pub fn subscribe(&self) -> Receiver<ReloadEvent> {
        let (tx, rx) = mpsc::channel();
        mutex_lock(&self.shared.notifications).subscribers.push(tx);
        rx
    }

    /// Starts a polling watcher that reloads when any watched file changes.
    pub fn start_polling<I, P>(&self, paths: I, interval: Duration) -> ConfigWatcher
    where
        I: IntoIterator<Item = P>,
        P: Into<PathBuf>,
    {
        self.start_polling_with_options(paths, interval, ReloadOptions::default())
    }

    /// Starts a polling watcher with explicit reload behavior options.
    pub fn start_polling_with_options<I, P>(
        &self,
        paths: I,
        interval: Duration,
        options: ReloadOptions,
    ) -> ConfigWatcher
    where
        I: IntoIterator<Item = P>,
        P: Into<PathBuf>,
    {
        super::polling::spawn(
            self.clone(),
            paths.into_iter().map(Into::into).collect(),
            interval,
            options,
        )
    }

    #[cfg(feature = "watch")]
    /// Starts a native filesystem watcher with event debouncing.
    ///
    /// File paths are watched through their parent directories so atomic
    /// replace-and-rename writes still trigger a reload.
    /// Returns an error if no paths are supplied or the debounce duration
    /// cannot be represented by the system clock.
    pub fn start_native<I, P>(
        &self,
        paths: I,
        debounce: Duration,
    ) -> Result<ConfigWatcher, ConfigError>
    where
        I: IntoIterator<Item = P>,
        P: Into<PathBuf>,
    {
        self.start_native_with_options(paths, debounce, ReloadOptions::default())
    }

    /// Starts a native filesystem watcher with explicit reload behavior options.
    #[cfg(feature = "watch")]
    pub fn start_native_with_options<I, P>(
        &self,
        paths: I,
        debounce: Duration,
        options: ReloadOptions,
    ) -> Result<ConfigWatcher, ConfigError>
    where
        I: IntoIterator<Item = P>,
        P: Into<PathBuf>,
    {
        super::native::spawn(
            self.clone(),
            paths.into_iter().map(Into::into).collect(),
            debounce,
            options,
        )
    }
}
