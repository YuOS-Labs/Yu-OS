//! Priority-aware inference scheduler.
//!
//! Ensures voice (`Realtime`) and user chat (`Interactive`) jump ahead of
//! bulk semantic indexing (`Background`) on shared unified-memory hardware.

use std::cmp::Ordering;
use std::collections::BinaryHeap;
use std::sync::atomic::{AtomicBool, Ordering as AtomicOrdering};
use std::sync::{Arc, Mutex};

use tokio::sync::Notify;

use super::adapter::Priority;

struct Waiter {
    priority: Priority,
    seq: u64,
    cancelled: Arc<AtomicBool>,
    notify: Arc<Notify>,
}

impl PartialEq for Waiter {
    fn eq(&self, other: &Self) -> bool {
        self.priority == other.priority && self.seq == other.seq
    }
}

impl Eq for Waiter {}

impl PartialOrd for Waiter {
    fn partial_cmp(&self, other: &Self) -> Option<Ordering> {
        Some(self.cmp(other))
    }
}

impl Ord for Waiter {
    fn cmp(&self, other: &Self) -> Ordering {
        // BinaryHeap pops the largest element; lower Priority enum value and
        // earlier seq must sort higher.
        other
            .priority
            .cmp(&self.priority)
            .then_with(|| other.seq.cmp(&self.seq))
    }
}

struct SchedulerState {
    active: usize,
    active_foreground: usize,
    max_concurrent: usize,
    next_seq: u64,
    waiters: BinaryHeap<Waiter>,
}

impl SchedulerState {
    fn prune_cancelled(&mut self) {
        while self
            .waiters
            .peek()
            .is_some_and(|top| top.cancelled.load(AtomicOrdering::Acquire))
        {
            self.waiters.pop();
        }
    }

    fn wake_next(&mut self) -> Option<Arc<Notify>> {
        self.prune_cancelled();
        if self.active >= self.max_concurrent {
            return None;
        }
        let can_wake = self.waiters.peek().is_some_and(|top| {
            top.priority != Priority::Background || self.active_foreground == 0
        });
        if can_wake {
            self.waiters.pop().map(|w| w.notify)
        } else {
            None
        }
    }
}

struct WaitGuard {
    state: Arc<Mutex<SchedulerState>>,
    cancelled: Arc<AtomicBool>,
    armed: bool,
}

impl Drop for WaitGuard {
    fn drop(&mut self) {
        if !self.armed {
            return;
        }
        self.cancelled.store(true, AtomicOrdering::Release);
        let next = self
            .state
            .lock()
            .expect("scheduler lock poisoned")
            .wake_next();
        if let Some(notify) = next {
            notify.notify_one();
        }
    }
}

pub struct PriorityScheduler {
    state: Arc<Mutex<SchedulerState>>,
}

pub struct SchedulePermit {
    state: Arc<Mutex<SchedulerState>>,
    foreground: bool,
}

impl PriorityScheduler {
    pub fn new(max_concurrent: usize) -> Self {
        Self {
            state: Arc::new(Mutex::new(SchedulerState {
                active: 0,
                active_foreground: 0,
                max_concurrent: max_concurrent.max(1),
                next_seq: 0,
                waiters: BinaryHeap::new(),
            })),
        }
    }

    pub async fn acquire(&self, priority: Priority) -> SchedulePermit {
        let foreground = priority != Priority::Background;
        loop {
            let wait = {
                let mut st = self.state.lock().expect("scheduler lock poisoned");
                st.prune_cancelled();
                let has_higher_waiter = st
                    .waiters
                    .peek()
                    .is_some_and(|top| top.priority < priority);
                let blocked_by_foreground = !foreground && st.active_foreground > 0;
                if st.active < st.max_concurrent && !has_higher_waiter && !blocked_by_foreground {
                    st.active += 1;
                    if foreground {
                        st.active_foreground += 1;
                    }
                    return SchedulePermit {
                        state: self.state.clone(),
                        foreground,
                    };
                }
                let seq = st.next_seq;
                st.next_seq += 1;
                let cancelled = Arc::new(AtomicBool::new(false));
                let notify = Arc::new(Notify::new());
                st.waiters.push(Waiter {
                    priority,
                    seq,
                    cancelled: cancelled.clone(),
                    notify: notify.clone(),
                });
                (cancelled, notify)
            };

            let mut guard = WaitGuard {
                state: self.state.clone(),
                cancelled: wait.0,
                armed: true,
            };
            wait.1.notified().await;
            guard.armed = false;
        }
    }

    pub fn queued_count(&self) -> usize {
        let mut st = self.state.lock().expect("scheduler lock poisoned");
        st.prune_cancelled();
        st.waiters.len()
    }

    pub fn active_count(&self) -> usize {
        self.state.lock().expect("scheduler lock poisoned").active
    }
}

impl Drop for SchedulePermit {
    fn drop(&mut self) {
        let next = {
            let mut st = self.state.lock().expect("scheduler lock poisoned");
            st.active = st.active.saturating_sub(1);
            if self.foreground {
                st.active_foreground = st.active_foreground.saturating_sub(1);
            }
            st.wake_next()
        };
        if let Some(notify) = next {
            notify.notify_one();
        }
    }
}
