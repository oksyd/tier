use std::collections::{BTreeMap, BTreeSet};
use std::path::PathBuf;
use std::sync::mpsc::{self, RecvTimeoutError};
use std::time::{Duration, SystemTime};

use super::{ConfigWatcher, ReloadHandle, ReloadOptions};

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
    let mut seen = collect_states(&paths);
    ConfigWatcher::spawn(handle, stop, move |handle, stopped| {
        while matches!(
            stop_rx.recv_timeout(interval),
            Err(RecvTimeoutError::Timeout)
        ) {
            let current = collect_states(&paths);
            if current != seen {
                if !handle.reload_from_watcher(&options, &stopped) {
                    return;
                }
                seen = current;
            }
        }
    })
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

fn collect_states(paths: &[PathBuf]) -> BTreeMap<PathBuf, PathState> {
    let mut states = BTreeMap::new();
    let mut visited = BTreeSet::new();
    let mut pending = paths.to_vec();
    while let Some(path) = pending.pop() {
        let metadata = std::fs::symlink_metadata(&path).ok();
        let link = metadata
            .as_ref()
            .filter(|metadata| metadata.file_type().is_symlink())
            .map(|metadata| LinkState {
                modified: metadata.modified().ok(),
                target: std::fs::read_link(&path).ok(),
            });
        let metadata = if link.is_some() {
            std::fs::metadata(&path).ok()
        } else {
            metadata
        };
        // Keep each link's metadata but walk shared subtrees once. Canonical
        // child paths keep the snapshot independent of directory entry order.
        if metadata.as_ref().is_some_and(std::fs::Metadata::is_dir)
            && let Ok(dir) = std::fs::canonicalize(&path)
            && visited.insert(dir.clone())
            && let Ok(entries) = std::fs::read_dir(dir)
        {
            pending.extend(entries.flatten().map(|entry| entry.path()));
        }
        states.insert(
            path,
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
    }
    states
}

#[cfg(all(test, unix))]
#[test]
fn a_poll_tracks_each_link_but_visits_the_shared_directory_only_once() {
    use std::os::unix::fs::symlink;
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path().canonicalize().unwrap();
    let target = root.join("target");
    std::fs::create_dir(&target).unwrap();
    std::fs::write(target.join("config"), "first").unwrap();
    symlink("target", root.join("a")).unwrap();
    symlink("target", root.join("b")).unwrap();
    symlink("..", target.join("parent")).unwrap();

    let paths = [root.clone(), root.join("a"), target.clone()];
    let seen = collect_states(&paths);
    assert!(seen.contains_key(&root.join("a")));
    assert!(seen.contains_key(&root.join("b")));
    assert!(seen.contains_key(&target.join("config")));
    assert_eq!(
        seen.keys().filter(|path| path.ends_with("config")).count(),
        1
    );
}
