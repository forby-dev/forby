use std::{
    collections::{HashMap, HashSet, VecDeque},
    net::{SocketAddr, TcpStream, ToSocketAddrs},
    sync::atomic::{AtomicBool, Ordering},
    thread,
    time::{Duration, Instant},
};

use serde_json::Value;

use super::{PingJob, ServerTarget};
use crate::{platform::TcpRoute, profiles::Store};

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum TcpLatency {
    Unmeasured,
    Unsupported,
    Unreachable,
    Measured(u64),
}

#[derive(Default)]
pub(super) struct TcpPing {
    active: Option<ActivePing>,
    results: HashMap<Endpoint, Option<u64>>,
    route: Option<TcpRoute>,
}

struct ActivePing {
    revision: u64,
    endpoints: Vec<Endpoint>,
    rows: VecDeque<(usize, usize, Vec<Endpoint>)>,
    job: PingJob,
    measured: HashMap<Endpoint, Option<u64>>,
    reveal_at: Instant,
    partial: bool,
}

pub(super) enum PingProgress {
    Row {
        subscription: usize,
        row: usize,
        latency: TcpLatency,
    },
    Finished,
}

impl TcpPing {
    pub(super) fn running(&self) -> bool {
        self.active.is_some()
    }

    pub(super) fn cancel(&mut self) -> bool {
        let Some(active) = self.active.take() else {
            return false;
        };
        let mut measured = active.measured;
        for (index, latency) in active.job.results.try_iter() {
            measured.insert(active.endpoints[index].clone(), latency);
        }
        if active.partial {
            self.results.extend(measured);
        } else {
            self.results = measured;
        }
        true
    }

    pub(super) fn cancel_on_route_change(&mut self, route: Option<TcpRoute>) -> bool {
        self.route != route && self.active.take().is_some()
    }

    pub(super) fn start(&mut self, store: &Store, revision: u64, route: Option<TcpRoute>) -> bool {
        if self.running() {
            return false;
        }
        let mut rows = Vec::new();
        for (subscription, stored) in store.subscriptions().iter().enumerate() {
            rows.extend(
                stored
                    .profiles
                    .iter()
                    .enumerate()
                    .map(|(row, profile)| (subscription, row, endpoints(&profile.config))),
            );
        }
        if let Some((selected, _)) = store.selected_position() {
            rows.sort_by_key(|(subscription, _, _)| *subscription != selected);
        }
        let mut seen = HashSet::new();
        let endpoints: Vec<_> = rows
            .iter()
            .flat_map(|(_, _, targets)| targets.iter().cloned())
            .filter(|target| seen.insert(target.clone()))
            .collect();
        if endpoints.is_empty() {
            return false;
        }
        let job = PingJob::start(endpoints.clone(), 4, move |endpoint, cancel| {
            endpoint.measure(route, cancel)
        });
        self.route = route;
        self.active = Some(ActivePing {
            revision,
            endpoints,
            rows: rows.into(),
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
        route: Option<TcpRoute>,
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
        let profile_endpoints = endpoints(&profile.config);
        if profile_endpoints.is_empty() {
            return false;
        }
        let mut seen = HashSet::new();
        let measured: Vec<_> = profile_endpoints
            .iter()
            .filter(|endpoint| seen.insert((*endpoint).clone()))
            .cloned()
            .collect();
        let job = PingJob::start(measured.clone(), 1, move |endpoint, cancel| {
            endpoint.measure(route, cancel)
        });
        self.route = route;
        self.active = Some(ActivePing {
            revision,
            endpoints: measured,
            rows: VecDeque::from([(target.subscription, target.row, profile_endpoints)]),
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
            active
                .measured
                .insert(active.endpoints[index].clone(), latency);
        }
        if just_finished {
            for endpoint in &active.endpoints {
                active.measured.entry(endpoint.clone()).or_insert(None);
            }
        }
        if revision != active.revision {
            active.rows.clear();
        }
        let now = Instant::now();
        if now >= active.reveal_at
            && active.rows.front().is_some_and(|(_, _, endpoints)| {
                endpoints
                    .iter()
                    .all(|endpoint| active.measured.contains_key(endpoint))
            })
            && let Some((subscription, row, endpoints)) = active.rows.pop_front()
        {
            active.reveal_at = now + REVEAL_INTERVAL;
            return Some(PingProgress::Row {
                subscription,
                row,
                latency: latency_for(&endpoints, &active.measured),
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

    pub(super) fn latency(&self, profile: &Value) -> TcpLatency {
        let results = match &self.active {
            Some(active) => &active.measured,
            None => &self.results,
        };
        latency_for(&endpoints(profile), results)
    }
}

fn latency_for(endpoints: &[Endpoint], results: &HashMap<Endpoint, Option<u64>>) -> TcpLatency {
    if endpoints.is_empty() {
        return TcpLatency::Unsupported;
    }
    let fastest = endpoints
        .iter()
        .filter_map(|endpoint| results.get(endpoint).copied().flatten())
        .min();
    match fastest {
        Some(ms) => TcpLatency::Measured(ms),
        None if endpoints
            .iter()
            .all(|endpoint| results.contains_key(endpoint)) =>
        {
            TcpLatency::Unreachable
        }
        None => TcpLatency::Unmeasured,
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Hash)]
struct Endpoint {
    host: String,
    port: u16,
}

impl Endpoint {
    fn measure(&self, route: Option<TcpRoute>, cancel: &AtomicBool) -> Option<u64> {
        const TIMEOUT: Duration = Duration::from_secs(3);
        const ADDRESS_TIMEOUT: Duration = Duration::from_secs(1);
        const SAMPLE_GAP: Duration = Duration::from_millis(25);

        let mut addresses = (self.host.as_str(), self.port)
            .to_socket_addrs()
            .ok()?
            .peekable();
        let deadline = Instant::now() + TIMEOUT;
        while let Some(address) = addresses.next() {
            if cancel.load(Ordering::Relaxed) {
                return None;
            }
            let limit = if addresses.peek().is_some() {
                ADDRESS_TIMEOUT
            } else {
                TIMEOUT
            };
            let Some(first) = connect_sample(address, deadline, limit, route) else {
                continue;
            };
            let mut samples = Vec::with_capacity(3);
            samples.push(first);
            for _ in 1..3 {
                if Instant::now() + SAMPLE_GAP >= deadline {
                    break;
                }
                thread::sleep(SAMPLE_GAP);
                if cancel.load(Ordering::Relaxed) {
                    return None;
                }
                if let Some(sample) = connect_sample(address, deadline, ADDRESS_TIMEOUT, route) {
                    samples.push(sample);
                }
            }
            return typical_latency(&mut samples);
        }
        None
    }
}

fn connect_sample(
    address: SocketAddr,
    deadline: Instant,
    limit: Duration,
    route: Option<TcpRoute>,
) -> Option<Duration> {
    let start = Instant::now();
    let timeout = deadline.checked_duration_since(start)?.min(limit);
    if let Some(route) = route {
        route.connect(address, timeout).ok()?;
    } else {
        TcpStream::connect_timeout(&address, timeout).ok()?;
    }
    Some(start.elapsed())
}

fn typical_latency(samples: &mut [Duration]) -> Option<u64> {
    samples.sort_unstable();
    let sample = samples.get(samples.len().saturating_sub(1) / 2)?;
    let milliseconds = (sample.as_micros() + 500) / 1_000;
    Some(u64::try_from(milliseconds).ok()?.max(1))
}

fn endpoints(profile: &Value) -> Vec<Endpoint> {
    let outbound = &profile["outbounds"][0];
    let settings = &outbound["settings"];
    let list = match outbound["protocol"].as_str() {
        Some("vless" | "vmess") => "vnext",
        Some("trojan" | "shadowsocks" | "socks" | "http") => "servers",
        _ => return Vec::new(),
    };
    let stream = &outbound["streamSettings"];
    let transport = stream["method"]
        .as_str()
        .or(stream["network"].as_str())
        .unwrap_or_default()
        .to_ascii_lowercase();
    let http3 = matches!(transport.as_str(), "xhttp" | "splithttp" | "xdrive")
        && stream["security"]
            .as_str()
            .is_some_and(|value| value.eq_ignore_ascii_case("tls"))
        && stream["tlsSettings"]["alpn"]
            .as_array()
            .is_some_and(|alpn| alpn.len() == 1 && alpn[0] == "h3");
    if matches!(
        transport.as_str(),
        "kcp" | "mkcp" | "quic" | "hysteria" | "masque"
    ) || http3
    {
        return Vec::new();
    }

    let target = |server: &Value| {
        let host = stream["address"]
            .as_str()
            .or_else(|| server["address"].as_str())?;
        let host = host.trim().trim_start_matches('[').trim_end_matches(']');
        if host.is_empty() || host.starts_with('/') || host.starts_with('@') {
            return None;
        }
        let port = [&stream["port"], &server["port"]]
            .into_iter()
            .find_map(|value| {
                let number = value.as_u64().or_else(|| value.as_str()?.parse().ok())?;
                u16::try_from(number).ok().filter(|&port| port != 0)
            })?;
        Some(Endpoint {
            host: host.to_ascii_lowercase(),
            port,
        })
    };
    if settings["address"].is_string() {
        target(settings).into_iter().collect()
    } else {
        settings[list]
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(target)
            .collect()
    }
}

#[cfg(test)]
mod tests {
    use std::{io::Read, net::TcpListener};

    use serde_json::json;

    use super::*;

    #[test]
    fn reads_legacy_and_compact_tcp_targets_and_skips_udp_outbounds() {
        let mut profile = json!({"outbounds": [{"protocol": "vless", "settings": {
            "vnext": [{"address": "Example.test", "port": 443}, {"address": "[::1]", "port": 8443}]
        }}]});
        assert_eq!(
            endpoints(&profile),
            [
                Endpoint {
                    host: "example.test".into(),
                    port: 443
                },
                Endpoint {
                    host: "::1".into(),
                    port: 8443
                },
            ]
        );
        profile["outbounds"][0]["settings"]["address"] = json!("localhost");
        profile["outbounds"][0]["settings"]["port"] = json!(443);
        profile["outbounds"][0]["streamSettings"] = json!({"network": "ws", "port": 444});
        assert_eq!(
            endpoints(&profile),
            [Endpoint {
                host: "localhost".into(),
                port: 444
            }]
        );
        profile["outbounds"][0]["streamSettings"]["method"] = json!("mkcp");
        assert!(endpoints(&profile).is_empty());
    }

    #[test]
    fn measures_tcp_connection_without_sending_data() -> std::io::Result<()> {
        let listener = TcpListener::bind("127.0.0.1:0")?;
        let endpoint = Endpoint {
            host: "127.0.0.1".into(),
            port: listener.local_addr()?.port(),
        };
        assert!(
            endpoint
                .measure(None, &AtomicBool::new(false))
                .is_some_and(|ms| ms > 0)
        );
        listener.set_nonblocking(true)?;
        for _ in 0..3 {
            let (mut client, _) = listener.accept()?;
            client.set_read_timeout(Some(Duration::from_secs(1)))?;
            assert_eq!(client.read(&mut [0])?, 0);
        }
        Ok(())
    }

    #[test]
    fn a_single_slow_sample_does_not_inflate_the_displayed_latency() {
        let mut samples = [215, 18, 19].map(Duration::from_millis);
        assert_eq!(typical_latency(&mut samples), Some(19));
        assert_eq!(typical_latency(&mut [samples[0], samples[2]]), Some(18));
    }

    #[test]
    fn cancellation_keeps_completed_results_and_discards_late_samples() {
        let targets = ["first.test", "second.test"].map(|host| Endpoint {
            host: host.into(),
            port: 443,
        });
        let (send, results) = std::sync::mpsc::channel();
        let job = PingJob {
            cancel: Default::default(),
            thread: None,
            results,
        };
        let cancelled = job.cancel.clone();
        let mut ping = TcpPing {
            active: Some(ActivePing {
                revision: 1,
                endpoints: targets.to_vec(),
                rows: VecDeque::new(),
                job,
                measured: HashMap::new(),
                reveal_at: Instant::now(),
                partial: false,
            }),
            ..TcpPing::default()
        };
        send.send((0, Some(21))).unwrap();
        assert!(ping.cancel());
        assert!(cancelled.load(Ordering::Relaxed));
        assert!(!ping.running());
        assert!(send.send((1, Some(60))).is_err());
        assert_eq!(
            latency_for(&targets[..1], &ping.results),
            TcpLatency::Measured(21)
        );
        assert_eq!(
            latency_for(&targets[1..], &ping.results),
            TcpLatency::Unmeasured
        );
        assert!(!ping.cancel());
    }

    #[test]
    fn results_are_revealed_in_row_order_even_if_later_probes_finish_first() {
        let first = Endpoint {
            host: "first.test".into(),
            port: 443,
        };
        let second = Endpoint {
            host: "second.test".into(),
            port: 443,
        };
        let (send, results) = std::sync::mpsc::channel();
        let mut ping = TcpPing {
            active: Some(ActivePing {
                revision: 1,
                endpoints: vec![first.clone(), second.clone()],
                rows: VecDeque::from([(0, 0, vec![first]), (0, 1, vec![second])]),
                job: PingJob {
                    cancel: Default::default(),
                    thread: None,
                    results,
                },
                measured: HashMap::new(),
                reveal_at: Instant::now(),
                partial: false,
            }),
            ..TcpPing::default()
        };
        send.send((1, Some(12))).unwrap();
        assert!(ping.advance(1).is_none());
        send.send((0, Some(20))).unwrap();
        let before_reveal = Instant::now();
        assert!(matches!(
            ping.advance(1),
            Some(PingProgress::Row {
                row: 0,
                latency: TcpLatency::Measured(20),
                ..
            })
        ));
        let first_profile = json!({"outbounds": [{"protocol": "vless", "settings": {
            "vnext": [{"address": "first.test", "port": 443}]
        }}]});
        assert_eq!(ping.latency(&first_profile), TcpLatency::Measured(20));
        let active = ping.active.as_mut().unwrap();
        assert!(active.reveal_at > before_reveal);
        active.reveal_at = Instant::now() + Duration::from_secs(1);
        assert!(ping.advance(1).is_none());
        ping.active.as_mut().unwrap().reveal_at = Instant::now();
        assert!(matches!(
            ping.advance(1),
            Some(PingProgress::Row {
                row: 1,
                latency: TcpLatency::Measured(12),
                ..
            })
        ));
        assert!(matches!(ping.advance(1), Some(PingProgress::Finished)));
    }
}
