use std::{
    fs, io,
    path::{Path, PathBuf},
    time::{Duration, Instant},
};

use anyhow::{Context, Result};
use serde::{Deserialize, Serialize};

use crate::profiles;

pub(crate) const SAVE_INTERVAL: Duration = Duration::from_secs(5);

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Deserialize, Serialize)]
pub(crate) struct Counts {
    pub proxied: u64,
    pub blocked: u64,
    pub direct: u64,
}

impl Counts {
    pub fn total(self) -> u64 {
        self.proxied
            .saturating_add(self.blocked)
            .saturating_add(self.direct)
    }

    pub fn add(&mut self, requests: Self) {
        self.proxied = self.proxied.saturating_add(requests.proxied);
        self.blocked = self.blocked.saturating_add(requests.blocked);
        self.direct = self.direct.saturating_add(requests.direct);
    }
}

#[derive(Clone, Copy, Default, PartialEq, Eq, Serialize)]
pub(crate) struct Snapshot {
    pub counts: Counts,
    pub warning: Option<&'static str>,
}

pub(crate) struct Statistics {
    path: PathBuf,
    pub counts: Counts,
    saved: Option<Counts>,
    last_write: Instant,
    pub write_failed: bool,
    published: Snapshot,
}

impl Statistics {
    pub fn open(directory: &Path) -> Self {
        let path = directory.join("statistics.json");
        let saved = match fs::read(&path) {
            Ok(data) => serde_json::from_slice(&data).ok(),
            Err(error) if error.kind() == io::ErrorKind::NotFound => Some(Counts::default()),
            Err(_) => None,
        };
        Self {
            path,
            counts: saved.unwrap_or_default(),
            saved,
            last_write: Instant::now(),
            write_failed: false,
            published: Snapshot::default(),
        }
    }

    // Keep an unreadable history intact until the user explicitly clears it.
    pub fn update(&mut self, flush: bool, warning: Option<&'static str>) -> Option<Snapshot> {
        if self.saved.is_some_and(|saved| saved != self.counts)
            && (flush || self.last_write.elapsed() >= SAVE_INTERVAL)
        {
            self.last_write = Instant::now();
            self.write_failed = profiles::write_json(&self.path, &self.counts).is_err();
            if !self.write_failed {
                self.saved = Some(self.counts);
            }
        }
        let warning = if self.saved.is_none() {
            Some("История недоступна. До сброса видны только запросы с запуска Forby.")
        } else if self.write_failed {
            Some("Не удалось сохранить статистику. Forby повторит попытку.")
        } else {
            warning
        };
        let next = Snapshot {
            counts: self.counts,
            warning,
        };
        if next == self.published {
            return None;
        }
        self.published = next;
        Some(next)
    }

    pub fn reset(&mut self) -> Result<()> {
        if let Err(error) = fs::remove_file(&self.path)
            && error.kind() != io::ErrorKind::NotFound
        {
            return Err(error).context("Не удалось сбросить статистику");
        }
        self.counts = Counts::default();
        self.saved = Some(self.counts);
        self.write_failed = false;
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn saves_only_totals_across_sessions_and_restarts_then_clears() -> Result<()> {
        let directory =
            std::env::temp_dir().join(format!("forby-stats-{}", profiles::random_token()?));
        fs::create_dir(&directory)?;
        let mut stats = Statistics::open(&directory);
        assert!(stats.update(false, None).is_none());
        let first = Counts {
            proxied: 12,
            blocked: 3,
            direct: 4,
        };
        stats.counts.add(first);
        assert_eq!(stats.update(false, None).unwrap().counts.total(), 19);
        stats.last_write -= SAVE_INTERVAL;
        assert!(stats.update(false, None).is_none());
        assert_eq!(
            serde_json::from_slice::<serde_json::Value>(&fs::read(&stats.path)?)?,
            serde_json::json!({"proxied":12,"blocked":3,"direct":4})
        );
        let mut stats = Statistics::open(&directory);
        assert_eq!(stats.update(false, None).unwrap().counts, first);
        stats.counts.add(first);
        stats.update(true, None);
        let mut stats = Statistics::open(&directory);
        assert_eq!(stats.update(false, None).unwrap().counts.total(), 38);
        stats.reset()?;
        assert_eq!(stats.update(false, None).unwrap().counts.total(), 0);
        assert!(!stats.path.exists());
        assert_eq!(Statistics::open(&directory).counts.total(), 0);
        stats.counts.direct += 1;
        stats.update(true, None);
        assert_eq!(Statistics::open(&directory).counts.total(), 1);
        fs::remove_dir_all(directory)?;
        Ok(())
    }

    #[test]
    fn protects_unreadable_history_and_handles_failed_reset() -> Result<()> {
        let directory =
            std::env::temp_dir().join(format!("forby-stats-{}", profiles::random_token()?));
        fs::create_dir(&directory)?;
        let file = directory.join("statistics.json");
        fs::write(&file, "{")?;
        let mut stats = Statistics::open(&directory);
        stats.counts.blocked = 7;
        assert!(stats.update(true, None).unwrap().warning.is_some());
        assert_eq!(fs::read_to_string(&file)?, "{");
        fs::remove_file(&file)?;
        fs::create_dir(&file)?;
        assert!(stats.reset().is_err());
        assert_eq!(stats.counts.blocked, 7);
        fs::remove_dir(file)?;
        stats.reset()?;
        assert!(stats.update(false, None).unwrap().warning.is_none());
        fs::remove_dir(directory)?;
        Ok(())
    }
}
