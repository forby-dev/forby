use std::{collections::VecDeque, thread};

use super::{Event, Store, connection};

#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug)]
pub struct ServerTarget {
    pub revision: u64,
    pub subscription: usize,
    pub row: usize,
}

// Each check starts a separate Xray. Keep just one running and queue only row IDs.
#[derive(Default)]
pub(super) struct ServerChecks {
    pending: VecDeque<ServerTarget>,
    active: Option<(ServerTarget, thread::JoinHandle<Option<u64>>)>,
}

impl ServerChecks {
    pub(super) fn enqueue(&mut self, target: ServerTarget) {
        if !self.pending.contains(&target)
            && self
                .active
                .as_ref()
                .is_none_or(|(current, _)| *current != target)
        {
            self.pending.push_back(target);
        }
    }

    pub(super) fn running(&self) -> bool {
        self.active.is_some() || !self.pending.is_empty()
    }

    pub(super) fn advance(&mut self, store: &Store, revision: u64) -> Option<Event> {
        if let Some((_, task)) = &self.active {
            if !task.is_finished() {
                return None;
            }
            let (target, task) = self.active.take().unwrap();
            let latency = task.join().ok().flatten();
            if target.revision == revision {
                return Some(Event::ServerChecked { target, latency });
            }
        }
        while let Some(target) = self.pending.pop_front() {
            if target.revision != revision {
                continue;
            }
            let sub = store.subscriptions().get(target.subscription)?;
            let profile = sub.profiles.get(target.row)?.config.clone();
            let pack = sub.geodata.clone();
            let cache = store.directory.join("geo");
            let task = thread::spawn(move || {
                let assets = pack.map(|pack| pack.path(&cache)).transpose().ok()?;
                connection::latency(&profile, assets.as_deref()).ok()
            });
            self.active = Some((target, task));
            break;
        }
        None
    }

    pub(super) fn stop(&mut self) {
        self.pending.clear();
        if let Some((_, task)) = self.active.take() {
            let _ = task.join();
        }
    }
}

impl Drop for ServerChecks {
    fn drop(&mut self) {
        self.stop();
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::profiles;
    use std::{
        fs,
        time::{Duration, Instant},
    };

    #[test]
    fn skips_obsolete_and_duplicate_checks_and_reports_failed_profile() -> anyhow::Result<()> {
        let directory =
            std::env::temp_dir().join(format!("forby-check-{}", profiles::random_token()?));
        let mut store = Store::open_in(directory.clone())?;
        store.save_subscription(serde_json::from_value(serde_json::json!({
            "url": "https://example.invalid/",
            "profiles": [{"name": "Первый", "config": {}}, {"name": "Второй", "config": {}}]
        }))?)?;
        let target = ServerTarget {
            revision: 2,
            subscription: 0,
            row: 1,
        };
        let mut checks = ServerChecks::default();
        checks.enqueue(ServerTarget {
            revision: 1,
            ..target
        });
        checks.enqueue(target);
        checks.enqueue(target);
        assert!(checks.advance(&store, 2).is_none());
        checks.enqueue(target);
        let deadline = Instant::now() + Duration::from_secs(5);
        let event = loop {
            if let Some(event) = checks.advance(&store, 2) {
                break event;
            }
            assert!(Instant::now() < deadline);
            thread::sleep(Duration::from_millis(5));
        };
        assert!(
            matches!(event, Event::ServerChecked {target: checked, latency: None} if checked == target)
        );
        assert!(!checks.running());
        drop(store);
        fs::remove_dir_all(directory)?;
        Ok(())
    }
}
