mod target;
mod worker;

use std::path::PathBuf;
use std::sync::{Arc, atomic::AtomicBool, mpsc};
use std::thread;
use std::time::{Duration, Instant};

use notify::{RecursiveMode, Watcher};

use crate::ConfigError;

use self::target::{collect_watch_registrations, prepare_watch_targets};
use self::worker::{NativeEvents, run_native_watch_loop};
use super::watch::WatcherStop;
use super::{ConfigWatcher, ReloadHandle, ReloadOptions};

pub(super) enum WatchMessage {
    Event(notify::Result<notify::Event>),
    Stop,
}

pub(super) fn spawn<T>(
    handle: ReloadHandle<T>,
    paths: Vec<PathBuf>,
    debounce: Duration,
    options: ReloadOptions,
) -> Result<ConfigWatcher, ConfigError>
where
    T: Send + Sync + 'static,
{
    if Instant::now().checked_add(debounce).is_none() {
        return Err(ConfigError::Watch {
            message: "debounce duration is too large".to_owned(),
        });
    }
    let targets = prepare_watch_targets(&paths)?;
    if targets.is_empty() {
        return Err(ConfigError::Watch {
            message: "at least one path must be watched".to_owned(),
        });
    }

    let registrations = collect_watch_registrations(&targets);
    let (tx, rx) = mpsc::channel();
    let callback_tx = tx.clone();
    let mut watcher = notify::recommended_watcher(move |event| {
        let _ = callback_tx.send(WatchMessage::Event(event));
    })
    .map_err(map_watch_error)?;

    for registration in &registrations {
        registration
            .register(&mut watcher)
            .map_err(map_watch_error)?;
    }

    let stopped = Arc::new(AtomicBool::new(false));
    let events = NativeEvents {
        rx,
        stopped: Arc::clone(&stopped),
    };
    let join = thread::spawn(move || {
        run_native_watch_loop(handle, paths, targets, watcher, events, debounce, options)
    });

    Ok(ConfigWatcher {
        stop: WatcherStop::Native { wake: tx, stopped },
        join: Some(join),
    })
}

fn map_watch_error(error: notify::Error) -> ConfigError {
    ConfigError::Watch {
        message: error.to_string(),
    }
}

impl target::WatchRegistration {
    fn register(&self, watcher: &mut impl Watcher) -> notify::Result<()> {
        match watcher.watch(&self.root, self.mode()) {
            Err(error) if self.required => Err(error),
            // Ancestor watches improve replacement detection, but callers may
            // only have traversal permission on those directories.
            _ => Ok(()),
        }
    }

    fn mode(&self) -> RecursiveMode {
        if self.recursive {
            RecursiveMode::Recursive
        } else {
            RecursiveMode::NonRecursive
        }
    }
}
