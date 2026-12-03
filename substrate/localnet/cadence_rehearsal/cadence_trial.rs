//! Local experiment in pacing consecutive staking heights. No on-chain clock or slot claim.
use std::time::{Duration, Instant};

const PERIOD: Duration = Duration::from_secs(3);

struct Height {
    number: u64,
    due: Instant,
    first_eligible: Option<Instant>,
}

#[derive(Default)]
pub(super) struct Pacer {
    active: Option<Height>,
}

impl Pacer {
    pub(super) fn ready(&mut self, number: u64, now: Instant) -> bool {
        // A request may have read the old ballot before another worker entered the new one.
        if self.active.as_ref().is_some_and(|last| number < last.number) {
            return false;
        }
        if self.active.as_ref().is_none_or(|last| last.number != number) {
            let deadline = self.active.as_ref()
                .filter(|last| last.number.checked_add(1) == Some(number))
                .and_then(|last| last.first_eligible)
                .map(|previous| previous + PERIOD)
                .filter(|deadline| *deadline >= now);
            // A missed window, unseen height, or restart requires a fresh full interval.
            self.active = Some(Height { number, due: deadline.unwrap_or(now + PERIOD), first_eligible: None });
        }
        let active = self.active.as_mut().expect("height initialized above");
        if now < active.due {
            return false;
        }
        // Anchor to the first real observation of eligibility, even when waking late.
        active.first_eligible.get_or_insert(now);
        true
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn starts_cold_and_overlaps_work_between_consecutive_heights() {
        let clock = Instant::now();
        let ms = |delta| clock + Duration::from_millis(delta);
        let mut pacer = Pacer::default();
        assert!(!pacer.ready(33, ms(0)));
        assert!(!pacer.ready(33, ms(2999)));
        assert!(pacer.ready(33, ms(3000)));
        assert!(pacer.ready(33, ms(3300)));
        assert!(!pacer.ready(34, ms(3500)));
        assert!(!pacer.ready(34, ms(5999)));
        assert!(pacer.ready(34, ms(6000)));
    }

    #[test]
    fn late_wakeup_never_borrows_from_the_next_interval() {
        let clock = Instant::now();
        let ms = |delta| clock + Duration::from_millis(delta);
        let mut pacer = Pacer::default();
        assert!(!pacer.ready(33, ms(0)));
        assert!(pacer.ready(33, ms(5000)));
        assert!(!pacer.ready(34, ms(5200)));
        assert!(!pacer.ready(34, ms(7999)));
        assert!(pacer.ready(34, ms(8000)));
        assert!(!pacer.ready(35, ms(30000)));
        assert!(!pacer.ready(35, ms(32999)));
        assert!(pacer.ready(35, ms(33000)));
    }

    #[test]
    fn restart_and_height_gaps_wait_a_full_period_and_stale_requests_cannot_reset_it() {
        let clock = Instant::now();
        let s = |delta| clock + Duration::from_secs(delta);
        let mut pacer = Pacer::default();
        assert!(!pacer.ready(33, s(0)));
        assert!(!pacer.ready(34, s(2))); // never eligible at the previous height
        assert!(!pacer.ready(34, s(4)));
        assert!(pacer.ready(34, s(5)));
        assert!(!pacer.ready(36, s(6))); // missed a complete height
        assert!(!pacer.ready(36, s(8)));
        assert!(pacer.ready(36, s(9)));
        assert!(!pacer.ready(35, s(10))); // stale (earlier) height
        assert!(!pacer.ready(35, s(12)));
        assert!(!pacer.ready(35, s(13)));
        assert!(pacer.ready(36, s(13)));
        let mut restarted = Pacer::default();
        assert!(!restarted.ready(36, s(14)));
        assert!(!restarted.ready(36, s(16)));
        assert!(restarted.ready(36, s(17)));
    }
}
