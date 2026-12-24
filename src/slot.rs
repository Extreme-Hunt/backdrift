//! What happens to the wallpaper of one monitor when players start, fail and get replaced.
//! Plain logic: the caller starts players and passes in the time.

use std::{
    path::{Path, PathBuf},
    time::{Duration, Instant},
};

/// A wallpaper that runs this long is trusted not to take the app down with it.
const PROVEN_AFTER: Duration = Duration::from_secs(5);
/// After this long without trouble, earlier failures no longer count.
const FORGIVEN_AFTER: Duration = Duration::from_secs(60);
/// A wallpaper that shows nothing for this long will not show anything.
const START_LIMIT: Duration = Duration::from_secs(60);
/// Seconds to wait before each new attempt; the last one repeats.
const RETRY_DELAYS: [u64; 3] = [1, 5, 30];

pub struct Entry<P> {
    pub id: u64,
    pub path: PathBuf,
    pub player: P,
    since: Instant,
}

pub struct Slot<P> {
    pub current: Option<Entry<P>>,
    /// Starting up. Replaces `current` once its first frame is on screen.
    pub pending: Option<Entry<P>>,
    failures: usize,
    /// The wallpaper to try again, and when.
    retry: Option<(Instant, PathBuf)>,
}

#[derive(Debug, PartialEq)]
pub enum Failure {
    /// The player had already been replaced.
    Ignored,
    /// The new wallpaper did not start, so the old one stays.
    KeptCurrent {
        failed: PathBuf,
        current: PathBuf,
    },
    /// Another attempt follows. `first` is false when the user already knows.
    Retrying {
        failed: PathBuf,
        first: bool,
    },
    GaveUp {
        failed: PathBuf,
    },
}

impl<P> Default for Slot<P> {
    fn default() -> Self {
        Self { current: None, pending: None, failures: 0, retry: None }
    }
}

impl<P> Slot<P> {
    pub fn started(&mut self, id: u64, path: PathBuf, player: P, now: Instant) {
        self.pending = Some(Entry { id, path, player, since: now });
        self.retry = None;
    }

    /// The user made a choice, so earlier trouble no longer matters.
    pub fn forgive(&mut self) {
        self.failures = 0;
        self.retry = None;
    }

    pub fn clear(&mut self) {
        *self = Self::default();
    }

    pub fn ready(&mut self, id: u64, now: Instant) -> bool {
        if self.pending.as_ref().is_none_or(|entry| entry.id != id) {
            return false;
        }
        self.current = self.pending.take().map(|entry| Entry { since: now, ..entry });
        true
    }

    /// `permanent`: trying the same file again would fail the same way.
    pub fn failed(&mut self, id: u64, permanent: bool, now: Instant) -> Failure {
        let is = |entry: &Option<Entry<P>>| entry.as_ref().is_some_and(|entry| entry.id == id);
        let failed = if is(&self.pending) {
            let failed = self.pending.take().unwrap().path;
            if let Some(current) = &self.current {
                return Failure::KeptCurrent { failed, current: current.path.clone() };
            }
            failed
        } else if is(&self.current) {
            let failed = self.current.take().unwrap().path;
            if self.pending.is_some() {
                return Failure::Ignored;
            }
            failed
        } else {
            return Failure::Ignored;
        };
        if permanent {
            return Failure::GaveUp { failed };
        }
        let first = self.retry_later(failed.clone(), now);
        Failure::Retrying { failed, first }
    }

    /// Schedules another attempt. Returns true for the first one in a row.
    pub fn retry_later(&mut self, path: PathBuf, now: Instant) -> bool {
        let delay = RETRY_DELAYS[self.failures.min(RETRY_DELAYS.len() - 1)];
        self.retry = Some((now + Duration::from_secs(delay), path));
        self.failures += 1;
        self.failures == 1
    }

    /// True once when it is time for another attempt.
    pub fn take_retry(&mut self, now: Instant) -> bool {
        self.retry.take_if(|(time, _)| *time <= now).is_some()
    }

    /// The player that has been starting for too long, if any.
    pub fn stuck(&self, now: Instant) -> Option<u64> {
        let pending = self.pending.as_ref()?;
        (now.duration_since(pending.since) > START_LIMIT).then_some(pending.id)
    }

    pub fn check_health(&mut self, now: Instant) {
        if self.current.as_ref().is_some_and(|c| now.duration_since(c.since) > FORGIVEN_AFTER) {
            self.failures = 0;
        }
    }

    /// Wallpapers that could still turn out to crash the app.
    pub fn unproven(&self, now: Instant) -> impl Iterator<Item = &Path> {
        let current =
            self.current.iter().filter(move |c| now.duration_since(c.since) < PROVEN_AFTER);
        self.pending.iter().chain(current).map(|entry| entry.path.as_path())
    }

    /// Whether this player is too new to be trusted.
    pub fn is_unproven(&self, id: u64, now: Instant) -> bool {
        let is = |entry: &Entry<P>| entry.id == id;
        self.pending.as_ref().is_some_and(is)
            || self
                .current
                .as_ref()
                .is_some_and(|c| is(c) && now.duration_since(c.since) < PROVEN_AFTER)
    }

    /// Something is starting or about to be tried again, so it needs another look soon.
    pub fn is_busy(&self, now: Instant) -> bool {
        self.retry.is_some() || self.unproven(now).next().is_some()
    }

    pub fn is_empty(&self) -> bool {
        self.current.is_none() && self.pending.is_none()
    }

    /// Also true if `path` is waiting for another attempt.
    pub fn uses(&self, path: &Path) -> bool {
        self.current.iter().chain(&self.pending).any(|entry| entry.path == path)
            || self.retry.as_ref().is_some_and(|(_, waiting)| waiting == path)
    }

    pub fn players(&self) -> impl Iterator<Item = &P> {
        self.current.iter().chain(&self.pending).map(|entry| &entry.player)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn seconds(count: u64) -> Duration {
        Duration::from_secs(count)
    }

    fn running(path: &str, now: Instant) -> Slot<()> {
        let mut slot = Slot::default();
        slot.started(1, path.into(), (), now);
        assert!(slot.ready(1, now));
        slot
    }

    #[test]
    fn old_wallpaper_stays_until_the_new_one_is_ready() {
        let now = Instant::now();
        let mut slot = running("old", now);
        slot.started(2, "new".into(), (), now);
        assert_eq!(slot.current.as_ref().unwrap().id, 1);
        assert!(slot.ready(2, now));
        assert_eq!(slot.current.as_ref().unwrap().id, 2);
        assert!(slot.pending.is_none());
    }

    #[test]
    fn failed_replacement_keeps_the_old_wallpaper() {
        let now = Instant::now();
        let mut slot = running("old", now);
        slot.started(2, "new".into(), (), now);
        let expected = Failure::KeptCurrent { failed: "new".into(), current: "old".into() };
        assert_eq!(slot.failed(2, false, now), expected);
        assert!(!slot.take_retry(now + seconds(100)));
    }

    #[test]
    fn news_from_replaced_players_is_ignored() {
        let now = Instant::now();
        let mut slot = running("old", now);
        slot.started(2, "skipped".into(), (), now);
        slot.started(3, "new".into(), (), now);
        assert!(!slot.ready(2, now));
        assert_eq!(slot.failed(2, false, now), Failure::Ignored);
        assert!(slot.ready(3, now));
        assert_eq!(slot.failed(1, false, now), Failure::Ignored);
    }

    #[test]
    fn failed_start_is_retried_with_growing_delays() {
        let mut now = Instant::now();
        let mut slot = Slot::default();
        for (attempt, delay) in [1, 5, 30, 30].into_iter().enumerate() {
            slot.started(attempt as u64, "usb".into(), (), now);
            let failure = slot.failed(attempt as u64, false, now);
            assert_eq!(failure, Failure::Retrying { failed: "usb".into(), first: attempt == 0 });
            assert!(!slot.take_retry(now + seconds(delay) - Duration::from_millis(1)));
            now += seconds(delay);
            assert!(slot.take_retry(now));
            assert!(!slot.take_retry(now), "only once");
        }
    }

    #[test]
    fn wallpaper_that_breaks_while_running_is_retried() {
        let now = Instant::now();
        let mut slot = running("a", now);
        assert_eq!(
            slot.failed(1, false, now),
            Failure::Retrying { failed: "a".into(), first: true }
        );
        assert!(slot.current.is_none());
        assert!(slot.take_retry(now + seconds(1)));
    }

    #[test]
    fn broken_file_is_not_retried() {
        let now = Instant::now();
        let mut slot = running("a", now);
        assert_eq!(slot.failed(1, true, now), Failure::GaveUp { failed: "a".into() });
        assert!(!slot.take_retry(now + seconds(100)));
    }

    #[test]
    fn failures_are_forgiven_after_a_healthy_minute() {
        let now = Instant::now();
        let mut slot = running("a", now);
        slot.failed(1, false, now);
        slot.started(2, "a".into(), (), now);
        slot.ready(2, now);
        slot.check_health(now + seconds(30));
        assert_eq!(slot.failures, 1);
        slot.check_health(now + seconds(61));
        assert_eq!(slot.failures, 0);
    }

    #[test]
    fn endless_start_is_noticed() {
        let now = Instant::now();
        let mut slot = Slot::default();
        slot.started(7, "a".into(), (), now);
        assert_eq!(slot.stuck(now + seconds(59)), None);
        assert_eq!(slot.stuck(now + seconds(61)), Some(7));
    }

    #[test]
    fn wallpapers_are_unproven_until_they_ran_for_a_while() {
        let now = Instant::now();
        let mut slot = running("old", now);
        slot.started(2, "new".into(), (), now);
        assert_eq!(slot.unproven(now).count(), 2);
        assert!(slot.is_unproven(1, now) && slot.is_unproven(2, now));
        assert!(!slot.is_unproven(1, now + seconds(6)) && slot.is_unproven(2, now + seconds(6)));
        let later: Vec<_> = slot.unproven(now + seconds(6)).collect();
        assert_eq!(later, [Path::new("new")]);
    }

    #[test]
    fn wallpaper_waiting_for_a_retry_is_still_in_use() {
        let now = Instant::now();
        let mut slot = Slot::default();
        slot.started(1, "usb".into(), (), now);
        slot.failed(1, false, now);
        assert!(slot.is_empty() && slot.uses(Path::new("usb")));
    }
}
