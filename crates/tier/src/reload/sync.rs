use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{
    Condvar, Mutex, MutexGuard, PoisonError, RwLock, RwLockReadGuard, RwLockWriteGuard,
};
use std::thread::{self, ThreadId};

pub(super) fn read_lock<T>(lock: &RwLock<T>) -> RwLockReadGuard<'_, T> {
    lock.read().unwrap_or_else(PoisonError::into_inner)
}

pub(super) fn write_lock<T>(lock: &RwLock<T>) -> RwLockWriteGuard<'_, T> {
    lock.write().unwrap_or_else(PoisonError::into_inner)
}

pub(super) fn mutex_lock<T>(lock: &Mutex<T>) -> MutexGuard<'_, T> {
    lock.lock().unwrap_or_else(PoisonError::into_inner)
}

// User callbacks run without holding this mutex. A watcher waiting for the
// previous callback can be cancelled even by that callback itself.
#[derive(Default)]
pub(super) struct ReloadGate {
    owner: Mutex<Option<ThreadId>>,
    ready: Condvar,
}

pub(super) struct ReloadPermit<'a>(&'a ReloadGate);

impl ReloadGate {
    pub(super) fn enter(&self, stopped: Option<&AtomicBool>) -> Option<ReloadPermit<'_>> {
        let current = thread::current().id();
        let mut owner = mutex_lock(&self.owner);
        while !stopped.is_some_and(|flag| flag.load(Ordering::Acquire)) {
            match *owner {
                None => {
                    *owner = Some(current);
                    return Some(ReloadPermit(self));
                }
                Some(id) if id == current => return None,
                Some(_) => {
                    owner = self
                        .ready
                        .wait(owner)
                        .unwrap_or_else(PoisonError::into_inner)
                }
            }
        }
        None
    }

    pub(super) fn cancel(&self, stopped: &AtomicBool) {
        // Synchronize the flag with enter() so a wakeup cannot be missed.
        let _owner = mutex_lock(&self.owner);
        stopped.store(true, Ordering::Release);
        self.ready.notify_all();
    }
}

impl Drop for ReloadPermit<'_> {
    fn drop(&mut self) {
        *mutex_lock(&self.0.owner) = None;
        self.0.ready.notify_one();
    }
}
