mod target;
mod worker;

use std::path::PathBuf;
use std::sync::mpsc;
use std::time::{Duration, Instant};

use notify::{RecursiveMode, Watcher};

use crate::ConfigError;

use self::target::{collect_watch_registrations, prepare_watch_targets};
use self::worker::{NativeEvents, run_native_watch_loop};
use super::watch::WatchMessage;
use super::{ConfigWatcher, ReloadHandle, ReloadOptions};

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
    let paths = paths
        .into_iter()
        .map(std::path::absolute)
        .collect::<Result<Vec<_>, _>>()
        .map_err(|error| ConfigError::Watch {
            message: error.to_string(),
        })?;
    let targets = prepare_watch_targets(&paths)?;
    if targets.is_empty() {
        return Err(ConfigError::Watch {
            message: "at least one path must be watched".to_owned(),
        });
    }

    let (tx, rx) = mpsc::channel();
    let callback_tx = tx.clone();
    // Targets already include links and their destinations. A second walk
    // by the backend would report link cycles and dangling links as errors.
    let mut watcher = notify::RecommendedWatcher::new(
        move |event| {
            let _ = callback_tx.send(WatchMessage::Event(event));
        },
        notify::Config::default().with_follow_symlinks(false),
    )
    .map_err(map_watch_error)?;

    for registration in collect_watch_registrations(&targets) {
        registration
            .register(&mut watcher)
            .map_err(map_watch_error)?;
    }

    Ok(ConfigWatcher::spawn(handle, tx, move |handle, stopped| {
        let events = NativeEvents { rx, stopped };
        run_native_watch_loop(handle, paths, targets, watcher, events, debounce, options);
    }))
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
