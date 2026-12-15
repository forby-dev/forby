use std::{
    collections::{HashMap, VecDeque},
    path::PathBuf,
    sync::atomic::Ordering,
    time::{Duration, Instant},
};

use serde_json::Value;

use super::{
    PingJob, ServerTarget,
    tcp_ping::{PingProgress, TcpLatency},
};
use crate::{
    connection,
    profiles::{ProfileSelection, Store},
};

// Each probe starts a separate Xray, so only a couple of servers are measured at once.
const WORKERS: usize = 2;

#[derive(Default)]
pub(super) struct RealPing {
    active: Option<ActivePing>,
    results: HashMap<ProfileSelection, Option<u64>>,
}

struct ActivePing {
    revision: u64,
    keys: Vec<ProfileSelection>,
    rows: VecDeque<(usize, usize, ProfileSelection)>,
    job: PingJob,
    measured: HashMap<ProfileSelection, Option<u64>>,
    reveal_at: Instant,
    partial: bool,
}

struct Target {
    key: ProfileSelection,
    config: Value,
    assets: Option<PathBuf>,
}

impl RealPing {
    pub(super) fn running(&self) -> bool {
        self.active.is_some()
    }

    pub(super) fn cancel(&mut self) -> bool {
        let Some(active) = self.active.take() else {
            return false;
        };
        let mut measured = active.measured;
        for (index, latency) in active.job.results.try_iter() {
            if let Some(key) = active.keys.get(index) {
                measured.insert(key.clone(), latency);
            }
        }
        if active.partial {
            self.results.extend(measured);
        } else {
            self.results = measured;
        }
        true
    }

    pub(super) fn start(&mut self, store: &Store, revision: u64) -> bool {
        if self.running() {
            return false;
        }
        let cache = store.directory.join("geo");
        let mut rows = Vec::new();
        for (subscription, stored) in store.subscriptions().iter().enumerate() {
            let assets = stored
                .geodata
                .as_ref()
                .and_then(|pack| pack.path(&cache).ok());
            rows.extend(stored.profiles.iter().enumerate().map(|(row, profile)| {
                (
                    subscription,
                    row,
                    Target {
                        key: store.profile_selection(subscription, profile),
                        config: profile.config.clone(),
                        assets: assets.clone(),
                    },
                )
            }));
        }
        if rows.is_empty() {
            return false;
        }
        if let Some((selected, _)) = store.selected_position() {
            rows.sort_by_key(|(subscription, _, _)| *subscription != selected);
        }
        let keys: Vec<_> = rows
            .iter()
            .map(|(_, _, target)| target.key.clone())
            .collect();
        let order = rows
            .iter()
            .map(|(subscription, row, target)| (*subscription, *row, target.key.clone()))
            .collect();
        let targets: Vec<_> = rows.into_iter().map(|(_, _, target)| target).collect();
        let job = PingJob::start(targets, WORKERS, move |target: &Target, cancel| {
            if cancel.load(Ordering::Relaxed) {
                return None;
            }
            connection::latency(&target.config, target.assets.as_deref()).ok()
        });
        self.active = Some(ActivePing {
            revision,
            keys,
            rows: order,
            job,
            measured: HashMap::new(),
            reveal_at: Instant::now(),
            partial: false,
        });
        true
    }

    pub(super) fn start_target(
        &mut self,
        store: &Store,
        revision: u64,
        target: ServerTarget,
    ) -> bool {
        if self.running() {
            return false;
        }
        let Some(profile) = store
            .subscriptions()
            .get(target.subscription)
            .and_then(|sub| sub.profiles.get(target.row))
        else {
            return false;
        };
        let cache = store.directory.join("geo");
        let assets = store
            .subscriptions()
            .get(target.subscription)
            .and_then(|sub| sub.geodata.as_ref())
            .and_then(|pack| pack.path(&cache).ok());
        let key = store.profile_selection(target.subscription, profile);
        let job = PingJob::start(
            vec![Target {
                key: key.clone(),
                config: profile.config.clone(),
                assets,
            }],
            1,
            move |target: &Target, cancel| {
                if cancel.load(Ordering::Relaxed) {
                    return None;
                }
                connection::latency(&target.config, target.assets.as_deref()).ok()
            },
        );
        self.active = Some(ActivePing {
            revision,
            keys: vec![key],
            rows: VecDeque::from([(target.subscription, target.row, store.profile_selection(
                target.subscription,
                profile,
            ))]),
            job,
            measured: HashMap::new(),
            reveal_at: Instant::now(),
            partial: true,
        });
        true
    }

    pub(super) fn advance(&mut self, revision: u64) -> Option<PingProgress> {
        const REVEAL_INTERVAL: Duration = Duration::from_millis(20);

        let active = self.active.as_mut()?;
        let just_finished = active.job.take_result().is_some();
        for (index, latency) in active.job.results.try_iter() {
            if let Some(key) = active.keys.get(index) {
                active.measured.insert(key.clone(), latency);
            }
        }
        if just_finished {
            for key in &active.keys {
                active.measured.entry(key.clone()).or_insert(None);
            }
        }
        if revision != active.revision {
            active.rows.clear();
        }
        let now = Instant::now();
        if now >= active.reveal_at
            && active
                .rows
                .front()
                .is_some_and(|(_, _, key)| active.measured.contains_key(key))
            && let Some((subscription, row, key)) = active.rows.pop_front()
            && let Some(&latency) = active.measured.get(&key)
        {
            active.reveal_at = now + REVEAL_INTERVAL;
            return Some(PingProgress::Row {
                subscription,
                row,
                latency: latency_for(latency),
            });
        }
        if active.rows.is_empty()
            && active.job.thread.is_none()
            && let Some(active) = self.active.take()
        {
            if active.partial {
                self.results.extend(active.measured);
            } else {
                self.results = active.measured;
            }
            return Some(PingProgress::Finished);
        }
        None
    }

    pub(super) fn latency(&self, selection: &ProfileSelection) -> TcpLatency {
        let results = match &self.active {
            Some(active) => &active.measured,
            None => &self.results,
        };
        match results.get(selection) {
            Some(Some(ms)) => TcpLatency::Measured(*ms),
            Some(None) => TcpLatency::Unreachable,
            None => TcpLatency::Unmeasured,
        }
    }
}

fn latency_for(latency: Option<u64>) -> TcpLatency {
    match latency {
        Some(ms) => TcpLatency::Measured(ms),
        None => TcpLatency::Unreachable,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn key(name: &str) -> ProfileSelection {
        let profile = crate::profiles::Profile {
            name: name.into(),
            config: serde_json::json!({}),
        };
        ProfileSelection::new("https://example.test/", &profile)
    }

    fn ping_with(
        keys: Vec<ProfileSelection>,
    ) -> (RealPing, std::sync::mpsc::Sender<(usize, Option<u64>)>) {
        let (send, results) = std::sync::mpsc::channel();
        let rows = keys
            .iter()
            .enumerate()
            .map(|(row, key)| (0, row, key.clone()))
            .collect();
        let ping = RealPing {
            active: Some(ActivePing {
                revision: 1,
                keys,
                rows,
                job: PingJob {
                    cancel: Default::default(),
                    thread: None,
                    results,
                },
                measured: HashMap::new(),
                reveal_at: Instant::now(),
                partial: false,
            }),
            ..RealPing::default()
        };
        (ping, send)
    }

    #[test]
    fn results_are_keyed_by_profile_and_revealed_in_row_order() {
        let (mut ping, send) = ping_with(vec![key("Первый"), key("Второй")]);
        send.send((1, None)).unwrap();
        assert!(ping.advance(1).is_none());
        send.send((0, Some(42))).unwrap();
        ping.active.as_mut().unwrap().reveal_at = Instant::now();
        assert!(matches!(
            ping.advance(1),
            Some(PingProgress::Row {
                row: 0,
                latency: TcpLatency::Measured(42),
                ..
            })
        ));
        assert_eq!(ping.latency(&key("Первый")), TcpLatency::Measured(42));
        assert_eq!(ping.latency(&key("Второй")), TcpLatency::Unreachable);
        ping.active.as_mut().unwrap().reveal_at = Instant::now();
        assert!(matches!(
            ping.advance(1),
            Some(PingProgress::Row {
                row: 1,
                latency: TcpLatency::Unreachable,
                ..
            })
        ));
        assert!(matches!(ping.advance(1), Some(PingProgress::Finished)));
        assert_eq!(ping.latency(&key("Первый")), TcpLatency::Measured(42));
        assert_eq!(ping.latency(&key("Второй")), TcpLatency::Unreachable);
        assert_eq!(ping.latency(&key("Третий")), TcpLatency::Unmeasured);
    }

    #[test]
    fn zero_latency_is_reported_as_unmeasured_for_unknown_profiles() {
        let (mut ping, send) = ping_with(vec![key("Первый")]);
        send.send((0, Some(7))).unwrap();
        assert!(ping.cancel());
        assert!(!ping.running());
        assert_eq!(ping.latency(&key("Первый")), TcpLatency::Measured(7));
        assert_eq!(ping.latency(&key("Другой")), TcpLatency::Unmeasured);
    }
}
