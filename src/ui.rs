use std::{
    collections::HashMap,
    sync::mpsc::Sender,
    time::{Duration, Instant},
};

use tray_icon::{
    Icon, TrayIcon, TrayIconBuilder,
    menu::{Menu, MenuEvent, MenuItem},
};

use crate::{
    config::Mode,
    journal,
    platform::autostart,
    profiles::UserInfo,
    statistics::Snapshot,
    worker::{Command, Event, Network, ServerRow, ServerTarget, SubscriptionRow, TcpLatency},
};

mod gpui;
mod palette;
#[cfg(windows)]
mod windows_instance;

const TITLE: &str = concat!("Forby ", env!("CARGO_PKG_VERSION"));
const MODES: [Mode; 3] = [Mode::Proxy, Mode::Tun, Mode::TunProxy];

pub fn run(login: bool) {
    let enabled = autostart::enabled();
    if login && matches!(enabled, Ok(false)) {
        return;
    }
    gpui::run(login, enabled);
}

enum Action {
    Import(String),
    Refresh,
    RefreshSelected,
    Ping,
    PingServer(ServerTarget),
    CheckServer(ServerTarget),
    Remove {
        revision: u64,
        subscription: usize,
    },
    RemoveConfirmed {
        revision: u64,
        row: usize,
    },
    SelectRow {
        revision: u64,
        list: List,
        row: usize,
    },
    SetMode {
        mode: Mode,
    },
    Toggle,
    SwitchSelected,
    DismissFeedback,
    Navigate(Page),
    SetAutostart(bool),
    SetStartupPing(bool),
    SetPingType(crate::profiles::PingType),
    SetAppearance(crate::profiles::Appearance),
    ResetStatistics,
    ResetStatisticsConfirmed,
    StopZapret,
    Journal,
    Reset,
    ResetConfirmed {
        revision: u64,
    },
    Show,
    Close,
    Exit,
    Worker(Event),
}

enum Effect {
    Show,
    Hide,
    Alert(String),
    Confirm {
        message: String,
        detail: Option<&'static str>,
        label: &'static str,
        action: Box<Action>,
    },
    Exit(Option<String>),
}

#[derive(Clone, Copy, PartialEq, Eq)]
struct ConnectionTarget {
    revision: u64,
    row: usize,
    mode: Mode,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum ConnectionRequest {
    Connect(ConnectionTarget),
    Disconnect,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum List {
    Subscriptions,
    Servers(usize),
}

impl List {
    fn len(self, state: &State) -> usize {
        match self {
            Self::Subscriptions => state.subscriptions.len(),
            Self::Servers(index) => state
                .subscriptions
                .get(index)
                .map_or(0, |sub| sub.servers.len()),
        }
    }

    fn label(self, state: &State, row: usize) -> Option<&str> {
        match self {
            Self::Subscriptions => state.subscriptions.get(row).map(|sub| sub.title.as_str()),
            Self::Servers(index) => state
                .subscriptions
                .get(index)?
                .servers
                .get(row)
                .map(|server| server.name.as_str()),
        }
    }

    fn selected(self, state: &State) -> Option<usize> {
        let (subscription, server) = state.selection?;
        Some(match self {
            Self::Subscriptions => subscription,
            Self::Servers(_) => server,
        })
    }
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum ConnectionStatus {
    Offline,
    Pending(&'static str),
    Online,
    Error(&'static str),
}

impl ConnectionStatus {
    fn label(self) -> &'static str {
        match self {
            Self::Offline => "Отключено",
            Self::Online => "Подключено",
            Self::Pending(message) | Self::Error(message) => message,
        }
    }
}

#[derive(Clone, Copy, Default, PartialEq, Eq, Debug)]
enum Page {
    #[default]
    Connection,
    Subscriptions,
    Statistics,
    Settings,
}

// Freshness is a display hint. Neither result determines whether a profile may connect.
const MEASUREMENT_AGE: Duration = Duration::from_secs(10 * 60);

struct State {
    appearance: crate::profiles::Appearance,
    autostart: bool,
    startup_ping: bool,
    ping_type: crate::profiles::PingType,
    page: Page,
    statistics_from_settings: bool,
    measured_at: HashMap<ServerTarget, Instant>,
    feedback: Option<(String, bool)>,
    worker_lost: bool,
    importing: bool,
    removing: bool,
    statistics: Snapshot,
    resetting: bool,
    subscriptions: Vec<SubscriptionRow>,
    selection: Option<(usize, usize)>,
    revision: u64,
    mode: Mode,
    network: Network,
    connection_request: Option<ConnectionRequest>,
    want_online: bool,
    connection_error: Option<&'static str>,
    busy: bool,
    pinging: bool,
    ping_target: Option<ServerTarget>,
    connections: Option<usize>,
    closing: bool,
}

impl Default for State {
    fn default() -> Self {
        Self {
            appearance: Default::default(),
            autostart: false,
            startup_ping: false,
            ping_type: Default::default(),
            page: Page::Connection,
            statistics_from_settings: false,
            measured_at: HashMap::new(),
            feedback: None,
            worker_lost: false,
            importing: false,
            removing: false,
            statistics: Snapshot::default(),
            resetting: false,
            subscriptions: Vec::new(),
            selection: None,
            revision: 0,
            mode: Mode::Proxy,
            network: Network::Offline,
            connection_request: None,
            want_online: false,
            connection_error: None,
            busy: false,
            pinging: false,
            ping_target: None,
            connections: None,
            closing: false,
        }
    }
}

impl State {
    fn back_page(&self) -> Page {
        if self.page == Page::Statistics && self.statistics_from_settings {
            Page::Settings
        } else {
            Page::Connection
        }
    }

    fn list(&self) -> Option<List> {
        self.selection.map(|(index, _)| List::Servers(index))
    }

    fn selected_subscription(&self) -> Option<&SubscriptionRow> {
        let (index, _) = self.selection?;
        self.subscriptions.get(index)
    }

    fn selected_server(&self) -> Option<(ServerTarget, &ServerRow)> {
        let (subscription, row) = self.selection?;
        let server = self.subscriptions.get(subscription)?.servers.get(row)?;
        let target = ServerTarget {
            revision: self.revision,
            subscription,
            row,
        };
        Some((target, server))
    }

    fn profile_row(&self, subscription: usize, server: usize) -> Option<usize> {
        self.subscriptions.get(subscription)?.servers.get(server)?;
        let offset: usize = self.subscriptions[..subscription]
            .iter()
            .map(|sub| sub.servers.len())
            .sum();
        Some(offset + server)
    }

    fn selected_row(&self) -> Option<usize> {
        let (subscription, server) = self.selection?;
        self.profile_row(subscription, server)
    }

    fn next_expiry(&self, now: Instant) -> Option<Duration> {
        self.measured_at
            .values()
            .map(|at| *at + MEASUREMENT_AGE)
            .filter(|deadline| *deadline > now)
            .min()
            .map(|deadline| deadline - now)
    }

    fn stale(&self, measured: Option<Instant>) -> bool {
        measured.is_some_and(|at| at.elapsed() >= MEASUREMENT_AGE)
    }

    fn can_edit(&self) -> bool {
        self.revision != 0 && !self.removing && !self.busy && !self.closing && !self.resetting
    }

    fn target_differs(&self) -> bool {
        matches!((&self.network, self.selected_server()),
            (Network::Online { mode, selection, .. }, Some((_, target)))
                if *mode != self.mode || *selection != target.selection)
    }

    fn can_select(&self) -> bool {
        self.can_edit() && (self.want_online || !self.connection_pending())
    }

    fn can_reset(&self) -> bool {
        self.can_edit() && !self.connection_pending()
    }

    fn set_autostart(&mut self, enabled: bool) -> Option<Effect> {
        if let Err(error) = autostart::set(enabled) {
            self.feedback = Some((error.to_string(), true));
            return None;
        }
        self.autostart = enabled;
        None
    }

    fn can_ping(&self) -> bool {
        if self.pinging {
            return !self.closing && !self.resetting;
        }
        self.can_edit()
            && match self.ping_type {
                crate::profiles::PingType::Tcp => self
                    .subscriptions
                    .iter()
                    .flat_map(|sub| &sub.servers)
                    .any(|server| server.tcp_latency != TcpLatency::Unsupported),
                crate::profiles::PingType::HttpsGet => {
                    self.subscriptions.iter().any(|sub| !sub.servers.is_empty())
                }
            }
    }

    // A single-server ping shows progress only on that row; a full ping covers every row.
    fn checking(&self, target: ServerTarget) -> bool {
        self.pinging && self.ping_target.is_none_or(|checked| checked == target)
    }

    fn begin_server_ping(&mut self, target: ServerTarget) {
        self.pinging = true;
        self.ping_target = Some(target);
        self.measured_at.remove(&target);
        if let Some(server) = self
            .subscriptions
            .get_mut(target.subscription)
            .and_then(|sub| sub.servers.get_mut(target.row))
        {
            server.tcp_latency = TcpLatency::Unmeasured;
        }
    }

    fn can_ping_server(&self, target: ServerTarget) -> bool {
        self.can_edit()
            && !self.pinging
            && self.revision == target.revision
            && self.list() == Some(List::Servers(target.subscription))
            && self
                .subscriptions
                .get(target.subscription)
                .and_then(|sub| sub.servers.get(target.row))
                .is_some_and(|server| {
                    self.ping_type == crate::profiles::PingType::HttpsGet
                        || server.tcp_latency != TcpLatency::Unsupported
                })
    }

    fn can_check_server(&self, target: ServerTarget) -> bool {
        self.can_edit()
            && !self.pinging
            && self.revision == target.revision
            && self
                .subscriptions
                .get(target.subscription)
                .and_then(|sub| sub.servers.get(target.row))
                .is_some()
    }

    fn check_server(&self) -> Option<(ServerTarget, &ServerRow)> {
        if !self.connection_pending()
            && let Network::Online { selection, .. } = &self.network
        {
            for (subscription, sub) in self.subscriptions.iter().enumerate() {
                if let Some((row, server)) = sub
                    .servers
                    .iter()
                    .enumerate()
                    .find(|(_, server)| server.selection == *selection)
                {
                    return Some((
                        ServerTarget {
                            revision: self.revision,
                            subscription,
                            row,
                        },
                        server,
                    ));
                }
            }
        }
        self.selected_server()
    }

    fn can_toggle(&self) -> bool {
        !self.closing
            && !self.resetting
            && (self.want_online
                || !self.connection_pending() && self.can_select() && self.selection.is_some())
    }

    fn toggle_label(&self) -> &'static str {
        match (self.want_online, self.connection_pending()) {
            (false, false)
                if self.connection_error == Some("Не удалось подключиться")
                    && self.selection.is_some() =>
            {
                "Повторить"
            }
            (false, false) => "Подключить",
            (true, false) => "Отключить",
            (true, true) => "Отменить",
            (false, true) => "Отключаем…",
        }
    }

    fn connection_pending(&self) -> bool {
        self.connection_request.is_some()
    }

    fn status(&self) -> ConnectionStatus {
        if self.closing {
            return ConnectionStatus::Pending("Завершение работы…");
        }
        if self.resetting {
            return ConnectionStatus::Pending("Сбрасываем настройки…");
        }
        if self.connection_pending() {
            return ConnectionStatus::Pending(if !self.want_online {
                "Восстанавливаем сеть…"
            } else if matches!(self.network, Network::Online { .. }) {
                "Переподключаемся…"
            } else {
                "Подключаемся…"
            });
        }
        if self.worker_lost {
            return ConnectionStatus::Error("Сеть недоступна");
        }
        if let Some(error) = self.connection_error
            && !matches!(self.network, Network::Online { .. })
        {
            return ConnectionStatus::Error(error);
        }
        match &self.network {
            Network::Offline if self.revision == 0 => {
                ConnectionStatus::Pending("Загрузка профилей…")
            }
            Network::Offline => ConnectionStatus::Offline,
            Network::Online { .. } => ConnectionStatus::Online,
        }
    }

    fn connection_profile(&self) -> Option<(&str, &str)> {
        if !(self.want_online && self.connection_pending())
            && let Network::Online {
                server, outbound, ..
            } = &self.network
        {
            return Some((server, outbound));
        }
        let (_, server) = self.selected_server()?;
        Some((&server.name, &server.outbound))
    }

    fn connection_target(&self) -> Option<ConnectionTarget> {
        Some(ConnectionTarget {
            revision: self.revision,
            row: self.selected_row()?,
            mode: self.mode,
        })
    }

    fn pending_selection_in(&self, subscriptions: &[SubscriptionRow]) -> Option<(usize, usize)> {
        if !self.want_online || !self.connection_pending() {
            return None;
        }
        let (_, previous) = self.selected_server()?;
        let (index, current) = subscriptions.iter().enumerate().find(|(_, sub)| {
            sub.servers
                .first()
                .is_some_and(|server| server.selection.same_subscription(&previous.selection))
        })?;
        let row = current
            .servers
            .iter()
            .position(|server| server.selection == previous.selection)
            .or_else(|| {
                current
                    .servers
                    .iter()
                    .position(|server| server.name == previous.name)
            })
            .unwrap_or(0);
        Some((index, row))
    }

    fn begin_connection(&mut self, request: ConnectionRequest) -> Command {
        self.connection_request = Some(request);
        self.connection_error = None;
        match request {
            ConnectionRequest::Connect(target) => Command::Connect {
                revision: target.revision,
                row: target.row,
                mode: target.mode,
            },
            ConnectionRequest::Disconnect => Command::Disconnect,
        }
    }

    fn changed_target(&mut self, offline_command: Command) -> Option<Command> {
        self.connection_error = None;
        if !self.want_online {
            return Some(offline_command);
        }
        if self.connection_pending() {
            return None;
        }
        let target = self.connection_target()?;
        Some(self.begin_connection(ConnectionRequest::Connect(target)))
    }

    fn finish_connection(&mut self, network: Network, failed: bool) -> Option<Command> {
        if !matches!(network, Network::Online { .. }) {
            self.connections = None;
        }
        self.network = network;
        let completed = self.connection_request.take()?;
        if self.closing {
            return None;
        }
        let online = matches!(self.network, Network::Online { .. });
        if self.want_online {
            if let Some(target) = self.connection_target()
                && completed != ConnectionRequest::Connect(target)
            {
                return Some(self.begin_connection(ConnectionRequest::Connect(target)));
            }
        } else if online && completed != ConnectionRequest::Disconnect {
            return Some(self.begin_connection(ConnectionRequest::Disconnect));
        }
        self.want_online = online;
        self.connection_error = failed.then_some(match completed {
            ConnectionRequest::Connect(_) if online => "Переключение не удалось",
            ConnectionRequest::Connect(_) => "Не удалось подключиться",
            ConnectionRequest::Disconnect => "Ошибка при отключении",
        });
        None
    }

    fn handle(
        &mut self,
        action: Action,
        worker: &Sender<Command>,
        has_tray: bool,
    ) -> Option<Effect> {
        let command = match action {
            Action::Worker(event) => return self.apply(event, worker),
            Action::Show => return Some(Effect::Show),
            _ if self.closing => return None,
            Action::Close if has_tray => return Some(Effect::Hide),
            Action::Close if self.want_online => {
                return Some(Effect::Confirm {
                    message: "Выйти из Forby?".into(),
                    detail: Some("Значок в трее недоступен. При выходе VPN отключится."),
                    label: "Выйти",
                    action: Box::new(Action::Exit),
                });
            }
            Action::Close | Action::Exit => {
                self.closing = true;
                Command::Exit
            }
            _ if self.resetting => return None,
            Action::DismissFeedback => {
                self.feedback = None;
                return None;
            }
            Action::Navigate(page) => {
                if page == Page::Statistics && self.page != page {
                    self.statistics_from_settings = self.page == Page::Settings;
                }
                self.page = page;
                return None;
            }
            Action::ResetStatistics if self.can_reset() => {
                return Some(Effect::Confirm {
                    message: "Сбросить статистику запросов?".into(),
                    detail: Some("Все три счётчика обнулятся. Подключение и настройки сохранятся."),
                    label: "Сбросить",
                    action: Box::new(Action::ResetStatisticsConfirmed),
                });
            }
            Action::ResetStatisticsConfirmed if self.can_reset() => Command::ResetStatistics,
            Action::StopZapret => Command::StopZapret,
            Action::Journal => {
                if let Err(error) = journal::open() {
                    self.feedback = Some((error.to_string(), true));
                }
                return None;
            }
            Action::SetAutostart(enabled) => return self.set_autostart(enabled),
            Action::SetStartupPing(enabled) => Command::SetStartupPing(enabled),
            Action::SetPingType(ping_type) => Command::SetPingType(ping_type),
            Action::SetAppearance(theme) => Command::SetAppearance(theme),
            Action::Reset if self.can_reset() => {
                return Some(Effect::Confirm {
                    message: "Полностью сбросить Forby?".into(),
                    detail: Some(
                        "Forby отключится, удалит подписки, профили, геоданные, статистику и журнал, сбросит настройки и отключит автозапуск. Подписки придётся добавить заново.",
                    ),
                    label: "Сбросить",
                    action: Box::new(Action::ResetConfirmed {
                        revision: self.revision,
                    }),
                });
            }
            Action::ResetConfirmed { revision }
                if self.can_reset() && revision == self.revision =>
            {
                self.resetting = true;
                Command::Reset { revision }
            }
            Action::SwitchSelected
                if self.want_online
                    && self.can_select()
                    && self.target_differs()
                    && !self.connection_pending() =>
            {
                self.begin_connection(ConnectionRequest::Connect(self.connection_target()?))
            }
            Action::SelectRow {
                revision,
                list,
                row,
            } if self.can_select()
                && revision == self.revision
                && (list == List::Subscriptions || Some(list) == self.list()) =>
            {
                let (subscription, server) = match list {
                    List::Subscriptions => {
                        self.profile_row(row, 0)?;
                        self.page = Page::Connection;
                        if self.selection.is_some_and(|(index, _)| index == row) {
                            return None;
                        }
                        (row, 0)
                    }
                    List::Servers(subscription) => (subscription, row),
                };
                let row = self.profile_row(subscription, server)?;
                if self.selection == Some((subscription, server)) {
                    return None;
                }
                self.selection = Some((subscription, server));
                self.changed_target(Command::Select { revision, row })?
            }
            Action::SetMode { mode, .. } if self.can_select() && self.mode != mode => {
                self.mode = mode;
                self.changed_target(Command::SetMode(mode))?
            }
            Action::Import(url) if self.can_edit() => {
                if url.trim().is_empty() {
                    self.feedback = Some((
                        "В буфере нет текста. Скопируйте ссылку на подписку или vless://-ссылку."
                            .into(),
                        true,
                    ));
                    return None;
                }
                self.busy = true;
                self.importing = true;
                self.feedback = None;
                Command::Import(url)
            }
            Action::Refresh if self.can_edit() && !self.subscriptions.is_empty() => {
                self.busy = true;
                self.feedback = None;
                Command::Refresh
            }
            Action::RefreshSelected
                if self.can_edit() && self.selected_subscription().is_some() =>
            {
                let (subscription, _) = self.selection?;
                self.busy = true;
                self.feedback = None;
                Command::RefreshSelected {
                    revision: self.revision,
                    subscription,
                }
            }
            Action::PingServer(target) if self.can_ping_server(target) => {
                self.begin_server_ping(target);
                Command::PingServer(target)
            }
            Action::CheckServer(target) if self.can_check_server(target) => {
                self.begin_server_ping(target);
                Command::CheckServer(target)
            }
            Action::Ping if self.pinging => Command::CancelPing,
            Action::Ping if self.can_ping() => {
                self.pinging = true;
                self.ping_target = None;
                Command::Ping
            }
            Action::Remove {
                revision,
                subscription,
            } if self.can_edit() && revision == self.revision => {
                let sub = self.subscriptions.get(subscription)?;
                let row = self.profile_row(subscription, 0)?;
                let active = matches!(&self.network, Network::Online {selection, ..}
                    if selection.same_subscription(&sub.servers[0].selection));
                return Some(Effect::Confirm {
                    message: format!("Удалить подписку «{}»?", sub.title),
                    detail: Some(if active {
                        "Серверы исчезнут из списка. Текущее подключение продолжит работать до отключения. Для добавления подписки понадобится ссылка."
                    } else {
                        "Серверы исчезнут из списка. Для добавления подписки понадобится ссылка."
                    }),
                    label: "Удалить",
                    action: Box::new(Action::RemoveConfirmed { revision, row }),
                });
            }
            Action::RemoveConfirmed { revision, row }
                if self.can_edit()
                    && revision == self.revision
                    && self
                        .subscriptions
                        .iter()
                        .flat_map(|sub| &sub.servers)
                        .nth(row)
                        .is_some() =>
            {
                self.removing = true;
                Command::Remove { revision, row }
            }
            Action::RemoveConfirmed { .. } | Action::ResetConfirmed { .. } => {
                self.feedback = Some((
                    "Список изменился. Подтвердите действие заново.".into(),
                    true,
                ));
                return None;
            }
            Action::Toggle if self.can_toggle() => {
                if self.want_online {
                    self.want_online = false;
                    if self.connection_pending() {
                        return None;
                    }
                    self.begin_connection(ConnectionRequest::Disconnect)
                } else {
                    let target = self.connection_target()?;
                    self.want_online = true;
                    self.begin_connection(ConnectionRequest::Connect(target))
                }
            }
            _ => return None,
        };
        self.send(command, worker)
    }

    fn send(&mut self, command: Command, worker: &Sender<Command>) -> Option<Effect> {
        if worker.send(command).is_ok() {
            return None;
        }
        let message = "Сетевой процесс недоступен. Перезапустите Forby".to_owned();
        if self.closing {
            return Some(Effect::Exit(Some(message)));
        }
        self.worker_lost = true;
        self.revision = 0;
        self.resetting = false;
        self.busy = false;
        self.pinging = false;
        self.ping_target = None;
        self.measured_at.clear();
        self.connection_request = None;
        self.want_online = false;
        self.connection_error = None;
        self.connections = None;
        self.network = Network::Offline;
        Some(Effect::Alert(message))
    }

    fn apply(&mut self, event: Event, worker: &Sender<Command>) -> Option<Effect> {
        match event {
            Event::Subscriptions {
                revision,
                subscriptions,
                selected,
            } => {
                self.revision = revision;
                self.measured_at.clear();
                self.selection = self.pending_selection_in(&subscriptions).or(selected);
                self.subscriptions = subscriptions;
                if self.selection.is_none() && !self.want_online {
                    self.connection_error = None;
                }
            }
            Event::Busy(busy) => {
                self.busy = busy;
                if !busy {
                    self.importing = false;
                }
            }
            Event::RemovalFinished => self.removing = false,
            Event::Interrupted => {
                self.network = Network::Offline;
                self.connections = None;
                if !self.connection_pending() {
                    self.want_online = false;
                    self.connection_error = Some("Соединение прервано");
                }
            }
            Event::SubscriptionFeedback { message, error } => {
                self.feedback = Some((message, error));
            }
            Event::Statistics(snapshot) => self.statistics = snapshot,
            Event::StartupPing(enabled) => self.startup_ping = enabled,
            Event::PingType(ping_type) => {
                if self.ping_type != ping_type {
                    self.ping_type = ping_type;
                    self.pinging = false;
                    self.ping_target = None;
                    self.measured_at.clear();
                    for server in self
                        .subscriptions
                        .iter_mut()
                        .flat_map(|sub| &mut sub.servers)
                    {
                        server.tcp_latency = TcpLatency::Unmeasured;
                    }
                }
            }
            Event::Appearance(theme) => self.appearance = theme,
            Event::SettingsError(message) => self.feedback = Some((message, true)),
            Event::ResetFinished(error) => {
                self.resetting = false;
                self.page = Page::Connection;
                self.measured_at.clear();
                self.feedback = None;
                if let Some(message) = error {
                    return Some(Effect::Alert(message));
                }
                self.appearance = Default::default();
                if self.autostart {
                    return self.set_autostart(false);
                }
            }
            Event::ZapretRunning(true) if !self.closing => {
                return Some(Effect::Confirm {
                    message: "Закрыть zapret?".into(),
                    detail: Some("В фоне запущен zapret. Он может конфликтовать с VPN."),
                    label: "Закрыть zapret",
                    action: Box::new(Action::StopZapret),
                });
            }
            Event::ZapretRunning(_) => {}
            Event::ZapretStopFinished(Some(message)) => {
                self.feedback = Some((message, true));
            }
            Event::ZapretStopFinished(None) => {}
            Event::ServerPinged { target, latency } => {
                self.pinging = false;
                self.ping_target = None;
                if target.revision == self.revision
                    && let Some(server) = self
                        .subscriptions
                        .get_mut(target.subscription)
                        .and_then(|sub| sub.servers.get_mut(target.row))
                {
                    server.tcp_latency = latency;
                    self.measured_at.insert(target, Instant::now());
                }
            }
            Event::TcpPingStarted => {
                self.pinging = true;
                self.ping_target = None;
                self.measured_at.clear();
                // HTTPS results belong to a profile revision, independently of TCP runs.
                for server in self
                    .subscriptions
                    .iter_mut()
                    .flat_map(|sub| &mut sub.servers)
                {
                    if self.ping_type == crate::profiles::PingType::Tcp
                        && server.tcp_latency == TcpLatency::Unsupported
                    {
                        continue;
                    }
                    server.tcp_latency = TcpLatency::Unmeasured;
                }
            }
            Event::TcpPingRow {
                revision,
                subscription,
                row,
                latency,
            } => {
                if revision == self.revision
                    && let Some(server) = self
                        .subscriptions
                        .get_mut(subscription)
                        .and_then(|sub| sub.servers.get_mut(row))
                {
                    server.tcp_latency = latency;
                    self.measured_at.insert(
                        ServerTarget {
                            revision,
                            subscription,
                            row,
                        },
                        Instant::now(),
                    );
                }
            }
            Event::TcpPingFinished {
                revision,
                latencies,
            } => {
                self.pinging = false;
                self.ping_target = None;
                if revision == self.revision {
                    for (server, latency) in self
                        .subscriptions
                        .iter_mut()
                        .flat_map(|sub| &mut sub.servers)
                        .zip(latencies)
                    {
                        server.tcp_latency = latency;
                    }
                    self.measured_at.clear();
                    let now = Instant::now();
                    let revision = self.revision;
                    for (subscription, sub) in self.subscriptions.iter().enumerate() {
                        for row in 0..sub.servers.len() {
                            self.measured_at.insert(
                                ServerTarget {
                                    revision,
                                    subscription,
                                    row,
                                },
                                now,
                            );
                        }
                    }
                }
            }
            Event::PreferredMode(mode) => self.mode = mode,
            Event::Connections(count) => self.connections = count,
            Event::AutoConnecting => {
                let target = self.connection_target()?;
                self.want_online = true;
                self.connection_request = Some(ConnectionRequest::Connect(target));
            }
            Event::Network(network) => {
                if !self.connection_pending() {
                    self.want_online = matches!(network, Network::Online { .. });
                    if !self.want_online {
                        self.connections = None;
                    }
                    self.network = network;
                    self.connection_error = None;
                }
            }
            Event::ConnectionFinished { network, failed } => {
                let command = self.finish_connection(network, failed)?;
                return self.send(command, worker);
            }
            Event::Exited(error) => return Some(Effect::Exit(error)),
        }
        None
    }
}

fn subscription_expiry(expires_at: Option<u64>, now: u64) -> Option<String> {
    Some(match expires_at? {
        0 => "Бессрочно".into(),
        expiry if expiry <= now => "Срок истёк".into(),
        expiry => {
            let days = (expiry - now).div_ceil(86_400);
            let unit = match (days % 100, days % 10) {
                (11..=14, _) => "дней",
                (_, 1) => "день",
                (_, 2..=4) => "дня",
                _ => "дней",
            };
            format!("{days} {unit}")
        }
    })
}

fn subscription_traffic(info: &UserInfo) -> Option<String> {
    let total = u64::try_from(info.total_bytes?).ok()?;
    if total == 0 {
        return Some("Трафик без лимита".into());
    }
    let used = info.used_bytes.and_then(|used| u64::try_from(used).ok());
    let (label, bytes) = match used {
        Some(used) if used >= total => return Some("Трафик закончился".into()),
        Some(used) => ("Осталось", total - used),
        None => ("Лимит", total),
    };
    let gibibytes = bytes as f64 / (1_u64 << 30) as f64;
    let amount = if bytes > 0 && gibibytes < 0.01 {
        "<0,01".into()
    } else {
        format!("{gibibytes:.2}")
            .trim_end_matches('0')
            .trim_end_matches('.')
            .replace('.', ",")
    };
    Some(format!("{label} {amount} ГиБ"))
}

struct Tray {
    icon: TrayIcon,
    status: std::cell::Cell<Option<ConnectionStatus>>,
    toggle: MenuItem,
    usable: bool,
}

impl Tray {
    fn sync(&self, state: &State) {
        let status = state.status();
        if self.status.replace(Some(status)) != Some(status) {
            let _ = self
                .icon
                .set_tooltip(Some(format!("Forby · {}", status.label())));
        }
        let label = state.toggle_label();
        let enabled = state.can_toggle();
        if self.toggle.text() != label {
            self.toggle.set_text(label);
        }
        if self.toggle.is_enabled() != enabled {
            self.toggle.set_enabled(enabled);
        }
    }
}

fn make_tray(dispatch: impl Fn(Action) + Clone + Send + Sync + 'static) -> Option<Tray> {
    let menu = Menu::new();
    let open = MenuItem::new("Открыть", true, None);
    let toggle = MenuItem::new("Подключить", false, None);
    let exit = MenuItem::new("Выход", true, None);
    menu.append_items(&[&open, &toggle, &exit]).ok()?;
    let open_id = open.id().clone();
    let toggle_id = toggle.id().clone();
    let exit_id = exit.id().clone();
    let callback = dispatch.clone();
    MenuEvent::set_event_handler(Some(std::sync::Arc::new(move |event: MenuEvent| {
        if event.id == open_id {
            callback(Action::Show);
        } else if event.id == toggle_id {
            callback(Action::Toggle);
        } else if event.id == exit_id {
            callback(Action::Exit);
        }
    })));
    #[cfg(windows)]
    {
        use tray_icon::{MouseButton, MouseButtonState, TrayIconEvent};
        TrayIconEvent::set_event_handler(Some(move |event| {
            if matches!(
                event,
                TrayIconEvent::Click {
                    button: MouseButton::Left,
                    button_state: MouseButtonState::Up,
                    ..
                }
            ) {
                dispatch(Action::Show);
            }
        }));
    }
    let icon = TrayIconBuilder::new()
        .with_tooltip("Forby")
        .with_menu(Box::new(menu))
        .with_menu_on_left_click(!cfg!(windows))
        .with_icon(tray_icon()?)
        .build()
        .ok()?;
    #[cfg(target_os = "linux")]
    let usable = std::process::Command::new("gdbus")
        .args([
            "call",
            "--session",
            "--timeout",
            "1",
            "--dest",
            "org.kde.StatusNotifierWatcher",
            "--object-path",
            "/StatusNotifierWatcher",
            "--method",
            "org.freedesktop.DBus.Properties.Get",
            "org.kde.StatusNotifierWatcher",
            "IsStatusNotifierHostRegistered",
        ])
        .output()
        .is_ok_and(|output| {
            output.status.success() && String::from_utf8_lossy(&output.stdout).contains("true")
        });
    #[cfg(not(target_os = "linux"))]
    let usable = true;
    Some(Tray {
        icon,
        status: std::cell::Cell::new(None),
        toggle,
        usable,
    })
}

fn tray_icon() -> Option<Icon> {
    #[cfg(windows)]
    if let Ok(icon) = Icon::from_resource(1, Some((32, 32))) {
        return Some(icon);
    }

    // A compact version of the activity meter for unbundled builds and Unix.
    let mut rgba = vec![0; 16 * 16 * 4];
    for (column, level) in [1, 3, 2, 4].into_iter().enumerate() {
        for row in 0..4 {
            let color = if 4 - row <= level {
                0x29daffu32
            } else {
                0x48515eu32
            };
            let pixel = ((color << 8) | 0xff).to_be_bytes();
            for y in 0..3 {
                for x in 0..3 {
                    let i = ((row * 4 + y) * 16 + column * 4 + x) * 4;
                    rgba[i..i + 4].copy_from_slice(&pixel);
                }
            }
        }
    }
    Icon::from_rgba(rgba, 16, 16).ok()
}

#[cfg(test)]
mod tests {
    use std::sync::mpsc;

    use super::*;
    use crate::profiles::{Profile, ProfileSelection};

    fn server(subscription: &str, name: &str, outbound: &str) -> ServerRow {
        let profile = Profile {
            name: name.into(),
            config: serde_json::json!({ "outbounds": [outbound] }),
        };
        ServerRow {
            name: profile.name.clone(),
            outbound: outbound.into(),
            tcp_latency: TcpLatency::Unmeasured,
            selection: ProfileSelection::new(subscription, &profile),
        }
    }

    fn subscription(names: &[&str]) -> SubscriptionRow {
        SubscriptionRow {
            title: "Тестовая".into(),
            support: None,
            user_info: None,
            servers: names
                .iter()
                .map(|name| server("test", name, "vless"))
                .collect(),
        }
    }

    fn online(name: &str) -> Network {
        Network::Online {
            mode: Mode::Proxy,
            selection: server("test", name, "vless").selection,
            meter: None,
            server: name.into(),
            outbound: "vless".into(),
        }
    }

    #[test]
    fn startup_zapret_offer_closes_it_only_after_confirmation() {
        let (worker, requests) = mpsc::channel();
        let mut state = State::default();
        assert!(state.apply(Event::ZapretRunning(false), &worker).is_none());
        let Some(Effect::Confirm {
            message,
            detail,
            label,
            action,
        }) = state.apply(Event::ZapretRunning(true), &worker)
        else {
            panic!("expected zapret confirmation")
        };
        assert_eq!(message, "Закрыть zapret?");
        assert_eq!(
            detail.as_deref(),
            Some("В фоне запущен zapret. Он может конфликтовать с VPN.")
        );
        assert_eq!(label, "Закрыть zapret");
        assert!(matches!(*action, Action::StopZapret));
        assert!(requests.try_recv().is_err());
        state.handle(*action, &worker, true);
        assert!(matches!(requests.try_recv(), Ok(Command::StopZapret)));
        state.apply(
            Event::ZapretStopFinished(Some("Закрытие zapret отменено".into())),
            &worker,
        );
        assert_eq!(
            state.feedback,
            Some(("Закрытие zapret отменено".into(), true))
        );
    }

    #[test]
    fn statistics_reset_works_without_opening_the_page_and_rechecks_busy_state() {
        let (worker, requests) = mpsc::channel();
        let mut state = State {
            revision: 1,
            ..Default::default()
        };
        state.statistics.counts.proxied = 15;
        assert_ne!(state.page, Page::Statistics);
        let Some(Effect::Confirm { action, .. }) =
            state.handle(Action::ResetStatistics, &worker, true)
        else {
            panic!("expected confirmation")
        };
        state.busy = true;
        state.handle(*action, &worker, true);
        assert!(requests.try_recv().is_err());
        assert!(
            state
                .handle(Action::ResetStatistics, &worker, true)
                .is_none()
        );
        state.busy = false;
        state.handle(Action::ResetStatisticsConfirmed, &worker, true);
        assert!(matches!(requests.try_recv(), Ok(Command::ResetStatistics)));
    }

    #[test]
    fn statistics_reset_requires_confirmation_and_preserves_connection() {
        let (worker, requests) = mpsc::channel();
        let mut state = State {
            revision: 1,
            network: online("Первый"),
            want_online: true,
            ..Default::default()
        };
        state.handle(Action::Navigate(Page::Statistics), &worker, true);
        let mut snapshot = Snapshot::default();
        snapshot.counts.direct = 10;
        state.apply(Event::Statistics(snapshot), &worker);
        let Some(Effect::Confirm { action, .. }) =
            state.handle(Action::ResetStatistics, &worker, true)
        else {
            panic!("expected confirmation")
        };
        assert!(requests.try_recv().is_err());
        state.handle(*action, &worker, true);
        assert!(matches!(requests.try_recv(), Ok(Command::ResetStatistics)));
        assert_eq!(state.statistics.counts.total(), 10);
        state.apply(Event::Statistics(Snapshot::default()), &worker);
        assert_eq!(state.statistics.counts.total(), 0);
        assert_eq!(state.page, Page::Statistics);
        assert_eq!(state.status(), ConnectionStatus::Online);
        assert!(requests.try_recv().is_err());
    }

    #[test]
    fn online_selection_reconnects_only_when_the_target_changes() {
        let (worker, requests) = mpsc::channel();
        let mut state = State {
            subscriptions: vec![
                subscription(&["Первый", "Второй"]),
                subscription(&["Третий"]),
            ],
            revision: 1,
            selection: Some((0, 0)),
            want_online: true,
            network: online("Первый"),
            ..State::default()
        };
        assert!(state.can_select());
        state.handle(Action::SetMode { mode: Mode::Proxy }, &worker, true);
        state.handle(
            Action::SelectRow {
                revision: 1,
                list: List::Servers(0),
                row: 0,
            },
            &worker,
            true,
        );
        assert!(requests.try_recv().is_err());
        state.handle(
            Action::SelectRow {
                revision: 1,
                list: List::Subscriptions,
                row: 1,
            },
            &worker,
            true,
        );
        assert!(matches!(
            requests.try_recv(),
            Ok(Command::Connect {
                row: 2,
                mode: Mode::Proxy,
                ..
            })
        ));
        assert!(state.can_select());
        assert!(!state.can_reset());
        state.handle(Action::Toggle, &worker, true);
        assert!(!state.can_select());
    }

    #[test]
    fn reset_requires_current_confirmation_and_blocks_reconnection_until_done() {
        let (worker, requests) = mpsc::channel();
        let mut state = State {
            subscriptions: vec![subscription(&["Первый"])],
            revision: 1,
            selection: Some((0, 0)),
            want_online: true,
            network: online("Первый"),
            ..State::default()
        };
        let Some(Effect::Confirm { action, .. }) = state.handle(Action::Reset, &worker, true)
        else {
            panic!("Нужно подтверждение сброса");
        };
        state.revision += 1;
        state.handle(*action, &worker, true);
        assert!(requests.try_recv().is_err());
        state.handle(Action::ResetConfirmed { revision: 2 }, &worker, true);
        assert!(matches!(
            requests.try_recv(),
            Ok(Command::Reset { revision: 2 })
        ));
        assert!(!state.can_toggle() && !state.can_edit() && !state.can_reset());
        state.handle(Action::Toggle, &worker, true);
        assert!(requests.try_recv().is_err());
        state.apply(Event::Network(Network::Offline), &worker);
        state.apply(
            Event::Subscriptions {
                revision: 3,
                subscriptions: vec![],
                selected: None,
            },
            &worker,
        );
        state.apply(Event::ResetFinished(None), &worker);
        assert!(state.can_edit() && !state.can_toggle());
        assert_eq!(state.status(), ConnectionStatus::Offline);
    }

    #[test]
    fn switches_to_the_latest_server_and_mode_after_the_in_flight_connection() {
        let (worker, requests) = mpsc::channel();
        let mut state = State {
            subscriptions: vec![subscription(&["Первый", "Второй", "Третий"])],
            revision: 1,
            selection: Some((0, 0)),
            want_online: true,
            network: online("Первый"),
            ..State::default()
        };
        state.handle(Action::SetMode { mode: Mode::Tun }, &worker, true);
        assert!(matches!(
            requests.try_recv(),
            Ok(Command::Connect {
                revision: 1,
                row: 0,
                mode: Mode::Tun
            })
        ));
        assert_eq!(
            state.status(),
            ConnectionStatus::Pending("Переподключаемся…")
        );
        for row in [1, 2] {
            state.handle(
                Action::SelectRow {
                    revision: 1,
                    list: List::Servers(0),
                    row,
                },
                &worker,
                true,
            );
        }
        state.handle(
            Action::SetMode {
                mode: Mode::TunProxy,
            },
            &worker,
            true,
        );
        assert!(requests.try_recv().is_err());
        assert_eq!(state.connection_profile(), Some(("Третий", "vless")));
        state.apply(
            Event::Subscriptions {
                revision: 2,
                subscriptions: vec![subscription(&["Третий", "Первый", "Второй"])],
                selected: Some((0, 1)),
            },
            &worker,
        );
        state.apply(
            Event::ConnectionFinished {
                network: online("Первый"),
                failed: false,
            },
            &worker,
        );
        assert!(matches!(
            requests.try_recv(),
            Ok(Command::Connect {
                revision: 2,
                row: 0,
                mode: Mode::TunProxy
            })
        ));
        state.apply(
            Event::ConnectionFinished {
                network: online("Третий"),
                failed: false,
            },
            &worker,
        );
        assert!(requests.try_recv().is_err());
        assert_eq!(state.connection_profile(), Some(("Третий", "vless")));
        assert_eq!(state.status(), ConnectionStatus::Online);
    }

    #[test]
    fn cancelling_a_switch_stops_the_session_and_a_failed_start_does_not_retry_itself() {
        let (worker, requests) = mpsc::channel();
        let mut state = State {
            subscriptions: vec![subscription(&["Первый", "Второй"])],
            revision: 1,
            selection: Some((0, 0)),
            want_online: true,
            network: online("Первый"),
            ..State::default()
        };
        state.handle(
            Action::SelectRow {
                revision: 1,
                list: List::Servers(0),
                row: 1,
            },
            &worker,
            true,
        );
        assert!(matches!(
            requests.try_recv(),
            Ok(Command::Connect { row: 1, .. })
        ));
        state.handle(Action::Toggle, &worker, true);
        assert!(requests.try_recv().is_err());
        state.apply(
            Event::ConnectionFinished {
                network: online("Второй"),
                failed: false,
            },
            &worker,
        );
        assert!(matches!(requests.try_recv(), Ok(Command::Disconnect)));
        state.apply(
            Event::ConnectionFinished {
                network: Network::Offline,
                failed: false,
            },
            &worker,
        );
        assert!(requests.try_recv().is_err());

        state.handle(Action::Toggle, &worker, true);
        assert!(matches!(
            requests.try_recv(),
            Ok(Command::Connect { row: 1, .. })
        ));
        state.apply(
            Event::ConnectionFinished {
                network: Network::Offline,
                failed: true,
            },
            &worker,
        );
        assert_eq!(
            state.status(),
            ConnectionStatus::Error("Не удалось подключиться")
        );
        assert_eq!(state.toggle_label(), "Повторить");
        assert!(requests.try_recv().is_err());
    }

    #[test]
    fn empty_clipboard_gives_feedback_without_starting_import() {
        let (worker, requests) = mpsc::channel();
        let mut state = State {
            revision: 1,
            ..State::default()
        };
        state.handle(Action::Import("  ".into()), &worker, false);
        assert!(matches!(state.feedback, Some((_, true))));
        assert!(!state.busy);
        assert!(requests.try_recv().is_err());
    }

    #[test]
    fn expiry_skips_stale_rows_and_stops_after_the_last_result() {
        let mut state = State::default();
        let now = Instant::now();
        let later = Duration::from_secs(3);
        assert_eq!(state.next_expiry(now), None);
        for (row, at) in [now, now + later].into_iter().enumerate() {
            state.measured_at.insert(
                ServerTarget {
                    revision: 1,
                    subscription: 0,
                    row,
                },
                at,
            );
        }
        assert_eq!(state.next_expiry(now), Some(MEASUREMENT_AGE));
        assert_eq!(state.next_expiry(now + MEASUREMENT_AGE), Some(later));
        assert_eq!(state.next_expiry(now + MEASUREMENT_AGE + later), None);
    }

    #[test]
    fn server_ping_uses_selected_type_and_updates_only_the_target_row() {
        let (worker, requests) = mpsc::channel();
        let mut state = State {
            subscriptions: vec![subscription(&["Один"]), subscription(&["Два", "Три"])],
            revision: 3,
            selection: Some((1, 0)),
            want_online: true,
            network: online("Два"),
            ..State::default()
        };
        let target = ServerTarget {
            revision: 3,
            subscription: 1,
            row: 1,
        };
        state.subscriptions[1].servers[1].tcp_latency = TcpLatency::Measured(40);
        state.handle(Action::PingServer(target), &worker, true);
        state.handle(Action::PingServer(target), &worker, true);
        assert!(matches!(requests.try_recv(), Ok(Command::PingServer(t)) if t == target));
        assert!(requests.try_recv().is_err());
        assert_eq!(state.selection, Some((1, 0)));
        assert!(state.want_online && !state.connection_pending());
        assert!(state.pinging);
        assert_eq!(
            state.subscriptions[1].servers[1].tcp_latency,
            TcpLatency::Unmeasured
        );
        state.apply(
            Event::ServerPinged {
                target,
                latency: TcpLatency::Measured(87),
            },
            &worker,
        );
        assert!(!state.pinging);
        assert_eq!(
            state.subscriptions[1].servers[1].tcp_latency,
            TcpLatency::Measured(87)
        );
        assert_eq!(
            state.subscriptions[1].servers[0].tcp_latency,
            TcpLatency::Unmeasured
        );
        assert!(state.can_ping_server(target));
        state.apply(Event::TcpPingStarted, &worker);
        assert_eq!(
            state.subscriptions[1].servers[1].tcp_latency,
            TcpLatency::Unmeasured
        );
        state.apply(
            Event::TcpPingFinished {
                revision: 3,
                latencies: vec![TcpLatency::Measured(5); 3],
            },
            &worker,
        );
        assert_eq!(
            state.subscriptions[1].servers[1].tcp_latency,
            TcpLatency::Measured(5)
        );
    }

    #[test]
    fn single_server_ping_marks_only_the_target_row_as_checking() {
        let (worker, _requests) = mpsc::channel();
        let mut state = State {
            subscriptions: vec![subscription(&["Один", "Два"])],
            revision: 1,
            selection: Some((0, 0)),
            ..State::default()
        };
        let target = ServerTarget {
            revision: 1,
            subscription: 0,
            row: 1,
        };
        state.handle(Action::PingServer(target), &worker, true);
        assert!(state.checking(target));
        assert!(!state.checking(ServerTarget { row: 0, ..target }));
        state.apply(
            Event::ServerPinged {
                target,
                latency: TcpLatency::Unmeasured,
            },
            &worker,
        );
        assert!(!state.checking(target));
        state.handle(Action::Ping, &worker, true);
        assert!(state.checking(target));
        assert!(state.checking(ServerTarget { row: 0, ..target }));
    }

    #[test]
    fn connection_check_always_uses_https_for_the_active_or_selected_server() {
        let (worker, requests) = mpsc::channel();
        let mut state = State {
            subscriptions: vec![subscription(&["Один", "Два"])],
            revision: 1,
            selection: Some((0, 1)),
            network: online("Один"),
            ..State::default()
        };
        state.subscriptions[0].servers[0].tcp_latency = TcpLatency::Unsupported;
        let active = ServerTarget {
            revision: 1,
            subscription: 0,
            row: 0,
        };
        assert_eq!(state.check_server().unwrap().0, active);
        assert!(state.can_check_server(active));
        state.handle(Action::CheckServer(active), &worker, false);
        assert!(matches!(
            requests.try_recv(),
            Ok(Command::CheckServer(target)) if target == active
        ));
        assert!(state.pinging && state.ping_target == Some(active));

        state.network = Network::Offline;
        state.pinging = false;
        let selected = ServerTarget { row: 1, ..active };
        assert_eq!(state.check_server().unwrap().0, selected);
    }

    #[test]
    fn tcp_unsupported_server_can_only_be_pinged_over_https() {
        let (worker, requests) = mpsc::channel();
        let mut state = State {
            subscriptions: vec![subscription(&["Первый"])],
            revision: 1,
            selection: Some((0, 0)),
            ..State::default()
        };
        let target = ServerTarget {
            revision: 1,
            subscription: 0,
            row: 0,
        };
        state.subscriptions[0].servers[0].tcp_latency = TcpLatency::Unsupported;
        assert!(!state.can_ping_server(target));
        state.handle(Action::PingServer(target), &worker, true);
        assert!(requests.try_recv().is_err());
        state.ping_type = crate::profiles::PingType::HttpsGet;
        assert!(state.can_ping_server(target));
        state.handle(Action::PingServer(target), &worker, true);
        assert!(matches!(requests.try_recv(), Ok(Command::PingServer(t)) if t == target));
    }

    #[test]
    fn refreshed_rows_ignore_old_server_pings_and_menu_actions() {
        let (worker, requests) = mpsc::channel();
        let mut state = State {
            subscriptions: vec![subscription(&["Один"])],
            revision: 1,
            selection: Some((0, 0)),
            ..State::default()
        };
        let target = ServerTarget {
            revision: 1,
            subscription: 0,
            row: 0,
        };
        state.handle(Action::PingServer(target), &worker, true);
        assert!(matches!(requests.try_recv(), Ok(Command::PingServer(_))));
        state.apply(
            Event::Subscriptions {
                revision: 2,
                subscriptions: vec![subscription(&["Два"])],
                selected: Some((0, 0)),
            },
            &worker,
        );
        state.apply(
            Event::ServerPinged {
                target,
                latency: TcpLatency::Measured(10),
            },
            &worker,
        );
        state.handle(Action::PingServer(target), &worker, true);
        assert!(state.measured_at.is_empty());
        assert!(!state.pinging);
        assert!(requests.try_recv().is_err());
    }

    #[test]
    fn repeated_ping_cancels_the_check_and_results_follow_the_published_subscription_order() {
        let mut state = State {
            subscriptions: ["Первая", "Вторая"]
                .into_iter()
                .map(|name| SubscriptionRow {
                    title: name.into(),
                    support: None,
                    user_info: None,
                    servers: vec![server(name, name, "vless")],
                })
                .collect(),
            revision: 2,
            ..State::default()
        };
        let (worker, requests) = mpsc::channel();
        state.handle(Action::Ping, &worker, true);
        assert!(state.can_ping());
        state.handle(Action::Ping, &worker, true);
        assert!(matches!(requests.try_recv(), Ok(Command::Ping)));
        assert!(matches!(requests.try_recv(), Ok(Command::CancelPing)));
        assert!(requests.try_recv().is_err());
        state.apply(
            Event::TcpPingFinished {
                revision: 1,
                latencies: vec![TcpLatency::Measured(100)],
            },
            &worker,
        );
        assert_eq!(
            state.subscriptions[0].servers[0].tcp_latency,
            TcpLatency::Unmeasured
        );
        state.apply(
            Event::TcpPingFinished {
                revision: 2,
                latencies: vec![TcpLatency::Unreachable, TcpLatency::Measured(12)],
            },
            &worker,
        );
        assert_eq!(
            state.subscriptions[0].servers[0].tcp_latency,
            TcpLatency::Unreachable
        );
        assert_eq!(
            state.subscriptions[1].servers[0].tcp_latency,
            TcpLatency::Measured(12)
        );
        assert!(state.can_ping());
        state.handle(Action::Ping, &worker, true);
        assert!(matches!(requests.try_recv(), Ok(Command::Ping)));
    }

    #[test]
    fn startup_ping_can_be_stopped_while_busy() {
        let (worker, requests) = mpsc::channel();
        let mut state = State::default();
        state.apply(Event::TcpPingStarted, &worker);
        state.apply(Event::Busy(true), &worker);
        assert!(state.can_ping());
        state.handle(Action::Ping, &worker, true);
        assert!(matches!(requests.try_recv(), Ok(Command::CancelPing)));
    }

    #[test]
    fn switching_ping_type_clears_latencies_and_stops_the_running_ping() {
        let (worker, _requests) = mpsc::channel();
        let mut state = State {
            subscriptions: vec![subscription(&["Первый"])],
            revision: 1,
            ..Default::default()
        };
        let target = ServerTarget {
            revision: 1,
            subscription: 0,
            row: 0,
        };
        state.subscriptions[0].servers[0].tcp_latency = TcpLatency::Measured(40);
        state.measured_at.insert(target, Instant::now());
        state.pinging = true;
        state.apply(
            Event::PingType(crate::profiles::PingType::HttpsGet),
            &worker,
        );
        assert!(state.ping_type == crate::profiles::PingType::HttpsGet);
        assert!(!state.pinging && state.measured_at.is_empty());
        assert_eq!(
            state.subscriptions[0].servers[0].tcp_latency,
            TcpLatency::Unmeasured
        );
        state.subscriptions[0].servers[0].tcp_latency = TcpLatency::Unsupported;
        state.apply(Event::TcpPingStarted, &worker);
        assert_eq!(
            state.subscriptions[0].servers[0].tcp_latency,
            TcpLatency::Unmeasured
        );
        state.apply(Event::PingType(crate::profiles::PingType::Tcp), &worker);
        state.subscriptions[0].servers[0].tcp_latency = TcpLatency::Unsupported;
        state.apply(Event::TcpPingStarted, &worker);
        assert_eq!(
            state.subscriptions[0].servers[0].tcp_latency,
            TcpLatency::Unsupported
        );
    }

    #[test]
    fn login_tracks_the_saved_target_without_sending_a_second_connect() {
        let (worker, requests) = mpsc::channel();
        let mut state = State::default();
        state.apply(Event::PreferredMode(Mode::TunProxy), &worker);
        state.apply(
            Event::Subscriptions {
                revision: 1,
                subscriptions: vec![
                    subscription(&["Первый"]),
                    subscription(&["Второй", "Третий"]),
                ],
                selected: Some((1, 1)),
            },
            &worker,
        );
        assert!(!state.want_online);
        state.apply(Event::AutoConnecting, &worker);
        assert!(state.want_online);
        assert!(matches!(
            state.connection_request,
            Some(ConnectionRequest::Connect(ConnectionTarget {
                revision: 1,
                row: 2,
                mode: Mode::TunProxy
            }))
        ));
        state.apply(
            Event::ConnectionFinished {
                network: online("Третий"),
                failed: false,
            },
            &worker,
        );
        assert_eq!(state.status(), ConnectionStatus::Online);
        assert!(requests.try_recv().is_err());
    }

    #[test]
    fn switches_to_servers_from_the_selected_subscription() {
        let mut state = State::default();
        let (worker, requests) = mpsc::channel();
        state.apply(
            Event::Subscriptions {
                revision: 1,
                subscriptions: vec![
                    SubscriptionRow {
                        title: "Первая".into(),
                        support: None,
                        user_info: None,
                        servers: vec![
                            server("first", "Первый", "vless tcp reality"),
                            server("first", "Второй", ""),
                        ],
                    },
                    SubscriptionRow {
                        title: "Вторая".into(),
                        support: Some("https://example.test/support".into()),
                        user_info: Some(UserInfo {
                            total_bytes: Some(0),
                            ..UserInfo::default()
                        }),
                        servers: vec![
                            server("second", "Третий", "vless ws tls"),
                            server("second", "Четвёртый", ""),
                        ],
                    },
                ],
                selected: Some((0, 0)),
            },
            &worker,
        );
        let first_subscription = state.selected_subscription().unwrap();
        assert_eq!(first_subscription.title, "Первая");
        assert_eq!(first_subscription.support, None);
        let first = state.list().unwrap();
        assert_eq!(first.len(&state), 2);
        assert_eq!(first.label(&state, 0), Some("Первый"));
        assert_eq!(
            state.connection_profile(),
            Some(("Первый", "vless tcp reality"))
        );

        state.handle(
            Action::SelectRow {
                revision: 1,
                list: List::Subscriptions,
                row: 1,
            },
            &worker,
            true,
        );
        // A server click queued before the menu selection must not switch back.
        state.handle(
            Action::SelectRow {
                revision: 1,
                list: first,
                row: 1,
            },
            &worker,
            true,
        );
        let second_subscription = state.selected_subscription().unwrap();
        assert_eq!(second_subscription.title, "Вторая");
        assert_eq!(
            second_subscription.support.as_deref(),
            Some("https://example.test/support")
        );
        assert_eq!(
            second_subscription
                .user_info
                .as_ref()
                .and_then(subscription_traffic)
                .as_deref(),
            Some("Трафик без лимита")
        );
        let second = state.list().unwrap();
        assert_eq!(second.len(&state), 2);
        assert_eq!(second.label(&state, 0), Some("Третий"));
        assert_eq!(state.connection_profile(), Some(("Третий", "vless ws tls")));
        assert!(matches!(
            requests.try_recv(),
            Ok(Command::Select {
                revision: 1,
                row: 2
            })
        ));

        state.handle(Action::Toggle, &worker, true);
        assert!(matches!(
            requests.try_recv(),
            Ok(Command::Connect {
                revision: 1,
                row: 2,
                mode: Mode::Proxy
            })
        ));
    }

    #[test]
    fn subscription_summary_distinguishes_remaining_empty_and_unknown_values() {
        let now = 1_800_000_000;
        assert_eq!(subscription_expiry(None, now), None);
        assert_eq!(
            subscription_expiry(Some(0), now).as_deref(),
            Some("Бессрочно")
        );
        assert_eq!(
            subscription_expiry(Some(now), now).as_deref(),
            Some("Срок истёк")
        );
        assert_eq!(
            subscription_expiry(Some(now + 86_401), now).as_deref(),
            Some("2 дня")
        );

        const GIB: i64 = 1 << 30;
        let mut info = UserInfo::default();
        assert_eq!(subscription_traffic(&info), None);
        info.total_bytes = Some(10 * GIB);
        assert_eq!(subscription_traffic(&info).as_deref(), Some("Лимит 10 ГиБ"));
        info.used_bytes = Some(8 * GIB + GIB / 2);
        assert_eq!(
            subscription_traffic(&info).as_deref(),
            Some("Осталось 1,5 ГиБ")
        );
        info.used_bytes = Some(11 * GIB);
        assert_eq!(
            subscription_traffic(&info).as_deref(),
            Some("Трафик закончился")
        );
    }

    #[test]
    fn failed_switch_keeps_actual_session_and_has_explicit_retry() {
        let (worker, requests) = mpsc::channel();
        let mut state = State {
            revision: 1,
            subscriptions: vec![subscription(&["A", "B"])],
            selection: Some((0, 0)),
            network: online("A"),
            want_online: true,
            ..State::default()
        };
        state.handle(
            Action::SelectRow {
                revision: 1,
                list: List::Servers(0),
                row: 1,
            },
            &worker,
            true,
        );
        assert!(matches!(
            requests.try_recv(),
            Ok(Command::Connect { row: 1, .. })
        ));
        state.apply(
            Event::ConnectionFinished {
                network: online("A"),
                failed: true,
            },
            &worker,
        );
        assert_eq!(state.status(), ConnectionStatus::Online);
        assert_eq!(state.connection_profile(), Some(("A", "vless")));
        assert_eq!(state.toggle_label(), "Отключить");
        assert!(state.target_differs());
        state.handle(Action::SwitchSelected, &worker, true);
        assert!(matches!(
            requests.try_recv(),
            Ok(Command::Connect { row: 1, .. })
        ));
        state.apply(
            Event::ConnectionFinished {
                network: online("B"),
                failed: false,
            },
            &worker,
        );
        assert!(!state.target_differs());
        assert_eq!(state.connection_error, None);
    }

    #[test]
    fn removing_last_subscription_keeps_disconnect_available() {
        let (worker, requests) = mpsc::channel();
        let mut state = State {
            network: online("A"),
            want_online: true,
            ..Default::default()
        };
        state.apply(
            Event::Subscriptions {
                revision: 2,
                subscriptions: vec![],
                selected: None,
            },
            &worker,
        );
        assert!(state.can_toggle());
        assert_eq!(state.connection_profile(), Some(("A", "vless")));
        state.handle(Action::Toggle, &worker, true);
        assert!(matches!(requests.try_recv(), Ok(Command::Disconnect)));
    }

    #[test]
    fn statistics_returns_to_origin_and_settings_errors_are_non_modal() {
        let (worker, requests) = mpsc::channel();
        let mut state = State::default();
        for origin in [Page::Settings, Page::Connection] {
            state.handle(Action::Navigate(origin), &worker, true);
            state.handle(Action::Navigate(Page::Statistics), &worker, true);
            assert_eq!(state.back_page(), origin);
            state.handle(Action::Navigate(state.back_page()), &worker, true);
            assert_eq!(state.page, origin);
            assert!(
                state
                    .apply(Event::SettingsError("Ошибка сохранения".into()), &worker)
                    .is_none()
            );
            assert_eq!(state.feedback, Some(("Ошибка сохранения".into(), true)));
            state.handle(Action::DismissFeedback, &worker, true);
            assert!(state.feedback.is_none());
        }
        assert!(requests.try_recv().is_err());
    }

    #[test]
    fn page_and_errors_are_independent_of_network_commands() {
        let (worker, requests) = mpsc::channel();
        let mut state = State {
            revision: 1,
            network: online("A"),
            want_online: true,
            ..Default::default()
        };
        state.handle(Action::Navigate(Page::Statistics), &worker, true);
        state.handle(Action::Navigate(Page::Connection), &worker, true);
        assert_eq!(state.page, Page::Connection);
        state.apply(
            Event::SubscriptionFeedback {
                message: "Обновлено: 1 из 2".into(),
                error: true,
            },
            &worker,
        );
        assert_eq!(state.status(), ConnectionStatus::Online);
        state.handle(Action::DismissFeedback, &worker, true);
        assert!(state.feedback.is_none());
        state.apply(Event::Interrupted, &worker);
        assert_eq!(
            state.status(),
            ConnectionStatus::Error("Соединение прервано")
        );
        assert_eq!(state.page, Page::Connection);
        assert!(!state.want_online);
        assert!(requests.try_recv().is_err());
    }

    #[test]
    fn appearance_changes_only_after_save_and_returns_to_dark_on_reset() {
        use crate::profiles::Appearance;
        let (worker, requests) = mpsc::channel();
        let mut state = State {
            revision: 1,
            ..Default::default()
        };
        state.handle(Action::SetAppearance(Appearance::System), &worker, true);
        assert_eq!(state.appearance, Appearance::Dark);
        assert!(matches!(
            requests.try_recv(),
            Ok(Command::SetAppearance(Appearance::System))
        ));
        state.apply(Event::Appearance(Appearance::System), &worker);
        assert_eq!(state.appearance, Appearance::System);
        state.apply(Event::ResetFinished(None), &worker);
        assert_eq!(state.appearance, Appearance::Dark);
    }

    #[test]
    fn closing_to_tray_keeps_the_connection_until_exit() {
        let mut state = State {
            network: Network::Online {
                mode: Mode::Proxy,
                selection: server("test", "Профиль", "vless tcp reality").selection,
                meter: None,
                server: "Профиль".into(),
                outbound: "vless tcp reality".into(),
            },
            want_online: true,
            ..State::default()
        };
        let (worker, requests) = mpsc::channel();
        assert!(matches!(
            state.handle(Action::Close, &worker, true),
            Some(Effect::Hide)
        ));
        assert!(matches!(state.network, Network::Online { .. }));
        assert!(requests.try_recv().is_err());
        assert!(state.handle(Action::Exit, &worker, true).is_none());
        assert!(matches!(requests.try_recv(), Ok(Command::Exit)));
    }

    #[test]
    fn changing_pages_never_connects_and_subscription_choice_returns_to_servers() {
        let (worker, requests) = mpsc::channel();
        let mut state = State {
            revision: 1,
            subscriptions: vec![subscription(&["A", "B"]), subscription(&["C"])],
            selection: Some((0, 1)),
            ..Default::default()
        };
        for page in [
            Page::Settings,
            Page::Statistics,
            Page::Connection,
            Page::Subscriptions,
        ] {
            state.handle(Action::Navigate(page), &worker, true);
            assert_eq!(state.page, page);
            assert_eq!(state.selection, Some((0, 1)));
        }
        assert!(requests.try_recv().is_err());
        state.handle(
            Action::SelectRow {
                revision: 1,
                list: List::Subscriptions,
                row: 1,
            },
            &worker,
            true,
        );
        assert_eq!(state.page, Page::Connection);
        assert_eq!(state.selection, Some((1, 0)));
        assert!(matches!(
            requests.try_recv(),
            Ok(Command::Select {
                revision: 1,
                row: 2
            })
        ));
        assert!(requests.try_recv().is_err());
    }

    #[test]
    fn removing_another_subscription_does_not_switch_servers() {
        let (worker, requests) = mpsc::channel();
        let mut state = State {
            revision: 4,
            subscriptions: vec![subscription(&["A", "B"]), subscription(&["C"])],
            selection: Some((0, 1)),
            ..Default::default()
        };
        let Some(Effect::Confirm { action, .. }) = state.handle(
            Action::Remove {
                revision: 4,
                subscription: 1,
            },
            &worker,
            true,
        ) else {
            panic!("missing removal confirmation")
        };
        assert!(requests.try_recv().is_err());
        state.handle(*action, &worker, true);
        assert_eq!(state.selection, Some((0, 1)));
        assert!(matches!(
            requests.try_recv(),
            Ok(Command::Remove {
                revision: 4,
                row: 2
            })
        ));
        assert!(requests.try_recv().is_err());
    }

    #[test]
    fn removal_confirmation_cannot_delete_a_profile_from_a_new_revision() {
        let mut state = State {
            subscriptions: vec![SubscriptionRow {
                title: "Подписка".into(),
                support: None,
                user_info: None,
                servers: vec![server("test", "Профиль", "")],
            }],
            selection: Some((0, 0)),
            revision: 1,
            ..State::default()
        };
        let (worker, requests) = mpsc::channel();
        assert!(matches!(
            state.handle(Action::Remove {revision: 1, subscription: 0}, &worker, true),
            Some(Effect::Confirm {action,..}) if matches!(*action, Action::RemoveConfirmed{revision:1,row:0})
        ));
        state.revision = 2;
        state.handle(
            Action::RemoveConfirmed {
                revision: 1,
                row: 0,
            },
            &worker,
            true,
        );
        assert!(requests.try_recv().is_err());
    }

    #[test]
    fn connections_follow_the_session_lifetime() {
        let (worker, _requests) = mpsc::channel();
        let mut state = State::default();
        assert!(state.apply(Event::Connections(Some(7)), &worker).is_none());
        assert_eq!(state.connections, Some(7));
        assert!(state.apply(Event::Interrupted, &worker).is_none());
        assert_eq!(state.connections, None);
        assert!(state.apply(Event::Connections(Some(3)), &worker).is_none());
        assert!(
            state
                .apply(Event::Network(Network::Offline), &worker)
                .is_none()
        );
        assert_eq!(state.connections, None);
    }
}
