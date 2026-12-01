use std::sync::mpsc::{Receiver, RecvTimeoutError};
use std::sync::{
    Arc,
    atomic::{AtomicBool, Ordering},
};
use std::time::{Duration, Instant};

use super::WatchMessage;
use super::target::{
    WatchTarget, absolutize_event_path, collect_watch_registrations, prepare_watch_targets,
};
use crate::reload::{ReloadEvent, ReloadFailure, ReloadFailurePolicy, ReloadHandle, ReloadOptions};
use notify::{Event, EventKind, RecommendedWatcher, Watcher};
use std::path::PathBuf;

pub(super) struct NativeEvents {
    pub(super) rx: Receiver<WatchMessage>,
    pub(super) stopped: Arc<AtomicBool>,
}

pub(super) fn run_native_watch_loop<T>(
    handle: ReloadHandle<T>,
    paths: Vec<PathBuf>,
    mut targets: Vec<WatchTarget>,
    mut watcher: RecommendedWatcher,
    events: NativeEvents,
    debounce: Duration,
    options: ReloadOptions,
) where
    T: Send + Sync + 'static,
{
    loop {
        if !wait_for_reload(&handle, &targets, &events, debounce, &options) {
            return;
        }

        // Link replacements can point outside the original watch roots. Rebuild
        // subscriptions before loading the new target and observing future edits.
        let mut watch_error = None;
        match prepare_watch_targets(&paths) {
            Ok(next) => {
                let old = collect_watch_registrations(&targets);
                let new = collect_watch_registrations(&next);
                // An unchanged path may now refer to a new directory inode.
                // Reset registrations before loading so the next snapshot and
                // subsequent events both refer to the current filesystem tree.
                for registration in &old {
                    let _ = watcher.unwatch(&registration.root);
                }
                for registration in &new {
                    if let Err(error) = registration.register(&mut watcher) {
                        watch_error = Some(format!("watch error: {error}"));
                    }
                }
                targets = next;
            }
            Err(error) => watch_error = Some(error.to_string()),
        }
        if let Some(error) = watch_error {
            if reject_watch_error(&handle, error, &options) {
                return;
            }
            continue;
        }

        if handle.reload_with_options(&options).is_err()
            && matches!(options.on_error, ReloadFailurePolicy::StopWatcher)
        {
            return;
        }
    }
}

fn wait_for_reload<T>(
    handle: &ReloadHandle<T>,
    targets: &[WatchTarget],
    events: &NativeEvents,
    debounce: Duration,
    options: &ReloadOptions,
) -> bool {
    let mut deadline: Option<Instant> = None;
    while !events.stopped.load(Ordering::Acquire) {
        let message = match deadline {
            Some(deadline) => {
                let remaining = deadline.saturating_duration_since(Instant::now());
                if remaining.is_zero() {
                    return true;
                }
                events.rx.recv_timeout(remaining)
            }
            None => events.rx.recv().map_err(|_| RecvTimeoutError::Disconnected),
        };
        match message {
            Ok(WatchMessage::Stop) | Err(RecvTimeoutError::Disconnected) => return false,
            Err(RecvTimeoutError::Timeout) => return true,
            Ok(WatchMessage::Event(Ok(event))) => {
                if event_requires_reload(&event, targets) {
                    if let Some(next) = Instant::now().checked_add(debounce) {
                        deadline = Some(next);
                    } else if reject_watch_error(
                        handle,
                        "debounce duration is too large".to_owned(),
                        options,
                    ) {
                        return false;
                    }
                }
            }
            Ok(WatchMessage::Event(Err(error))) => {
                if reject_watch_error(handle, format!("watch error: {error}"), options) {
                    return false;
                }
            }
        }
    }
    false
}

fn reject_watch_error<T>(
    handle: &ReloadHandle<T>,
    message: String,
    options: &ReloadOptions,
) -> bool {
    let watcher_stopped = matches!(options.on_error, ReloadFailurePolicy::StopWatcher);
    handle.record_error_message(message.clone());
    handle.emit_event(ReloadEvent::Rejected(ReloadFailure {
        error: message,
        last_good_retained: true,
        watcher_stopped,
    }));
    watcher_stopped
}

fn event_requires_reload(event: &Event, targets: &[WatchTarget]) -> bool {
    if event.need_rescan() {
        return true;
    }
    if matches!(event.kind, EventKind::Access(_)) {
        return false;
    }
    if event.paths.is_empty() {
        return true;
    }
    event
        .paths
        .iter()
        .filter_map(|path| absolutize_event_path(path))
        .any(|path| {
            targets
                .iter()
                .any(|target| target.matches_event_path(&path))
        })
}

#[cfg(test)]
mod tests {
    use super::{
        NativeEvents, WatchMessage, event_requires_reload, prepare_watch_targets, wait_for_reload,
    };
    use crate::{ConfigLoader, ReloadEvent, ReloadFailurePolicy, ReloadHandle, ReloadOptions};
    use notify::event::{AccessKind, ModifyKind};
    use notify::{Event, EventKind};
    use std::sync::mpsc;
    use std::time::Duration;

    #[test]
    fn backend_errors_emit_rejections_and_honor_failure_policy() -> Result<(), crate::ConfigError> {
        for pending_reload in [false, true] {
            for policy in [
                ReloadFailurePolicy::KeepLastGood,
                ReloadFailurePolicy::StopWatcher,
            ] {
                let handle = ReloadHandle::new(|| {
                    ConfigLoader::new(serde_json::json!({"port": 3000})).load()
                })?;
                let events = handle.subscribe();
                let (tx, rx) = mpsc::channel();
                let inbox = NativeEvents {
                    rx,
                    stopped: Default::default(),
                };
                if pending_reload {
                    tx.send(WatchMessage::Event(Ok(Event::new(EventKind::Any))))
                        .unwrap();
                }
                tx.send(WatchMessage::Event(Err(notify::Error::generic(
                    "watch backend failed",
                ))))
                .unwrap();
                tx.send(WatchMessage::Stop).unwrap();
                let options = ReloadOptions {
                    on_error: policy,
                    ..ReloadOptions::default()
                };
                assert!(!wait_for_reload(
                    &handle,
                    &[],
                    &inbox,
                    Duration::from_secs(60),
                    &options,
                ));
                let stopped = matches!(policy, ReloadFailurePolicy::StopWatcher);
                assert!(handle.last_error().is_some());
                assert!(
                    matches!(events.try_recv(), Ok(ReloadEvent::Rejected(failure))
                    if failure.last_good_retained && failure.watcher_stopped == stopped
                    && failure.error.contains("watch backend failed"))
                );
                assert_eq!(handle.config()["port"], 3000);
            }
        }
        Ok(())
    }

    #[test]
    fn an_elapsed_deadline_is_observed_even_with_more_messages_queued() {
        let handle = ReloadHandle::new(|| ConfigLoader::new(serde_json::json!({})).load()).unwrap();
        let (tx, rx) = mpsc::channel();
        let inbox = NativeEvents {
            rx,
            stopped: Default::default(),
        };
        tx.send(WatchMessage::Event(Ok(Event::new(EventKind::Any))))
            .unwrap();
        tx.send(WatchMessage::Event(Ok(Event::new(EventKind::Access(
            AccessKind::Any,
        )))))
        .unwrap();
        tx.send(WatchMessage::Stop).unwrap();
        assert!(wait_for_reload(
            &handle,
            &[],
            &inbox,
            Duration::ZERO,
            &ReloadOptions::default()
        ));
        assert!(!wait_for_reload(
            &handle,
            &[],
            &inbox,
            Duration::ZERO,
            &ReloadOptions::default()
        ));
    }

    #[test]
    fn access_and_unrelated_events_do_not_trigger_reloads() -> Result<(), crate::ConfigError> {
        let directory = tempfile::tempdir().unwrap();
        let path = directory.path().join("config");
        let targets = prepare_watch_targets(std::slice::from_ref(&path))?;
        assert!(!event_requires_reload(
            &Event::new(EventKind::Access(AccessKind::Any)),
            &targets,
        ));
        assert!(!event_requires_reload(
            &Event::new(EventKind::Modify(ModifyKind::Any))
                .add_path(directory.path().join("unrelated")),
            &targets,
        ));
        for event in [
            Event::new(EventKind::Access(AccessKind::Any)).set_flag(notify::event::Flag::Rescan),
            Event::new(EventKind::Any),
            Event::new(EventKind::Modify(ModifyKind::Any)).add_path(path),
            Event::new(EventKind::Remove(notify::event::RemoveKind::Any))
                .add_path(directory.path().to_path_buf()),
        ] {
            assert!(event_requires_reload(&event, &targets));
        }
        Ok(())
    }
}
