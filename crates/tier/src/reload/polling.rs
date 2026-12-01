use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};
use std::sync::mpsc::{self, RecvTimeoutError};
use std::thread;
use std::time::{Duration, SystemTime};

use super::watch::WatcherStop;
use super::{ConfigWatcher, ReloadFailurePolicy, ReloadHandle, ReloadOptions};

pub(super) fn spawn<T>(
    handle: ReloadHandle<T>,
    paths: Vec<PathBuf>,
    interval: Duration,
    options: ReloadOptions,
) -> ConfigWatcher
where
    T: Send + Sync + 'static,
{
    let (stop, stop_rx) = mpsc::channel();
    let interval = interval.max(Duration::from_millis(1));
    // Capture the baseline before returning so immediate edits are observed.
    let mut seen = collect_mtimes(&paths);
    let join = thread::spawn(move || {
        loop {
            match stop_rx.recv_timeout(interval) {
                Ok(()) | Err(RecvTimeoutError::Disconnected) => return,
                Err(RecvTimeoutError::Timeout) => {}
            }

            let current = collect_mtimes(&paths);
            if current == seen {
                continue;
            }

            let reload_result = handle.reload_with_options(&options);
            seen = current;
            if reload_result.is_err()
                && matches!(options.on_error, ReloadFailurePolicy::StopWatcher)
            {
                return;
            }
        }
    });

    ConfigWatcher {
        stop: WatcherStop::Polling(stop),
        join: Some(join),
    }
}

#[derive(PartialEq, Eq)]
struct PathState {
    modified: Option<SystemTime>,
    len: Option<u64>,
    created: Option<SystemTime>,
    #[cfg(unix)]
    identity: Option<(u64, u64, i64, i64)>,
    link: Option<LinkState>,
}

#[derive(PartialEq, Eq)]
struct LinkState {
    modified: Option<SystemTime>,
    target: Option<PathBuf>,
}

fn collect_mtimes(paths: &[PathBuf]) -> BTreeMap<PathBuf, PathState> {
    let mut mtimes = BTreeMap::new();
    let mut ancestors = BTreeSet::new();
    for path in paths {
        collect_mtimes_recursive(path, &mut mtimes, &mut ancestors);
    }
    mtimes
}

fn collect_mtimes_recursive(
    path: &Path,
    mtimes: &mut BTreeMap<PathBuf, PathState>,
    ancestors: &mut BTreeSet<PathBuf>,
) {
    let metadata = std::fs::symlink_metadata(path).ok();
    let link = metadata
        .as_ref()
        .filter(|metadata| metadata.file_type().is_symlink())
        .map(|metadata| LinkState {
            modified: metadata.modified().ok(),
            target: std::fs::read_link(path).ok(),
        });
    let metadata = if link.is_some() {
        std::fs::metadata(path).ok()
    } else {
        metadata
    };
    mtimes.insert(
        path.to_path_buf(),
        PathState {
            modified: metadata
                .as_ref()
                .and_then(|metadata| metadata.modified().ok()),
            len: metadata.as_ref().map(std::fs::Metadata::len),
            created: metadata
                .as_ref()
                .and_then(|metadata| metadata.created().ok()),
            #[cfg(unix)]
            identity: metadata.as_ref().map(|metadata| {
                use std::os::unix::fs::MetadataExt;
                (
                    metadata.dev(),
                    metadata.ino(),
                    metadata.ctime(),
                    metadata.ctime_nsec(),
                )
            }),
            link,
        },
    );

    let is_dir = metadata
        .as_ref()
        .is_some_and(|metadata| metadata.file_type().is_dir());
    if !is_dir {
        return;
    }

    // Follow directory links, but stop when they lead back into the current
    // traversal. Keep separate aliases so either watched path remains tracked.
    let Ok(canonical_path) = std::fs::canonicalize(path) else {
        return;
    };
    if !ancestors.insert(canonical_path.clone()) {
        return;
    }

    let Ok(entries) = std::fs::read_dir(path) else {
        ancestors.remove(&canonical_path);
        return;
    };

    for entry in entries.flatten() {
        collect_mtimes_recursive(&entry.path(), mtimes, ancestors);
    }
    ancestors.remove(&canonical_path);
}
