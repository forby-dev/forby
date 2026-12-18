use std::{collections::HashMap, path::PathBuf, sync::atomic::Ordering, time::Instant};

use serde_json::Value;

use super::{
    ActivePing, PingJob, ServerTarget,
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
    active: Option<ActivePing<ProfileSelection, ProfileSelection>>,
    results: HashMap<ProfileSelection, Option<u64>>,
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
        active.finish(&mut self.results);
        true
    }

    pub(super) fn start(
        &mut self,
        store: &Store,
        revision: u64,
        target: Option<ServerTarget>,
    ) -> bool {
        if self.running() {
            return false;
        }
        let cache = store.directory.join("geo");
        let mut assets = HashMap::new();
        let rows = super::ping_rows(store, target, |index, profile| Target {
            key: store.profile_selection(index, profile),
            config: profile.config.clone(),
            assets: assets
                .entry(index)
                .or_insert_with(|| {
                    store.subscriptions()[index]
                        .geodata
                        .as_ref()
                        .and_then(|pack| pack.path(&cache).ok())
                })
                .clone(),
        });
        if rows.is_empty() {
            return false;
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
            partial: target.is_some(),
        });
        true
    }

    pub(super) fn advance(&mut self, revision: u64) -> Option<PingProgress> {
        ActivePing::advance(
            &mut self.active,
            &mut self.results,
            revision,
            |target, measured| measured.get(target).copied().map(latency_for),
        )
    }

    pub(super) fn latency(&self, selection: &ProfileSelection) -> TcpLatency {
        let results = match &self.active {
            Some(active) => &active.measured,
            None => &self.results,
        };
        results
            .get(selection)
            .copied()
            .map_or(TcpLatency::Unmeasured, latency_for)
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
    fn cancelling_single_ping_preserves_other_results() {
        let (mut ping, send) = ping_with(vec![key("Первый")]);
        ping.active.as_mut().unwrap().partial = true;
        ping.results.insert(key("Второй"), Some(19));
        send.send((0, Some(0))).unwrap();
        assert!(ping.cancel());
        assert_eq!(ping.latency(&key("Первый")), TcpLatency::Measured(0));
        assert_eq!(ping.latency(&key("Второй")), TcpLatency::Measured(19));
    }

    #[test]
    fn cancelling_full_ping_keeps_received_results() {
        let (mut ping, send) = ping_with(vec![key("Первый")]);
        send.send((0, Some(7))).unwrap();
        assert!(ping.cancel());
        assert!(!ping.running());
        assert_eq!(ping.latency(&key("Первый")), TcpLatency::Measured(7));
        assert_eq!(ping.latency(&key("Другой")), TcpLatency::Unmeasured);
    }
}
