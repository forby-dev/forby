use super::*;
#[derive(Default)]
pub(super) struct Activity {
    previous: Option<(Instant, [u64; 2])>,
    rates: Option<[u64; 2]>,
}

impl Activity {
    pub(super) fn session_bytes(&self) -> Option<[u64; 2]> {
        self.previous.map(|(_, totals)| totals)
    }

    pub(super) fn bytes_per_second(&self) -> Option<[u64; 2]> {
        self.rates
    }

    pub(super) fn record(&mut self, now: Instant, counts: Option<[u64; 2]>) {
        let previous = self.previous;
        self.rates = None;
        self.previous = counts.map(|value| (now, value));
        let Some(((when, last), current)) = previous.zip(counts) else {
            return;
        };
        let seconds = now.duration_since(when).as_secs_f32();
        if !(0.1..=2.5).contains(&seconds) || current[0] < last[0] || current[1] < last[1] {
            return;
        }
        let delta = [current[0] - last[0], current[1] - last[1]];
        self.rates = Some(delta.map(|bytes| (bytes as f64 / f64::from(seconds)).round() as u64));
    }
}

#[cfg(test)]
mod tests {
    use super::{Activity, Duration, Instant};

    #[test]
    fn rates_use_the_measured_interval_for_each_direction() {
        let mut activity = Activity::default();
        let now = Instant::now();
        activity.record(now, Some([500, 300]));
        assert_eq!(activity.bytes_per_second(), None);
        activity.record(now + Duration::from_millis(1500), Some([3500, 900]));
        assert_eq!(activity.bytes_per_second(), Some([2000, 400]));
        activity.record(now + Duration::from_millis(2500), Some([3500, 900]));
        assert_eq!(activity.bytes_per_second(), Some([0, 0]));
    }

    #[test]
    fn gaps_and_counter_resets_clear_the_meter() {
        for (delay, counts) in [(1, None), (1, Some([0, 1])), (4, Some([9000000, 1]))] {
            let mut activity = Activity::default();
            let now = Instant::now();
            activity.record(now, Some([0, 0]));
            activity.record(now + Duration::from_secs(1), Some([5000000, 1]));
            assert_eq!(activity.session_bytes(), Some([5000000, 1]));
            assert_eq!(activity.bytes_per_second(), Some([5000000, 1]));
            activity.record(now + Duration::from_secs(1 + delay), counts);
            assert_eq!(activity.session_bytes(), counts);
            assert_eq!(activity.bytes_per_second(), None);
        }
    }
}
