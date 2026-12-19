#![allow(clippy::expect_used, clippy::panic, clippy::unwrap_used)]

use std::fs;
use std::path::Path;
use std::sync::Mutex;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{self, Receiver, RecvTimeoutError};
use std::time::{Duration, SystemTime};

use serde_json::{Value, json};
use tier::{ConfigLoader, ConfigWatcher, ReloadEvent, ReloadHandle};

fn shutdown_waits_for_reload(start: impl Fn(&ReloadHandle<Value>, &Path) -> ConfigWatcher) {
    for explicit_stop in [false, true] {
        let directory = tempfile::tempdir().unwrap();
        let path = directory.path().join("config");
        fs::write(&path, "first").unwrap();
        let loader_path = path.clone();
        let initial = AtomicBool::new(true);
        let (entered_tx, entered_rx) = mpsc::channel();
        let (release_tx, release_rx) = mpsc::channel();
        let release_rx = Mutex::new(release_rx);
        let handle = ReloadHandle::new(move || {
            if !initial.swap(false, Ordering::SeqCst) {
                entered_tx.send(()).unwrap();
                release_rx
                    .lock()
                    .unwrap()
                    .recv_timeout(Duration::from_secs(3))
                    .expect("release the pending reload");
            }
            ConfigLoader::new(json!({"content": fs::read_to_string(&loader_path).unwrap()})).load()
        })
        .unwrap();
        let watcher = start(&handle, &path);
        fs::write(&path, "second").unwrap();
        entered_rx
            .recv_timeout(Duration::from_secs(3))
            .expect("watcher starts reloading");

        let (stopping_tx, stopping_rx) = mpsc::channel();
        let (stopped_tx, stopped_rx) = mpsc::channel();
        let shutdown = std::thread::spawn(move || {
            stopping_tx.send(()).unwrap();
            if explicit_stop {
                watcher.stop();
            } else {
                drop(watcher);
            }
            stopped_tx.send(()).unwrap();
        });
        stopping_rx.recv_timeout(Duration::from_secs(3)).unwrap();
        assert_eq!(
            stopped_rx.recv_timeout(Duration::from_millis(30)),
            Err(RecvTimeoutError::Timeout),
            "shutdown must wait for the pending reload"
        );
        release_tx.send(()).unwrap();
        stopped_rx.recv_timeout(Duration::from_secs(3)).unwrap();
        shutdown.join().unwrap();
        assert_eq!(handle.config()["content"], "second");
    }
}

fn stop_queued_watcher(start: impl FnOnce(&ReloadHandle<Value>, &Path) -> ConfigWatcher) {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("config");
    fs::write(&path, "first").unwrap();
    let (entered, started) = mpsc::channel();
    let (resume, paused) = mpsc::channel();
    let paused = Mutex::new(paused);
    let loads = std::sync::atomic::AtomicUsize::new(0);
    let handle = ReloadHandle::new(move || {
        let load = loads.fetch_add(1, Ordering::Relaxed);
        if load == 1 {
            entered.send(()).unwrap();
            paused
                .lock()
                .unwrap()
                .recv_timeout(Duration::from_secs(5))
                .unwrap();
        }
        ConfigLoader::new(json!({"load": load})).load()
    })
    .unwrap();

    let manual = handle.clone();
    let manual = std::thread::spawn(move || manual.reload().unwrap());
    started.recv_timeout(Duration::from_secs(3)).unwrap();
    let watcher = start(&handle, &path);
    fs::write(path, "second").unwrap();
    // Give the worker time to queue behind the active loader.
    std::thread::sleep(Duration::from_millis(50));
    let (done, stopped) = mpsc::channel();
    let shutdown = std::thread::spawn(move || {
        watcher.stop();
        done.send(()).unwrap();
    });
    let result = stopped.recv_timeout(Duration::from_secs(1));
    resume.send(()).unwrap();
    manual.join().unwrap();
    shutdown.join().unwrap();
    assert_eq!(result, Ok(()));
    assert_eq!(handle.config()["load"], 1);
    assert_eq!(handle.last_error(), None);
}

#[test]
fn stopping_a_queued_polling_watcher_does_not_wait_for_a_manual_reload() {
    stop_queued_watcher(|handle, path| handle.start_polling([path], Duration::from_millis(1)));
}

#[cfg(feature = "watch")]
#[test]
fn stopping_a_queued_native_watcher_does_not_wait_for_a_manual_reload() {
    stop_queued_watcher(|handle, path| handle.start_native([path], Duration::ZERO).unwrap());
}

#[test]
fn a_reload_callback_can_stop_its_own_watcher() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("config");
    fs::write(&path, "first").unwrap();
    let (tx, rx) = mpsc::channel::<ConfigWatcher>();
    let rx = Mutex::new(rx);
    let handle = ReloadHandle::new(move || {
        let watcher = rx.lock().unwrap().try_recv().ok();
        if let Some(watcher) = watcher {
            watcher.stop();
        }
        ConfigLoader::new(json!({})).load()
    })
    .unwrap();
    let events = handle.subscribe();
    let watcher = handle.start_polling_with_options(
        [&path],
        Duration::from_millis(1),
        tier::ReloadOptions {
            emit_unchanged: true,
            ..Default::default()
        },
    );
    tx.send(watcher).unwrap();
    fs::write(path, "second").unwrap();
    assert!(matches!(
        events.recv_timeout(Duration::from_secs(3)),
        Ok(ReloadEvent::Applied(_))
    ));
}

#[test]
fn polling_stop_and_drop_wait_for_pending_reloads() {
    shutdown_waits_for_reload(|handle, path| {
        handle.start_polling([path], Duration::from_millis(1))
    });
}

#[cfg(feature = "watch")]
#[test]
fn native_stop_and_drop_wait_for_pending_reloads() {
    shutdown_waits_for_reload(|handle, path| handle.start_native([path], Duration::ZERO).unwrap());
}

#[cfg(feature = "watch")]
#[test]
fn native_rejects_overflowing_debounce_durations() {
    let directory = tempfile::tempdir().unwrap();
    let path = directory.path().join("config");
    let (handle, _) = handle(&path);
    assert!(matches!(
        handle.start_native([path], Duration::MAX),
        Err(tier::ConfigError::Watch { message }) if message.contains("debounce duration")
    ));
}

fn handle(path: &Path) -> (ReloadHandle<Value>, Receiver<ReloadEvent>) {
    let path = path.to_path_buf();
    let handle = ReloadHandle::new(move || {
        ConfigLoader::new(json!({"content": fs::read_to_string(&path).ok()})).load()
    })
    .unwrap();
    let events = handle.subscribe();
    (handle, events)
}

fn applied(handle: &ReloadHandle<Value>, events: &Receiver<ReloadEvent>, expected: &str) {
    let deadline = std::time::Instant::now() + Duration::from_secs(3);
    while handle.config()["content"] != expected {
        let event = events
            .recv_timeout(deadline.saturating_duration_since(std::time::Instant::now()))
            .expect("configuration should reload");
        assert!(matches!(event, ReloadEvent::Applied(_)), "{event:?}");
    }
}

#[test]
fn polling_observes_replacements_with_preserved_modification_times() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("config");
    fs::write(&path, "first").unwrap();
    let modified = SystemTime::UNIX_EPOCH + Duration::from_secs(1);
    fs::File::options()
        .write(true)
        .open(&path)
        .unwrap()
        .set_modified(modified)
        .unwrap();
    let (handle, events) = handle(&path);
    let watcher = handle.start_polling([&path], Duration::from_millis(10));
    let replacement = dir.path().join("replacement");
    fs::write(&replacement, "second").unwrap();
    fs::File::options()
        .write(true)
        .open(&replacement)
        .unwrap()
        .set_modified(modified)
        .unwrap();
    fs::rename(replacement, path).unwrap();
    applied(&handle, &events, "second");
    watcher.stop();
}

#[cfg(unix)]
#[test]
fn polling_observes_same_size_replacements_with_preserved_modification_times() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("config");
    fs::write(&path, "first").unwrap();
    let modified = SystemTime::UNIX_EPOCH + Duration::from_secs(1);
    fs::File::options()
        .write(true)
        .open(&path)
        .unwrap()
        .set_modified(modified)
        .unwrap();
    let (handle, events) = handle(&path);
    let watcher = handle.start_polling([&path], Duration::from_millis(10));
    let replacement = dir.path().join("replacement");
    fs::write(&replacement, "other").unwrap();
    fs::File::options()
        .write(true)
        .open(&replacement)
        .unwrap()
        .set_modified(modified)
        .unwrap();
    fs::rename(replacement, path).unwrap();
    applied(&handle, &events, "other");
    watcher.stop();
}

#[cfg(feature = "watch")]
#[test]
fn native_file_watch_follows_initially_missing_parents() {
    let dir = tempfile::tempdir().unwrap();
    let parent = dir.path().join("missing/subdir");
    let path = parent.join("config");
    let (handle, events) = handle(&path);
    let watcher = handle
        .start_native([&path], Duration::from_millis(10))
        .unwrap();
    fs::create_dir_all(parent).unwrap();
    fs::write(&path, "first").unwrap();
    applied(&handle, &events, "first");
    fs::write(&path, "second").unwrap();
    applied(&handle, &events, "second");
    watcher.stop();
}

#[cfg(feature = "watch")]
#[test]
fn native_directory_watch_survives_directory_recreation() {
    let dir = tempfile::tempdir().unwrap();
    let watched = dir.path().join("watched");
    fs::create_dir(&watched).unwrap();
    let path = watched.join("config");
    fs::write(&path, "first").unwrap();
    let (handle, events) = handle(&path);
    let watcher = handle
        .start_native([&watched], Duration::from_millis(10))
        .unwrap();
    fs::remove_dir_all(&watched).unwrap();
    std::thread::sleep(Duration::from_millis(100));
    fs::create_dir(&watched).unwrap();
    fs::write(&path, "second").unwrap();
    applied(&handle, &events, "second");
    fs::write(&path, "third").unwrap();
    applied(&handle, &events, "third");
    watcher.stop();
}

#[cfg(feature = "watch")]
#[test]
fn native_file_watch_survives_parent_directory_replacement() {
    let dir = tempfile::tempdir().unwrap();
    let watched = dir.path().join("watched");
    fs::create_dir(&watched).unwrap();
    let path = watched.join("config");
    fs::write(&path, "first").unwrap();
    let (handle, events) = handle(&path);
    let watcher = handle
        .start_native([&path], Duration::from_millis(10))
        .unwrap();
    fs::rename(&watched, dir.path().join("old")).unwrap();
    fs::create_dir(&watched).unwrap();
    fs::write(&path, "second").unwrap();
    applied(&handle, &events, "second");
    fs::write(&path, "third").unwrap();
    applied(&handle, &events, "third");
    watcher.stop();
}

#[cfg(feature = "watch")]
#[test]
fn native_directory_watch_survives_atomic_directory_replacement() {
    let dir = tempfile::tempdir().unwrap();
    let watched = dir.path().join("watched");
    fs::create_dir(&watched).unwrap();
    let path = watched.join("config");
    fs::write(&path, "first").unwrap();
    let (handle, events) = handle(&path);
    let watcher = handle
        .start_native([&watched], Duration::from_millis(10))
        .unwrap();
    fs::rename(&watched, dir.path().join("old")).unwrap();
    fs::create_dir(&watched).unwrap();
    fs::write(&path, "second").unwrap();
    applied(&handle, &events, "second");
    fs::write(&path, "third").unwrap();
    applied(&handle, &events, "third");
    watcher.stop();
}

#[cfg(all(unix, feature = "watch"))]
#[test]
fn native_resolves_parent_components_in_symlink_destinations() {
    let dir = tempfile::tempdir().unwrap();
    fs::create_dir(dir.path().join("nested")).unwrap();
    let path = dir.path().join("config");
    let link = dir.path().join("link");
    fs::write(&path, "first").unwrap();
    std::os::unix::fs::symlink("nested/../config", &link).unwrap();
    let (handle, events) = handle(&link);
    let watcher = handle
        .start_native([&link], Duration::from_millis(10))
        .unwrap();
    fs::write(&path, "second").unwrap();
    applied(&handle, &events, "second");
    watcher.stop();
}

#[cfg(all(unix, feature = "watch"))]
#[test]
fn native_follows_external_file_links_inside_watched_directories() {
    let dir = tempfile::tempdir().unwrap();
    let external = tempfile::tempdir().unwrap();
    let path = external.path().join("config");
    let link = dir.path().join("link");
    fs::write(&path, "first").unwrap();
    std::os::unix::fs::symlink(&path, &link).unwrap();
    let (handle, events) = handle(&link);
    let watcher = handle
        .start_native([dir.path()], Duration::from_millis(10))
        .unwrap();
    fs::write(&path, "second").unwrap();
    applied(&handle, &events, "second");
    watcher.stop();
}
