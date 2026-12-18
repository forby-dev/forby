#[cfg(target_os = "android")]
use std::path::PathBuf;
use std::{
    collections::{HashMap, VecDeque},
    sync::{
        Arc,
        atomic::{AtomicBool, AtomicUsize, Ordering},
        mpsc::{self, Receiver, RecvTimeoutError, Sender},
    },
    thread,
    time::{Duration, Instant},
};

use anyhow::{Context, Result, bail, ensure};

#[cfg(target_os = "android")]
use crate::profiles::SubscriptionDetails;
use crate::{
    config::Mode,
    connection::{self, Session},
    geodata,
    journal::Journal,
    profiles::{self, Store},
    statistics::{SAVE_INTERVAL, Snapshot, Statistics},
};

#[cfg(not(target_os = "android"))]
mod real_ping;
#[cfg(not(target_os = "android"))]
use real_ping::RealPing;
#[cfg(not(target_os = "android"))]
mod tcp_ping;
#[cfg(not(target_os = "android"))]
pub use tcp_ping::TcpLatency;
#[cfg(not(target_os = "android"))]
use tcp_ping::{PingProgress, TcpPing};

#[cfg(not(target_os = "android"))]
#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug)]
pub struct ServerTarget {
    pub revision: u64,
    pub subscription: usize,
    pub row: usize,
}

#[cfg_attr(target_os = "android", derive(serde::Deserialize))]
pub enum Command {
    Import(String),
    Refresh,
    #[cfg(not(target_os = "android"))]
    RefreshSelected {
        revision: u64,
        subscription: usize,
    },
    Ping,
    #[cfg(not(target_os = "android"))]
    PingServer(ServerTarget),
    #[cfg(not(target_os = "android"))]
    CheckServer(ServerTarget),
    #[cfg(not(target_os = "android"))]
    CancelPing,
    #[cfg(not(target_os = "android"))]
    SetStartupPing(bool),
    #[cfg(not(target_os = "android"))]
    SetPingType(profiles::PingType),
    #[cfg(not(target_os = "android"))]
    SetAppearance(profiles::Appearance),
    ResetStatistics,
    #[cfg(not(target_os = "android"))]
    CheckZapret,
    #[cfg(not(target_os = "android"))]
    StopZapret,
    #[cfg(not(target_os = "android"))]
    Reset {
        revision: u64,
    },
    SetMode(Mode),
    Select {
        revision: u64,
        row: usize,
    },
    Remove {
        revision: u64,
        row: usize,
    },
    Connect {
        revision: u64,
        row: usize,
        mode: Mode,
    },
    Disconnect,
    Exit,
}

#[cfg_attr(target_os = "android", derive(serde::Serialize))]
pub enum Event {
    #[cfg(target_os = "android")]
    Profiles {
        revision: u64,
        rows: Vec<ProfileRow>,
        details: Vec<SubscriptionDetails>,
        selected: Option<usize>,
    },
    #[cfg(not(target_os = "android"))]
    Subscriptions {
        revision: u64,
        subscriptions: Vec<SubscriptionRow>,
        selected: Option<(usize, usize)>,
    },
    #[cfg(target_os = "android")]
    Imported {
        skipped: usize,
    },
    Busy(bool),
    #[cfg(not(target_os = "android"))]
    SubscriptionFeedback {
        message: String,
        error: bool,
    },
    #[cfg(not(target_os = "android"))]
    Interrupted,
    #[cfg(not(target_os = "android"))]
    RemovalFinished,
    Statistics(Snapshot),
    #[cfg(not(target_os = "android"))]
    StartupPing(bool),
    #[cfg(not(target_os = "android"))]
    PingType(profiles::PingType),
    #[cfg(not(target_os = "android"))]
    SettingsError(String),
    #[cfg(not(target_os = "android"))]
    Appearance(profiles::Appearance),
    #[cfg(not(target_os = "android"))]
    ResetFinished(Option<String>),
    #[cfg(not(target_os = "android"))]
    ZapretRunning(bool),
    #[cfg(not(target_os = "android"))]
    ZapretStopFinished(Option<String>),
    #[cfg(target_os = "android")]
    Latency(Option<Vec<Option<u64>>>),
    #[cfg(not(target_os = "android"))]
    TcpPingStarted,
    #[cfg(not(target_os = "android"))]
    ServerPinged {
        target: ServerTarget,
        latency: TcpLatency,
    },
    #[cfg(not(target_os = "android"))]
    TcpPingRow {
        revision: u64,
        subscription: usize,
        row: usize,
        latency: TcpLatency,
    },
    #[cfg(not(target_os = "android"))]
    TcpPingFinished {
        revision: u64,
        latencies: Vec<TcpLatency>,
    },
    PreferredMode(Mode),
    #[cfg(not(target_os = "android"))]
    Connections(Option<usize>),
    #[cfg(not(target_os = "android"))]
    AutoConnecting,
    Network(Network),
    #[cfg(not(target_os = "android"))]
    ConnectionFinished {
        network: Network,
        failed: bool,
    },
    #[cfg(target_os = "android")]
    Notice {
        message: String,
        error: bool,
    },
    Exited(Option<String>),
}

#[cfg(target_os = "android")]
#[derive(serde::Serialize)]
pub struct ProfileRow {
    pub name: String,
    pub subscription: usize,
}

#[cfg(not(target_os = "android"))]
pub struct SubscriptionRow {
    pub title: String,
    pub support: Option<String>,
    pub user_info: Option<profiles::UserInfo>,
    pub servers: Vec<ServerRow>,
}

#[cfg(not(target_os = "android"))]
pub struct ServerRow {
    pub name: String,
    pub outbound: String,
    pub tcp_latency: TcpLatency,
    pub(crate) selection: profiles::ProfileSelection,
}

#[cfg_attr(target_os = "android", derive(serde::Serialize))]
pub enum Network {
    Offline,
    #[cfg(target_os = "android")]
    Connecting(Mode),
    Online {
        mode: Mode,
        #[cfg(not(target_os = "android"))]
        selection: profiles::ProfileSelection,
        server: String,
        #[cfg(not(target_os = "android"))]
        outbound: String,
        #[cfg(not(target_os = "android"))]
        meter: Option<connection::Meter>,
    },
    #[cfg(target_os = "android")]
    Disconnecting,
}

pub fn start(
    #[cfg(not(target_os = "android"))] connect_on_login: bool,
    open_store: impl FnOnce() -> Result<Store> + Send + 'static,
    emit: impl Fn(Event) + Send + 'static,
) -> Sender<Command> {
    let (sender, receiver) = mpsc::channel();
    thread::spawn(move || {
        let store = match open_store() {
            Ok(store) => store,
            Err(error) => {
                emit(Event::Exited(Some(error.to_string())));
                return;
            }
        };
        let journal = Journal::new(&store.directory);
        journal.write(
            concat!("Forby ", env!("CARGO_PKG_VERSION"), " запущен"),
            false,
        );
        let recovery = connection::recover(&store.directory);
        if let Err(error) = &recovery {
            journal.write(&error.to_string(), true);
            #[cfg(target_os = "android")]
            emit(Event::Notice {
                message: error.to_string(),
                error: true,
            });
        }
        let startup_refresh = store
            .subscriptions()
            .iter()
            .filter(|sub| sub.next_refresh.is_some())
            .map(|sub| sub.url.clone())
            .collect();
        let mut worker = Worker {
            statistics: Statistics::open(&store.directory),
            last_sample: Instant::now(),
            #[cfg(not(target_os = "android"))]
            startup_ping_pending: store.startup_ping(),
            #[cfg(not(target_os = "android"))]
            ping_type: store.ping_type(),
            store,
            journal,
            session: None,
            revision: 0,
            retry_after: HashMap::new(),
            startup_refresh,
            #[cfg(target_os = "android")]
            ping: None,
            #[cfg(not(target_os = "android"))]
            tcp_ping: TcpPing::default(),
            #[cfg(not(target_os = "android"))]
            real_ping: RealPing::default(),
            #[cfg(not(target_os = "android"))]
            single_ping: None,
            #[cfg(not(target_os = "android"))]
            connections: None,
            emit,
        };
        let mode = worker.store.preferred_mode();
        worker.send(Event::PreferredMode(mode));
        #[cfg(not(target_os = "android"))]
        worker.send(Event::StartupPing(worker.startup_ping_pending));
        #[cfg(not(target_os = "android"))]
        worker.send(Event::PingType(worker.ping_type));
        worker.publish_profiles();
        worker.publish_statistics(false, None);
        // Use the saved profile before background subscription refreshes can reorder rows.
        #[cfg(not(target_os = "android"))]
        if connect_on_login
            && recovery.is_ok()
            && let Some(row) = worker.store.selected_row()
        {
            worker.send(Event::AutoConnecting);
            worker.handle(Command::Connect {
                revision: worker.revision,
                row,
                mode,
            });
        }
        worker.run(receiver);
    });
    sender
}

struct Worker<F> {
    store: Store,
    journal: Journal,
    statistics: Statistics,
    last_sample: Instant,
    session: Option<ActiveSession>,
    revision: u64,
    retry_after: HashMap<String, u64>,
    startup_refresh: VecDeque<String>,
    #[cfg(not(target_os = "android"))]
    startup_ping_pending: bool,
    #[cfg(not(target_os = "android"))]
    ping_type: profiles::PingType,
    #[cfg(target_os = "android")]
    ping: Option<PingJob>,
    #[cfg(not(target_os = "android"))]
    tcp_ping: TcpPing,
    #[cfg(not(target_os = "android"))]
    real_ping: RealPing,
    #[cfg(not(target_os = "android"))]
    single_ping: Option<(ServerTarget, profiles::PingType)>,
    #[cfg(not(target_os = "android"))]
    connections: Option<usize>,
    emit: F,
}

struct ActiveSession {
    session: Session,
    selection: profiles::ProfileSelection,
    mode: Mode,
    #[cfg(not(target_os = "android"))]
    server: String,
    #[cfg(not(target_os = "android"))]
    outbound: String,
    pack: Option<geodata::Pack>,
    remove_pack: bool,
}

impl<F: Fn(Event)> Worker<F> {
    fn run(&mut self, receiver: Receiver<Command>) {
        loop {
            if self.session.is_some() && self.last_sample.elapsed() >= Duration::from_millis(750) {
                self.last_sample = Instant::now();
                let warning = self
                    .collect_statistics()
                    .unwrap_or(Some("Нет ответа от счётчиков Xray."));
                self.publish_statistics(false, warning);
                #[cfg(not(target_os = "android"))]
                self.publish_connections();
            } else if self.session.is_none() && self.statistics.write_failed {
                self.publish_statistics(false, None);
            }
            #[cfg(not(target_os = "android"))]
            if self.startup_ping_pending && self.startup_refresh.is_empty() {
                self.startup_ping_pending = false;
                self.start_ping();
            }
            #[cfg(not(target_os = "android"))]
            if self.tcp_ping.cancel_on_route_change(self.tcp_ping_route()) {
                if let Some((target, _)) = self.single_ping.take() {
                    self.send(Event::ServerPinged {
                        target,
                        latency: TcpLatency::Unmeasured,
                    });
                } else {
                    self.start_ping();
                }
            }
            #[cfg(target_os = "android")]
            self.finish_ping();
            #[cfg(not(target_os = "android"))]
            match self
                .tcp_ping
                .advance(self.revision)
                .or_else(|| self.real_ping.advance(self.revision))
            {
                Some(PingProgress::Row {
                    subscription,
                    row,
                    latency,
                }) => self.send(Event::TcpPingRow {
                    revision: self.revision,
                    subscription,
                    row,
                    latency,
                }),
                Some(PingProgress::Finished) => self.finished_ping(),
                None => {}
            }
            let timeout = self.wait_time();
            match receiver.recv_timeout(timeout) {
                Ok(Command::Exit) => {
                    let result = self
                        .disconnect()
                        .and_then(|_| connection::recover(&self.store.directory));
                    #[cfg(target_os = "android")]
                    drop(self.ping.take());
                    #[cfg(not(target_os = "android"))]
                    self.stop_pings();
                    let error = result.err().map(|error| error.to_string());
                    self.journal.write(
                        error.as_deref().unwrap_or("Forby завершён"),
                        error.is_some(),
                    );
                    self.send(Event::Exited(error));
                    return;
                }
                Ok(command) => self.handle(command),
                Err(RecvTimeoutError::Disconnected) => {
                    let _ = self.stop_session();
                    return;
                }
                Err(RecvTimeoutError::Timeout) => self.tick(),
            }
        }
    }

    fn handle(&mut self, command: Command) {
        #[cfg(target_os = "android")]
        if self.ping.is_some()
            && matches!(
                command,
                Command::Import(_) | Command::Refresh | Command::Remove { .. }
            )
        {
            self.notice("Дождитесь окончания проверки задержки", true);
            return;
        }
        let result = match command {
            Command::Import(url) => {
                self.journal.write("Импорт подписки", false);
                self.send(Event::Busy(true));
                let result = self.refresh_one(&url, true);
                self.send(Event::Busy(false));
                #[cfg(not(target_os = "android"))]
                match &result {
                    Ok(0) => self.feedback("Подписка загружена", false),
                    Ok(skipped) => self.feedback(
                        format!("Подписка загружена. Пропущено серверов: {skipped}"),
                        true,
                    ),
                    Err(_) => self.feedback(
                        "Не удалось добавить подписку. Проверьте ссылку и доступ к сети.",
                        true,
                    ),
                }
                result.map(|_skipped| {
                    #[cfg(target_os = "android")]
                    self.send(Event::Imported { skipped: _skipped });
                })
            }
            Command::Refresh => self.refresh_all(),
            #[cfg(not(target_os = "android"))]
            Command::RefreshSelected {
                revision,
                subscription,
            } => self.refresh_selected(revision, subscription),
            Command::ResetStatistics => {
                let result = self.reset_statistics();
                #[cfg(not(target_os = "android"))]
                if let Err(error) = &result {
                    self.send(Event::SettingsError(error.to_string()));
                }
                result
            }
            #[cfg(not(target_os = "android"))]
            Command::CheckZapret => {
                self.send(Event::ZapretRunning(crate::platform::zapret_running()));
                Ok(())
            }
            #[cfg(not(target_os = "android"))]
            Command::StopZapret => {
                self.journal.write("Закрытие zapret", false);
                let result = crate::platform::stop_zapret();
                match &result {
                    Ok(()) => self.journal.write("Zapret закрыт", false),
                    Err(error) => self
                        .journal
                        .write(&format!("Не удалось закрыть zapret. {error:#}"), true),
                }
                self.send(Event::ZapretStopFinished(
                    result.err().map(|error| error.to_string()),
                ));
                Ok(())
            }
            #[cfg(target_os = "android")]
            Command::Ping => self.start_ping().inspect_err(|_| {
                self.send(Event::Latency(Some(Vec::new())));
            }),
            #[cfg(not(target_os = "android"))]
            Command::Ping => {
                self.startup_ping_pending = false;
                self.start_ping();
                Ok(())
            }
            #[cfg(not(target_os = "android"))]
            Command::PingServer(target) => {
                self.start_server_ping(target, self.ping_type);
                Ok(())
            }
            #[cfg(not(target_os = "android"))]
            Command::CheckServer(target) => {
                self.start_server_ping(target, profiles::PingType::HttpsGet);
                Ok(())
            }
            #[cfg(not(target_os = "android"))]
            Command::CancelPing => {
                self.startup_ping_pending = false;
                let single = self.single_ping.take();
                let tcp = self.tcp_ping.cancel();
                let https = self.real_ping.cancel();
                if let Some((target, _)) = single {
                    self.send(Event::ServerPinged {
                        target,
                        latency: TcpLatency::Unmeasured,
                    });
                } else if tcp || https {
                    self.publish_latencies();
                }
                Ok(())
            }
            #[cfg(not(target_os = "android"))]
            Command::SetAppearance(appearance) => {
                match self.store.save_appearance(appearance) {
                    Ok(()) => self.send(Event::Appearance(appearance)),
                    Err(error) => self.send(Event::SettingsError(error.to_string())),
                }
                Ok(())
            }
            #[cfg(not(target_os = "android"))]
            Command::SetStartupPing(enabled) => {
                match self.store.save_startup_ping(enabled) {
                    Ok(()) => {
                        self.startup_ping_pending &= enabled;
                        self.send(Event::StartupPing(enabled));
                    }
                    Err(error) => self.send(Event::SettingsError(error.to_string())),
                }
                Ok(())
            }
            #[cfg(not(target_os = "android"))]
            Command::SetPingType(ping_type) => {
                match self.store.save_ping_type(ping_type) {
                    Ok(()) if self.ping_type != ping_type => {
                        self.ping_type = ping_type;
                        self.stop_pings();
                        self.send(Event::PingType(ping_type));
                        self.publish_latencies();
                    }
                    Ok(()) => {}
                    Err(error) => self.send(Event::SettingsError(error.to_string())),
                }
                Ok(())
            }
            #[cfg(not(target_os = "android"))]
            Command::Reset { revision } => {
                let result = self.reset(revision);
                self.send(Event::ResetFinished(
                    result.err().map(|error| error.to_string()),
                ));
                Ok(())
            }
            Command::SetMode(mode) => self.store.save_mode(mode).inspect_err(|_| {
                self.send(Event::PreferredMode(self.store.preferred_mode()));
            }),
            Command::Remove { revision, row } => {
                let result = self.remove(revision, row);
                #[cfg(not(target_os = "android"))]
                self.feedback(
                    if result.is_ok() {
                        "Подписка удалена"
                    } else {
                        "Не удалось удалить подписку. Проверьте журнал."
                    },
                    result.is_err(),
                );
                #[cfg(not(target_os = "android"))]
                self.send(Event::RemovalFinished);
                result
            }
            Command::Select { revision, row } => self.select(revision, row, None),
            Command::Connect {
                revision,
                row,
                mode,
            } => {
                let result = self.select(revision, row, Some(mode));
                #[cfg(not(target_os = "android"))]
                self.connection_finished(result.is_err());
                result
            }
            Command::Disconnect => {
                let result = self.disconnect();
                #[cfg(not(target_os = "android"))]
                self.connection_finished(result.is_err());
                result
            }
            Command::Exit => unreachable!(),
        };
        if let Err(error) = result {
            self.notice(error.to_string(), true);
        }
    }

    fn collect_statistics(&mut self) -> Result<Option<&'static str>> {
        if let Some(active) = &mut self.session
            && !active
                .session
                .collect(&mut self.statistics.counts)
                .context("Не удалось получить статистику Xray")?
        {
            return Ok(Some("Для подсчёта запросов обновите службу TUN."));
        }
        Ok(None)
    }

    fn publish_statistics(&mut self, flush: bool, warning: Option<&'static str>) {
        if let Some(snapshot) = self.statistics.update(flush, warning) {
            self.send(Event::Statistics(snapshot));
        }
    }

    #[cfg(not(target_os = "android"))]
    fn publish_connections(&mut self) {
        let value = self
            .session
            .as_mut()
            .and_then(|active| active.session.connections().ok());
        if self.connections != value {
            self.connections = value;
            self.send(Event::Connections(value));
        }
    }

    fn reset_statistics(&mut self) -> Result<()> {
        // Drain the current session first so the next sample only contains new requests.
        let warning = self.collect_statistics()?;
        self.statistics.reset()?;
        self.publish_statistics(false, warning);
        Ok(())
    }

    fn tick(&mut self) {
        if self
            .session
            .as_mut()
            .is_some_and(|active| !active.session.running())
        {
            let message = match self.disconnect() {
                Ok(()) => "Xray остановился. Проверьте конфигурацию подключения".into(),
                Err(error) => format!("Xray остановился. {error}"),
            };
            #[cfg(not(target_os = "android"))]
            self.send(Event::Interrupted);
            self.notice(message, true);
        }
        #[cfg(target_os = "android")]
        if self.ping.is_some() {
            return;
        }
        let due = self.startup_refresh.pop_front().or_else(|| {
            let now = profiles::now();
            self.store
                .subscriptions()
                .iter()
                .find(|sub| self.deadline(sub).is_some_and(|deadline| deadline <= now))
                .map(|sub| sub.url.clone())
        });
        if let Some(url) = due {
            self.send(Event::Busy(true));
            match self.refresh_one(&url, false) {
                Ok(_) => self.notice("Подписка обновлена", false),
                Err(error) => {
                    #[cfg(not(target_os = "android"))]
                    self.feedback(
                        "Не удалось обновить подписку в фоне. Повторите обновление.",
                        true,
                    );
                    self.notice(error.to_string(), true);
                }
            }
            self.send(Event::Busy(false));
        }
    }

    fn deadline(&self, sub: &profiles::Subscription) -> Option<u64> {
        sub.next_refresh
            .map(|due| due.max(self.retry_after.get(&sub.url).copied().unwrap_or(0)))
    }

    fn wait_time(&self) -> Duration {
        #[cfg(target_os = "android")]
        if self.ping.is_some() {
            return Duration::from_millis(200);
        }
        if !self.startup_refresh.is_empty() {
            return Duration::ZERO;
        }
        let now = profiles::now();
        let until_refresh = self
            .store
            .subscriptions()
            .iter()
            .filter_map(|sub| self.deadline(sub))
            .min()
            .map(|due| due.saturating_sub(now))
            .unwrap_or(3600);
        let until_refresh = Duration::from_secs(until_refresh.min(3600));
        #[cfg(not(target_os = "android"))]
        let until_refresh =
            if self.tcp_ping.running() || self.real_ping.running() || self.single_ping.is_some() {
                until_refresh.min(Duration::from_millis(25))
            } else {
                until_refresh
            };
        if self.session.is_some() {
            until_refresh.min(Duration::from_millis(750))
        } else if self.statistics.write_failed {
            until_refresh.min(SAVE_INTERVAL)
        } else {
            until_refresh
        }
    }

    fn refresh_one(&mut self, url: &str, importing: bool) -> Result<usize> {
        self.startup_refresh.retain(|pending| pending != url);
        let result = self
            .store
            .download(url)
            .and_then(|(subscription, sources, categories)| {
                self.save_checked(subscription, sources, categories, importing)
            });
        if let Ok((_, changed)) = result {
            self.retry_after.remove(url);
            if changed {
                self.publish_profiles();
            }
        } else if self.store.subscriptions().iter().any(|sub| sub.url == url) {
            self.retry_after
                .insert(url.to_owned(), profiles::now().saturating_add(5 * 60));
        }
        result.map(|(skipped, _)| skipped)
    }

    fn save_checked(
        &mut self,
        mut subscription: profiles::Subscription,
        sources: geodata::Sources,
        header_categories: geodata::Categories,
        importing: bool,
    ) -> Result<(usize, bool)> {
        let previous = self
            .store
            .subscriptions()
            .iter()
            .find(|saved| saved.url == subscription.url);
        let cache = self.store.directory.join("geo");
        let previous_pack = previous.and_then(|saved| saved.geodata.as_ref());
        let mut staged = None;
        let categories = header_categories.with_profiles(&subscription.profiles);
        // Xray reads bundled categories directly unless a subscription overrides them.
        if sources.needed_for(&categories) {
            let reusable = previous_pack.filter(|pack| pack.path(&cache).is_ok());
            if let Some(pack) =
                reusable.filter(|pack| !importing && pack.current(&sources, &categories))
            {
                subscription.geodata = Some(pack.clone());
            } else {
                self.notice("Загрузка геоданных из заголовка routing", false);
                match sources.stage(&cache, &connection::bundled_assets()?, &categories) {
                    Ok(directory) => {
                        subscription.geodata =
                            Some(directory.pack(sources.clone(), categories.clone())?);
                        staged = Some(directory);
                    }
                    Err(error) => {
                        if let Some(pack) =
                            reusable.filter(|pack| pack.matches(&sources, &categories))
                        {
                            self.journal.write(
                                &format!("Используем сохранённые геоданные. {error:#}"),
                                true,
                            );
                            subscription.geodata = Some(pack.clone());
                        } else {
                            return Err(error);
                        }
                    }
                }
            }
        }
        let assets = subscription
            .geodata
            .as_ref()
            .map(|pack| pack.path(&cache))
            .transpose()?;
        let same_geodata = previous_pack == subscription.geodata.as_ref();
        let candidates = std::mem::take(&mut subscription.profiles);
        let mut first_error = None;
        let mut skipped = 0;
        for (index, profile) in candidates.into_iter().enumerate() {
            let result = if same_geodata
                && previous.is_some_and(|saved| saved.profiles.contains(&profile))
            {
                Ok(())
            } else {
                connection::validate_profile(&profile, assets.as_deref())
            };
            match result {
                Ok(()) => subscription.profiles.push(profile),
                Err(error) => {
                    let error = format!("Профиль №{}. {error:#}", index + 1);
                    self.journal.write(&error, true);
                    first_error.get_or_insert(error);
                    skipped += 1;
                }
            }
        }
        if let Some(error) = first_error {
            if !importing
                && previous.is_some_and(|saved| {
                    saved
                        .profiles
                        .iter()
                        .any(|old| !subscription.profiles.contains(old))
                })
            {
                bail!("Предыдущие профили сохранены. {error}");
            }
            if subscription.profiles.is_empty() {
                bail!("{error}");
            }
        }
        if let Some(directory) = &staged
            && skipped > 0
        {
            let retained = header_categories.with_profiles(&subscription.profiles);
            if !sources.needed_for(&retained) {
                subscription.geodata = None;
                staged = None;
            } else if retained != categories {
                directory.retain(&retained)?;
                subscription.geodata = Some(directory.pack(sources, retained)?);
            }
        }
        let count = subscription.profiles.len();
        let changed = previous_pack != subscription.geodata.as_ref()
            || previous.is_none_or(|saved| {
                saved.profiles != subscription.profiles || saved.details != subscription.details
            });
        let obsolete = previous_pack
            .filter(|pack| Some(*pack) != subscription.geodata.as_ref())
            .cloned();
        self.store.save_subscription(subscription)?;
        if let Some(directory) = staged {
            directory.keep();
            self.journal
                .write("Геоданные подписки проверены и сохранены", false);
        }
        if let Some(pack) = obsolete {
            self.retire_pack(pack);
        }
        self.journal.write(
            &format!("Загружено профилей: {count}. Пропущено: {skipped}"),
            false,
        );
        Ok((skipped, changed))
    }

    #[cfg(not(target_os = "android"))]
    fn refresh_selected(&mut self, revision: u64, subscription: usize) -> Result<()> {
        ensure!(
            revision == self.revision,
            "Список подписок изменился. Повторите обновление"
        );
        let url = self
            .store
            .subscriptions()
            .get(subscription)
            .map(|sub| sub.url.clone())
            .context("Выберите подписку")?;
        self.send(Event::Busy(true));
        let result = self.refresh_one(&url, false);
        self.send(Event::Busy(false));
        match &result {
            Ok(_) => self.feedback("Подписка обновлена", false),
            Err(_) => self.feedback(
                "Не удалось обновить подписку. Проверьте доступ к сети.",
                true,
            ),
        }
        result.map(|_| ())
    }

    fn refresh_all(&mut self) -> Result<()> {
        let urls: Vec<_> = self
            .store
            .subscriptions()
            .iter()
            .map(|sub| sub.url.clone())
            .collect();
        ensure!(!urls.is_empty(), "Добавьте подписку");
        self.send(Event::Busy(true));
        let mut failure = None;
        #[cfg(not(target_os = "android"))]
        let (total, mut failed) = (urls.len(), 0usize);
        for url in urls {
            if let Err(error) = self.refresh_one(&url, false) {
                self.journal.write(&error.to_string(), true);
                #[cfg(not(target_os = "android"))]
                {
                    failed += 1;
                }
                failure = Some(error);
            }
        }
        self.send(Event::Busy(false));
        #[cfg(not(target_os = "android"))]
        if failed == total {
            self.feedback(
                "Не удалось обновить подписки. Проверьте доступ к сети.",
                true,
            );
        } else {
            self.feedback(
                format!("Обновлено подписок: {} из {total}", total - failed),
                failed > 0,
            );
        }
        if let Some(error) = failure {
            return Err(error).context("Не все подписки обновились");
        }
        self.notice("Подписки обновлены", false);
        Ok(())
    }

    #[cfg(not(target_os = "android"))]
    fn reset(&mut self, revision: u64) -> Result<()> {
        ensure!(
            revision == self.revision,
            "Список изменился. Подтвердите сброс заново"
        );
        self.startup_ping_pending = false;
        self.stop_pings();
        let stopped = self.disconnect();
        self.send(Event::Network(Network::Offline));
        let recovered = connection::recover(&self.store.directory);
        stopped?;
        recovered?;

        let result = self.store.reset();
        if self.store.subscriptions().is_empty() {
            self.tcp_ping = TcpPing::default();
            self.real_ping = RealPing::default();
            self.startup_refresh.clear();
            self.retry_after.clear();
        }
        self.publish_profiles();
        self.send(Event::PreferredMode(self.store.preferred_mode()));
        self.send(Event::StartupPing(self.store.startup_ping()));
        self.ping_type = self.store.ping_type();
        self.send(Event::PingType(self.ping_type));
        result?;
        self.reset_statistics()?;
        self.journal.clear()
    }

    fn remove(&mut self, revision: u64, row: usize) -> Result<()> {
        let (index, _) = self.profile(revision, row)?;
        let pack = self.store.subscriptions()[index].geodata.clone();
        let url = self.store.subscriptions()[index].url.clone();
        self.store.remove(index)?;
        if let Some(pack) = pack {
            self.retire_pack(pack);
        }
        self.retry_after.remove(&url);
        self.startup_refresh.retain(|pending| pending != &url);
        self.publish_profiles();
        self.notice("Подписка удалена", false);
        Ok(())
    }

    fn profile(&self, revision: u64, row: usize) -> Result<(usize, &profiles::Profile)> {
        ensure!(
            revision == self.revision,
            "Список изменился. Выберите профиль снова"
        );
        self.store.profiles().nth(row).context("Выберите профиль")
    }

    fn select(&mut self, revision: u64, row: usize, mode: Option<Mode>) -> Result<()> {
        #[cfg(target_os = "android")]
        ensure!(
            self.session.is_none() || mode.is_none(),
            "Сначала отключите текущее подключение"
        );
        let (index, profile) = self.profile(revision, row)?;
        let selection = self.store.profile_selection(index, profile);
        #[cfg(target_os = "android")]
        let mode = mode.or_else(|| {
            self.session
                .as_ref()
                .filter(|active| active.selection != selection)
                .map(|active| active.mode)
        });
        let result = if let Some(mode) = mode {
            let server = profile.name.clone();
            let config = profile.config.clone();
            #[cfg(not(target_os = "android"))]
            if self.store.preferred_mode() != mode {
                self.store.save_mode(mode)?;
            }
            if self
                .session
                .as_ref()
                .is_some_and(|active| active.selection == selection && active.mode == mode)
            {
                Ok(())
            } else {
                self.connect(index, &config, server, selection.clone(), mode)
            }
        } else {
            Ok(())
        };
        if let Err(error) = self.store.save_selection(selection) {
            self.notice(error.to_string(), true);
        }
        result
    }

    fn connect(
        &mut self,
        index: usize,
        profile: &serde_json::Value,
        server: String,
        selection: profiles::ProfileSelection,
        mode: Mode,
    ) -> Result<()> {
        let pack = self.store.subscriptions()[index].geodata.clone();
        let assets = pack
            .as_ref()
            .map(|pack| pack.path(&self.store.directory.join("geo")))
            .transpose()?;
        self.journal
            .write(&format!("Подключение в режиме {}", mode.label()), false);
        #[cfg(target_os = "android")]
        self.send(Event::Network(Network::Connecting(mode)));
        let session = self
            .stop_session()
            .and_then(|_| Session::start(profile, mode, &self.store.directory, assets.as_deref()));
        #[cfg(target_os = "android")]
        let session = session.inspect_err(|_| self.send(Event::Network(Network::Offline)));
        let session = session?;
        self.session = Some(ActiveSession {
            session,
            selection,
            mode,
            #[cfg(not(target_os = "android"))]
            server,
            #[cfg(not(target_os = "android"))]
            outbound: crate::config::outbound_description(profile),
            pack,
            remove_pack: false,
        });
        #[cfg(target_os = "android")]
        self.send(Event::Network(Network::Online { mode, server }));
        self.journal.write("Подключение установлено", false);
        Ok(())
    }

    fn disconnect(&mut self) -> Result<()> {
        #[cfg(target_os = "android")]
        if self.session.is_some() {
            self.send(Event::Network(Network::Disconnecting));
        }
        let result = self.stop_session();
        #[cfg(target_os = "android")]
        self.send(Event::Network(Network::Offline));
        result
    }

    #[cfg(not(target_os = "android"))]
    fn connection_finished(&self, failed: bool) {
        if failed
            && self.session.is_none()
            && let Err(error) = connection::recover(&self.store.directory)
        {
            self.notice(error.to_string(), true);
        }
        let network = self
            .session
            .as_ref()
            .map_or(Network::Offline, |active| Network::Online {
                selection: active.selection.clone(),
                mode: active.mode,
                server: active.server.clone(),
                outbound: active.outbound.clone(),
                meter: active.session.meter.clone(),
            });
        self.send(Event::ConnectionFinished { network, failed });
    }

    fn stop_session(&mut self) -> Result<()> {
        #[cfg(not(target_os = "android"))]
        if self.connections.is_some() {
            self.connections = None;
            self.send(Event::Connections(None));
        }
        let Some(active) = self.session.take() else {
            self.publish_statistics(true, None);
            return Ok(());
        };
        let result = active.session.stop(&mut self.statistics.counts);
        self.publish_statistics(true, None);
        if active.remove_pack
            && let Some(pack) = active.pack
        {
            pack.remove(&self.store.directory.join("geo"));
        }
        if result.is_ok() {
            self.journal.write("Подключение остановлено", false);
        }
        result
    }

    fn retire_pack(&mut self, pack: geodata::Pack) {
        if let Some(active) = &mut self.session
            && active.pack.as_ref() == Some(&pack)
        {
            active.remove_pack = true;
        } else {
            pack.remove(&self.store.directory.join("geo"));
        }
    }

    fn publish_profiles(&mut self) {
        self.revision += 1;
        #[cfg(target_os = "android")]
        self.send(Event::Profiles {
            revision: self.revision,
            rows: self
                .store
                .profiles()
                .map(|(subscription, profile)| ProfileRow {
                    name: profile.name.clone(),
                    subscription,
                })
                .collect(),
            selected: self.store.selected_row(),
            details: self
                .store
                .subscriptions()
                .iter()
                .map(|sub| sub.details.clone())
                .collect(),
        });
        #[cfg(not(target_os = "android"))]
        {
            let subscriptions = self.store.subscriptions();
            let selected = self
                .store
                .selected_position()
                .filter(|(index, _)| !subscriptions[*index].profiles.is_empty())
                .map(|(index, row)| (index, row.unwrap_or(0)))
                .or_else(|| {
                    subscriptions
                        .iter()
                        .position(|sub| !sub.profiles.is_empty())
                        .map(|index| (index, 0))
                });
            self.send(Event::Subscriptions {
                revision: self.revision,
                subscriptions: subscriptions
                    .iter()
                    .enumerate()
                    .map(|(index, sub)| SubscriptionRow {
                        title: sub
                            .details
                            .title
                            .clone()
                            .unwrap_or_else(|| format!("Подписка {}", index + 1)),
                        support: sub.details.support.as_deref().and_then(profiles::web_url),
                        user_info: sub.details.user_info.clone(),
                        servers: sub
                            .profiles
                            .iter()
                            .map(|profile| {
                                let selection = self.store.profile_selection(index, profile);
                                let tcp_latency = match self.ping_type {
                                    profiles::PingType::Tcp => {
                                        self.tcp_ping.latency(&profile.config)
                                    }
                                    profiles::PingType::HttpsGet => {
                                        self.real_ping.latency(&selection)
                                    }
                                };
                                ServerRow {
                                    name: profile.name.clone(),
                                    outbound: crate::config::outbound_description(&profile.config),
                                    tcp_latency,
                                    selection,
                                }
                            })
                            .collect(),
                    })
                    .collect(),
                selected,
            });
        }
    }

    #[cfg(not(target_os = "android"))]
    fn start_ping(&mut self) {
        if self.launch_ping(self.ping_type, None) {
            self.send(Event::TcpPingStarted);
        } else if !self.tcp_ping.running() && !self.real_ping.running() {
            self.publish_latencies();
        }
    }

    #[cfg(not(target_os = "android"))]
    fn start_server_ping(&mut self, target: ServerTarget, ping_type: profiles::PingType) {
        if target.revision == self.revision
            && self.single_ping.is_none()
            && !self.tcp_ping.running()
            && !self.real_ping.running()
            && self.launch_ping(ping_type, Some(target))
        {
            self.single_ping = Some((target, ping_type));
        } else {
            self.send(Event::ServerPinged {
                target,
                latency: TcpLatency::Unmeasured,
            });
        }
    }

    #[cfg(not(target_os = "android"))]
    fn launch_ping(&mut self, kind: profiles::PingType, target: Option<ServerTarget>) -> bool {
        match kind {
            profiles::PingType::Tcp => {
                self.tcp_ping
                    .start(&self.store, self.revision, target, self.tcp_ping_route())
            }
            profiles::PingType::HttpsGet => {
                self.real_ping.start(&self.store, self.revision, target)
            }
        }
    }

    #[cfg(not(target_os = "android"))]
    fn finished_ping(&mut self) {
        if let Some((target, ping_type)) = self.single_ping.take() {
            let latency = self.latency_for_target(target, ping_type);
            self.send(Event::ServerPinged { target, latency });
        } else {
            self.publish_latencies();
        }
    }

    #[cfg(not(target_os = "android"))]
    fn latency_for_target(
        &self,
        target: ServerTarget,
        ping_type: profiles::PingType,
    ) -> TcpLatency {
        let Some(profile) = self
            .store
            .subscriptions()
            .get(target.subscription)
            .and_then(|sub| sub.profiles.get(target.row))
        else {
            return TcpLatency::Unmeasured;
        };
        self.latency(target.subscription, profile, ping_type)
    }

    #[cfg(not(target_os = "android"))]
    fn stop_pings(&mut self) {
        let _ = self.tcp_ping.cancel();
        let _ = self.real_ping.cancel();
        self.tcp_ping = TcpPing::default();
        self.real_ping = RealPing::default();
        self.single_ping = None;
    }

    #[cfg(not(target_os = "android"))]
    fn tcp_ping_route(&self) -> Option<crate::platform::TcpRoute> {
        self.session
            .as_ref()
            .and_then(|active| active.session.tcp_route)
    }

    #[cfg(not(target_os = "android"))]
    fn latency(
        &self,
        subscription: usize,
        profile: &profiles::Profile,
        ping_type: profiles::PingType,
    ) -> TcpLatency {
        match ping_type {
            profiles::PingType::Tcp => self.tcp_ping.latency(&profile.config),
            profiles::PingType::HttpsGet => self
                .real_ping
                .latency(&self.store.profile_selection(subscription, profile)),
        }
    }

    #[cfg(not(target_os = "android"))]
    fn publish_latencies(&self) {
        self.send(Event::TcpPingFinished {
            revision: self.revision,
            latencies: self
                .store
                .profiles()
                .map(|(subscription, profile)| self.latency(subscription, profile, self.ping_type))
                .collect(),
        });
    }

    #[cfg(target_os = "android")]
    fn start_ping(&mut self) -> Result<()> {
        ensure!(self.ping.is_none(), "Проверка задержки уже запущена");
        let cache = self.store.directory.join("geo");
        let mut jobs = Vec::new();
        for sub in self.store.subscriptions() {
            let assets = sub
                .geodata
                .as_ref()
                .map(|pack| pack.path(&cache))
                .transpose();
            jobs.extend(sub.profiles.iter().map(|profile| PingTarget {
                profile: profile.config.clone(),
                assets: assets.as_ref().cloned().map_err(|_| ()),
            }));
        }
        ensure!(!jobs.is_empty(), "Добавьте подписку");
        self.ping = Some(PingJob::start(jobs, 4, |target, _| {
            target
                .assets
                .as_ref()
                .ok()
                .and_then(|assets| connection::latency(&target.profile, assets.as_deref()).ok())
        }));
        self.send(Event::Latency(None));
        Ok(())
    }

    #[cfg(target_os = "android")]
    fn finish_ping(&mut self) {
        if let Some(job) = &mut self.ping
            && let Some(result) = job.take_result()
        {
            let results = result.ok().map(|()| {
                let mut results = vec![None; job.total];
                for (index, latency) in job.results.try_iter() {
                    results[index] = latency;
                }
                results
            });
            self.ping = None;
            let failure = match &results {
                None => Some("Не удалось завершить проверку задержки"),
                Some(results) if results.iter().all(Option::is_none) => {
                    Some("Ни один профиль не ответил на проверку задержки")
                }
                Some(_) => None,
            };
            self.send(Event::Latency(Some(results.unwrap_or_default())));
            if let Some(message) = failure {
                self.notice(message, false);
            }
        }
    }

    #[cfg(not(target_os = "android"))]
    fn feedback(&self, message: impl Into<String>, error: bool) {
        self.send(Event::SubscriptionFeedback {
            message: message.into(),
            error,
        });
    }

    fn notice(&self, message: impl Into<String>, error: bool) {
        let message = message.into();
        self.journal.write(&message, error);
        #[cfg(target_os = "android")]
        self.send(Event::Notice { message, error });
    }

    fn send(&self, event: Event) {
        (self.emit)(event);
    }
}

#[cfg(target_os = "android")]
struct PingTarget {
    profile: serde_json::Value,
    assets: Result<Option<PathBuf>, ()>,
}

#[cfg(not(target_os = "android"))]
fn ping_rows<T>(
    store: &Store,
    target: Option<ServerTarget>,
    mut prepare: impl FnMut(usize, &profiles::Profile) -> T,
) -> Vec<(usize, usize, T)> {
    let subscriptions = store.subscriptions();
    if let Some(ServerTarget {
        subscription, row, ..
    }) = target
    {
        return subscriptions
            .get(subscription)
            .and_then(|sub| sub.profiles.get(row))
            .map(|profile| vec![(subscription, row, prepare(subscription, profile))])
            .unwrap_or_default();
    }
    let selected = store.selected_position().map(|(index, _)| index);
    let mut rows = Vec::new();
    for index in selected
        .into_iter()
        .chain((0..subscriptions.len()).filter(|i| Some(*i) != selected))
    {
        for (row, profile) in subscriptions[index].profiles.iter().enumerate() {
            rows.push((index, row, prepare(index, profile)));
        }
    }
    rows
}

#[cfg(not(target_os = "android"))]
struct ActivePing<K, R> {
    revision: u64,
    keys: Vec<K>,
    rows: VecDeque<(usize, usize, R)>,
    job: PingJob,
    measured: HashMap<K, Option<u64>>,
    reveal_at: Instant,
    partial: bool,
}

#[cfg(not(target_os = "android"))]
impl<K: Clone + Eq + std::hash::Hash, R> ActivePing<K, R> {
    fn drain(&mut self) {
        for (index, latency) in self.job.results.try_iter() {
            if let Some(key) = self.keys.get(index) {
                self.measured.insert(key.clone(), latency);
            }
        }
    }

    fn finish(mut self, results: &mut HashMap<K, Option<u64>>) {
        self.drain();
        if self.partial {
            results.extend(self.measured);
        } else {
            *results = self.measured;
        }
    }

    fn advance(
        current: &mut Option<Self>,
        results: &mut HashMap<K, Option<u64>>,
        revision: u64,
        ready: impl FnOnce(&R, &HashMap<K, Option<u64>>) -> Option<TcpLatency>,
    ) -> Option<PingProgress> {
        let active = current.as_mut()?;
        let finished = active.job.take_result().is_some();
        active.drain();
        if finished {
            for key in &active.keys {
                active.measured.entry(key.clone()).or_insert(None);
            }
        }
        if revision != active.revision {
            active.rows.clear();
        }
        let now = Instant::now();
        if now >= active.reveal_at
            && let Some((_, _, target)) = active.rows.front()
            && let Some(latency) = ready(target, &active.measured)
            && let Some((subscription, row, _)) = active.rows.pop_front()
        {
            active.reveal_at = now + Duration::from_millis(20);
            return Some(PingProgress::Row {
                subscription,
                row,
                latency,
            });
        }
        if active.rows.is_empty() && active.job.thread.is_none() {
            current.take()?.finish(results);
            return Some(PingProgress::Finished);
        }
        None
    }
}

struct PingJob {
    cancel: Arc<AtomicBool>,
    thread: Option<thread::JoinHandle<()>>,
    results: Receiver<(usize, Option<u64>)>,
    #[cfg(target_os = "android")]
    total: usize,
}

impl PingJob {
    fn start<T: Send + Sync + 'static>(
        jobs: Vec<T>,
        workers: usize,
        measure: impl Fn(&T, &AtomicBool) -> Option<u64> + Send + Sync + 'static,
    ) -> Self {
        let cancel = Arc::new(AtomicBool::new(false));
        let cancelled = cancel.clone();
        let (send, results) = mpsc::channel();
        #[cfg(target_os = "android")]
        let total = jobs.len();
        let thread = thread::spawn(move || {
            let next = AtomicUsize::new(0);
            thread::scope(|scope| {
                for _ in 0..jobs.len().min(workers) {
                    let send = send.clone();
                    let (jobs, next, cancelled, measure) = (&jobs, &next, &cancelled, &measure);
                    scope.spawn(move || {
                        while !cancelled.load(Ordering::Relaxed) {
                            let index = next.fetch_add(1, Ordering::Relaxed);
                            let Some(target) = jobs.get(index) else {
                                break;
                            };
                            let _ = send.send((index, measure(target, cancelled)));
                        }
                    });
                }
            });
        });
        Self {
            cancel,
            thread: Some(thread),
            results,
            #[cfg(target_os = "android")]
            total,
        }
    }

    fn take_result(&mut self) -> Option<thread::Result<()>> {
        if self
            .thread
            .as_ref()
            .is_some_and(thread::JoinHandle::is_finished)
        {
            self.thread.take().map(thread::JoinHandle::join)
        } else {
            None
        }
    }
}

impl Drop for PingJob {
    fn drop(&mut self) {
        self.cancel.store(true, Ordering::Relaxed);
        #[cfg(target_os = "android")]
        if let Some(thread) = self.thread.take() {
            let _ = thread.join();
        }
    }
}

#[cfg(all(test, not(target_os = "android")))]
mod tests {
    use super::*;
    use std::fs;

    #[test]
    fn startup_ping_is_opt_in_and_does_not_replace_manual_ping() -> Result<()> {
        let directory =
            std::env::temp_dir().join(format!("forby-ping-{}", profiles::random_token()?));
        for enabled in [false, true, false] {
            let path = directory.clone();
            let (send, events) = mpsc::channel();
            let commands = start(
                false,
                move || Store::open_in(path),
                move |event| send.send(event).unwrap(),
            );
            commands.send(Command::SetStartupPing(!enabled)).unwrap();
            commands.send(Command::Ping).unwrap();
            commands.send(Command::Exit).unwrap();
            let mut events = events.into_iter().collect::<Vec<_>>().into_iter();
            assert!(matches!(
                events.next(),
                Some(Event::PreferredMode(Mode::Proxy))
            ));
            assert!(matches!(events.next(), Some(Event::StartupPing(value)) if value == enabled));
            assert!(matches!(
                events.next(),
                Some(Event::PingType(profiles::PingType::Tcp))
            ));
            assert!(matches!(events.next(), Some(Event::Subscriptions { .. })));
            if enabled {
                assert!(matches!(events.next(), Some(Event::TcpPingFinished { .. })));
            }
            assert!(matches!(events.next(), Some(Event::StartupPing(value)) if value != enabled));
            assert!(matches!(events.next(), Some(Event::TcpPingFinished { .. })));
            assert!(matches!(events.next(), Some(Event::Exited(None))));
        }
        fs::remove_dir_all(directory)?;
        Ok(())
    }

    #[test]
    fn reset_clears_saved_data_and_journal_only_after_recovery() -> Result<()> {
        let directory =
            std::env::temp_dir().join(format!("forby-reset-{}", profiles::random_token()?));
        let mut store = Store::open_in(directory.clone())?;
        let pack = directory.join("geo").join("0".repeat(48));
        fs::create_dir_all(&pack)?;
        for name in ["geoip.dat", "geosite.dat"] {
            fs::write(pack.join(name), [])?;
        }
        store.save_subscription(serde_json::from_value(serde_json::json!({
            "url": "https://example.invalid/",
            "profiles": [{"name": "Первый", "config": {}}],
            "geodata": {"id": "0".repeat(48), "sources": {}, "downloaded": 0}
        }))?)?;
        store.save_selection(store.profile_selection(0, &store.subscriptions()[0].profiles[0]))?;
        store.save_mode(Mode::TunProxy)?;
        store.save_startup_ping(true)?;
        store.save_ping_type(profiles::PingType::HttpsGet)?;
        let backup = directory.join("proxy-restore.json");
        let archive = directory.join("forby.log.1");
        let statistics = directory.join("statistics.json");
        fs::write(&statistics, r#"{"proxied":2,"direct":3,"blocked":1}"#)?;
        fs::write(&archive, [])?;
        fs::write(&backup, [])?;
        let (send, events) = mpsc::channel();
        let commands = start(
            false,
            move || Ok(store),
            move |event| send.send(event).unwrap(),
        );
        let reset = |revision| -> Result<bool> {
            commands.send(Command::Reset { revision }).unwrap();
            loop {
                if let Event::ResetFinished(error) = events.recv_timeout(Duration::from_secs(5))? {
                    return Ok(error.is_none());
                }
            }
        };
        assert!(!reset(1)?);
        assert!(statistics.exists());
        assert!(backup.exists() && pack.exists() && archive.exists());
        fs::remove_file(backup)?;
        assert!(!reset(2)?);
        assert!(reset(1)?);
        assert!(!statistics.exists());
        assert!(!pack.exists() && !archive.exists());
        assert_eq!(fs::metadata(directory.join("forby.log"))?.len(), 0);
        assert!(!directory.join("selection.json").exists());
        commands.send(Command::Exit).unwrap();
        assert!(matches!(
            events.into_iter().last(),
            Some(Event::Exited(None))
        ));
        {
            let store = Store::open_in(directory.clone())?;
            assert!(store.subscriptions().is_empty());
            assert!(store.preferred_mode() == Mode::Proxy);
            assert!(!store.startup_ping());
            assert_eq!(store.ping_type(), profiles::PingType::Tcp);
        }
        fs::remove_dir_all(directory)?;
        Ok(())
    }

    #[test]
    fn only_login_attempts_the_saved_connection_before_ping() -> Result<()> {
        let directory =
            std::env::temp_dir().join(format!("forby-login-{}", profiles::random_token()?));
        let mut store = Store::open_in(directory.clone())?;
        // Missing test geodata makes the attempt fail before starting Xray or changing routes.
        store.save_subscription(serde_json::from_value(serde_json::json!({
            "url": "https://example.invalid/",
            "profiles": [{"name": "Первый", "config": {}}, {"name": "Второй", "config": {}}],
            "geodata": {"id": "0".repeat(48), "sources": {}, "downloaded": 0}
        }))?)?;
        let saved = store.profile_selection(0, &store.subscriptions()[0].profiles[1]);
        store.save_selection(saved)?;
        store.save_mode(Mode::TunProxy)?;
        store.save_startup_ping(true)?;
        drop(store);

        for login in [false, true] {
            let path = directory.clone();
            let (send, events) = mpsc::channel();
            let commands = start(
                login,
                move || Store::open_in(path),
                move |event| {
                    send.send(event).unwrap();
                },
            );
            commands.send(Command::Exit).unwrap();
            let mut events = events.into_iter().collect::<Vec<_>>().into_iter();
            assert!(matches!(
                events.next(),
                Some(Event::PreferredMode(Mode::TunProxy))
            ));
            assert!(matches!(events.next(), Some(Event::StartupPing(true))));
            assert!(matches!(
                events.next(),
                Some(Event::PingType(profiles::PingType::Tcp))
            ));
            assert!(matches!(
                events.next(),
                Some(Event::Subscriptions {
                    selected: Some((0, 1)),
                    ..
                })
            ));
            if login {
                assert!(matches!(events.next(), Some(Event::AutoConnecting)));
                assert!(matches!(
                    events.next(),
                    Some(Event::ConnectionFinished {
                        network: Network::Offline,
                        failed: true
                    })
                ));
            }
            assert!(matches!(events.next(), Some(Event::TcpPingFinished { .. })));
            assert!(matches!(events.next(), Some(Event::Exited(None))));
            let store = Store::open_in(directory.clone())?;
            assert_eq!(store.selected_row(), Some(1));
            assert!(store.preferred_mode() == Mode::TunProxy);
        }
        std::fs::remove_dir_all(directory)?;
        Ok(())
    }
}
