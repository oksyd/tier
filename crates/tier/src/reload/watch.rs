use std::path::PathBuf;
use std::sync::mpsc::{self, Receiver, Sender};
use std::thread::JoinHandle;
use std::time::Duration;

#[cfg(feature = "watch")]
use super::native::WatchMessage;
use super::sync::mutex_lock;
use super::{ReloadEvent, ReloadHandle, ReloadOptions};
#[cfg(feature = "watch")]
use crate::ConfigError;
#[cfg(feature = "watch")]
use std::sync::{
    Arc,
    atomic::{AtomicBool, Ordering},
};

/// Handle for a background configuration watcher, using either backend.
///
/// Keep this handle alive while watching. Dropping it stops the watcher and
/// waits for any reload already in progress. When dropped by the reload
/// callback itself, the worker exits after the callback returns.
#[must_use = "dropping the watcher stops background reloads"]
pub struct ConfigWatcher {
    pub(super) stop: WatcherStop,
    pub(super) join: Option<JoinHandle<()>>,
}

pub(super) enum WatcherStop {
    Polling(Sender<()>),
    #[cfg(feature = "watch")]
    Native {
        wake: Sender<WatchMessage>,
        stopped: Arc<AtomicBool>,
    },
}

impl ConfigWatcher {
    /// Stops the watcher and joins the background thread.
    pub fn stop(self) {
        drop(self);
    }
}

impl Drop for ConfigWatcher {
    fn drop(&mut self) {
        match &self.stop {
            WatcherStop::Polling(stop) => {
                let _ = stop.send(());
            }
            #[cfg(feature = "watch")]
            WatcherStop::Native { wake, stopped } => {
                stopped.store(true, Ordering::Release);
                let _ = wake.send(WatchMessage::Stop);
            }
        }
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
        mutex_lock(&self.shared.last_error).clone()
    }

    /// Subscribes to future reload events.
    pub fn subscribe(&self) -> Receiver<ReloadEvent> {
        let (tx, rx) = mpsc::channel();
        mutex_lock(&self.shared.subscribers).push(tx);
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
