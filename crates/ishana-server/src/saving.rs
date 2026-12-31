//! Whether changes reach the disk. The saver reports it, the engine refuses
//! writes when they do not, and `/health` tells everyone who asks.

use std::sync::atomic::{AtomicU8, Ordering};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError, Weak};
use std::time::{Duration, Instant};

use tokio::time;
use tracing::warn;

/// Why no changes are accepted at the moment.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[repr(u8)]
pub(crate) enum Problem {
    /// The last save failed, for example because the disk is full.
    Failing = 1,
    /// A save takes so long that too much could be lost in a crash.
    Behind = 2,
}

impl Problem {
    pub fn message(self) -> &'static str {
        match self {
            Self::Failing => "the server cannot save at the moment, so it accepts no changes",
            Self::Behind => "saving is too far behind, so the server accepts no changes for now",
        }
    }
}

/// Without a saver, there is never a problem.
#[derive(Default)]
pub(crate) struct Saving {
    /// The engine reads this for every write, so it has no lock. It only
    /// changes while `started` is locked.
    problem: AtomicU8,
    /// When the save that is running now began.
    started: Mutex<Option<Instant>>,
}

impl Saving {
    pub fn problem(&self) -> Option<Problem> {
        // Nothing else has to be in step with this.
        match self.problem.load(Ordering::Relaxed) {
            0 => None,
            1 => Some(Problem::Failing),
            _ => Some(Problem::Behind),
        }
    }

    fn started(&self) -> MutexGuard<'_, Option<Instant>> {
        self.started.lock().unwrap_or_else(PoisonError::into_inner)
    }

    pub fn begin(&self) {
        *self.started() = Some(Instant::now());
    }

    pub fn end(&self, saved: bool) {
        let mut started = self.started();
        *started = None;
        let problem = if saved { 0 } else { Problem::Failing as u8 };
        self.problem.store(problem, Ordering::Relaxed);
    }

    /// Notices a save that has taken longer than `limit`. Returns true the first
    /// time.
    fn check(&self, limit: Duration) -> bool {
        let started = self.started();
        let late = started.is_some_and(|started| started.elapsed() > limit);
        let new = late && self.problem().is_none();
        if new {
            self.problem.store(Problem::Behind as u8, Ordering::Relaxed);
        }
        new
    }
}

/// Checks regularly, because a saver that waits for the disk cannot do it.
/// Ends with the server.
pub(crate) async fn watch(saving: Weak<Saving>, limit: Duration) {
    let pause = (limit / 10).min(Duration::from_secs(1));
    while let Some(saving) = saving.upgrade() {
        if saving.check(limit) {
            warn!("the disk is too slow, so writes are refused until it has caught up");
        }
        drop::<Arc<_>>(saving);
        time::sleep(pause).await;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_slow_save_is_a_problem_until_it_ends() {
        let saving = Saving::default();
        let (none, long) = (Duration::ZERO, Duration::from_secs(60));
        assert!(!saving.check(none));
        saving.begin();
        assert!(!saving.check(long));
        assert_eq!(saving.problem(), None);
        std::thread::sleep(Duration::from_millis(1));
        assert!(saving.check(none));
        assert!(!saving.check(none));
        assert_eq!(saving.problem(), Some(Problem::Behind));
        saving.end(true);
        assert_eq!(saving.problem(), None);
    }

    #[test]
    fn a_failed_save_is_a_problem_until_one_works() {
        let saving = Saving::default();
        saving.begin();
        saving.end(false);
        saving.begin();
        std::thread::sleep(Duration::from_millis(1));
        assert!(!saving.check(Duration::ZERO));
        assert_eq!(saving.problem(), Some(Problem::Failing));
        saving.end(true);
        assert_eq!(saving.problem(), None);
    }
}
