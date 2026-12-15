use std::{
    sync::mpsc,
    time::{Duration, Instant},
};

use async_channel::Sender;
use gpui_kit::{
    base::input::InputState,
    base::{Button, Popover, PopoverState, Scrollbar, ScrollbarMode},
    prelude::*,
    *,
};

mod activity;
mod commands;
mod connection;
mod control;
mod flags;
use control::{Kind, control, reveal, spinner};
mod layout;
#[cfg(all(test, windows))]
mod preview;
mod prompt;
mod servers;
mod settings;
mod shell;
mod statistics;
mod subscriptions;
mod theme;
mod toolbar;

use self::theme::{dimensions, radius, space, typography};
use super::{
    Action, Effect, List, MODES, Page, ServerCheck, ServerTarget, State, TITLE, Tray, make_tray,
    palette, subscription_expiry, subscription_traffic,
};
#[cfg(not(windows))]
use crate::profiles::Store;
use crate::{
    profiles, worker,
    worker::{Command, SubscriptionRow, TcpLatency},
};

const PANEL_ICON: &[u8] = include_bytes!("../../assets/forby/panel.svg");
const SHIELD_ICON: &[u8] = include_bytes!("../../assets/forby/shield.svg");
const TIMER_ICON: &[u8] = include_bytes!("../../assets/lucide/timer.svg");
const SEARCH_ICON: &[u8] = include_bytes!("../../assets/lucide/search.svg");
const CLOSE_ICON: &[u8] = include_bytes!("../../assets/forby/close.svg");
const ERROR_ICON: &[u8] = include_bytes!("../../assets/forby/error.svg");
const JOURNAL_ICON: &[u8] = include_bytes!("../../assets/forby/journal.svg");
const STATISTICS_ICON: &[u8] = include_bytes!("../../assets/forby/statistics.svg");
const SETTINGS_ICON: &[u8] = include_bytes!("../../assets/forby/settings.svg");
const TRAFFIC_ICON: &[u8] = include_bytes!("../../assets/forby/traffic.svg");
const CLOCK_ICON: &[u8] = include_bytes!("../../assets/forby/clock.svg");
const CHECK_ICON: &[u8] = include_bytes!("../../assets/forby/check.svg");
const PASTE_ICON: &[u8] = include_bytes!("../../assets/forby/paste.svg");
const LAYERS_ICON: &[u8] = include_bytes!("../../assets/forby/layers.svg");
const ARROW_ICON: &[u8] = include_bytes!("../../assets/forby/arrow.svg");
const CHEVRON_ICON: &[u8] = include_bytes!("../../assets/lucide/chevron-down.svg");
const BACK_ICON: &[u8] = include_bytes!("../../assets/lucide/arrow-left.svg");
const SUPPORT_ICON: &[u8] = include_bytes!("../../assets/lucide/external-link.svg");
const REFRESH_ICON: &[u8] = include_bytes!("../../assets/lucide/refresh-cw.svg");
const TRASH_ICON: &[u8] = include_bytes!("../../assets/lucide/trash.svg");
const POWER_ICON: &[u8] = include_bytes!("../../assets/lucide/power.svg");

pub(super) fn run(login: bool, autostart: anyhow::Result<bool>) {
    let (events, receiver) = async_channel::unbounded();
    #[cfg(windows)]
    let store = match super::windows_instance::open(events.clone()) {
        Ok(Some(store)) => Ok(store),
        Ok(None) => return,
        Err(error) => Err(error),
    };
    #[cfg(not(windows))]
    let store = Store::open();

    let application = gpui_kit::application().with_assets(flags::Flags);
    let reopen_events = events.clone();
    application.on_reopen(move |_| {
        let _ = reopen_events.try_send(Action::Show);
    });
    application.run(move |cx| {
        cx.set_quit_mode(QuitMode::Explicit);
        gpui_kit::init(cx);
        commands::install(&events, cx);
        let appearance = store
            .as_ref()
            .map(|store| store.appearance())
            .unwrap_or_default();
        palette::install(appearance, cx);
        cx.set_prompt_builder(prompt::build);
        let enabled = autostart.as_ref().copied().unwrap_or(false);
        let prefs = layout::Preferences::load();
        let view = cx.new(|cx| Forby {
            controls: shell::Controls::new(cx),
            panes: layout::Panes {
                server_width: prefs.as_ref().and_then(|prefs| prefs.server_width),
                ..Default::default()
            },
            session: {
                let weak = cx.weak_entity();
                cx.new(|_| connection::Session(weak))
            },
            readings: statistics::Readings::new(cx),
            state: State {
                appearance,
                autostart: enabled,
                ..State::default()
            },
            events: events.clone(),
            connected_since: None,
            ticker: None,
            activity: Default::default(),
            meter: None,
        });
        let bounds = layout::Preferences::bounds(prefs.as_ref(), login, cx);
        watch_measurements(&view, cx);
        let opening = open_window(view.clone(), bounds, cx);
        cx.spawn(async move |cx| {
            let window = match opening.await {
                Ok(window) => window,
                Err(error) => {
                    report_error(&error.to_string());
                    cx.update(|cx| cx.quit());
                    return;
                }
            };
            let tray = if store.is_ok() {
                let tray_events = events.clone();
                make_tray(move |action| {
                    let _ = tray_events.try_send(action);
                })
            } else {
                None
            };
            let worker = worker::start(
                login && enabled,
                move || store,
                move |event| {
                    let _ = events.try_send(Action::Worker(event));
                },
            );
            let mut desktop = Desktop {
                view,
                worker,
                tray,
                window: Some(window),
                bounds,
            };
            if let Err(error) = autostart {
                cx.update(|cx| {
                    desktop.dispatch(
                        Action::Worker(worker::Event::SettingsError(error.to_string())),
                        cx,
                    )
                });
            }
            while let Ok(action) = receiver.recv().await {
                let effect = cx.update(|cx| desktop.dispatch(action, cx));
                if matches!(effect, Some(Effect::Show | Effect::Exit(Some(_))))
                    && let Err(error) = desktop.show_window(cx).await
                {
                    report_error(&error.to_string());
                }
                if let Some(Effect::Exit(error)) = effect {
                    cx.update(|cx| desktop.quit(error, cx));
                    break;
                }
            }
        })
        .detach();
    });
}

// Only repaint at a freshness transition, including when the window was idle.
fn watch_measurements(view: &Entity<Forby>, cx: &mut App) {
    let view = view.downgrade();
    cx.spawn(async move |cx| {
        let mut last = Instant::now();
        loop {
            cx.background_executor()
                .timer(Duration::from_secs(30))
                .await;
            let now = Instant::now();
            if view
                .update(cx, |view, cx| {
                    let expired = |at: &Instant| {
                        last.saturating_duration_since(*at) < super::MEASUREMENT_AGE
                            && now.saturating_duration_since(*at) >= super::MEASUREMENT_AGE
                    };
                    if view.state.tcp_started.as_ref().is_some_and(expired)
                        || view.state.checked_at.values().any(expired)
                    {
                        cx.notify();
                    }
                })
                .is_err()
            {
                break;
            }
            last = now;
        }
    })
    .detach();
}

fn open_window(
    view: Entity<Forby>,
    bounds: WindowBounds,
    cx: &mut App,
) -> Task<anyhow::Result<AnyWindowHandle>> {
    let options = WindowOptions {
        window_bounds: Some(bounds),
        titlebar: Some(TitlebarOptions {
            title: Some(TITLE.into()),
            ..Default::default()
        }),
        is_resizable: true,
        window_min_size: Some(size(dimensions::MIN_WIDTH, dimensions::MIN_HEIGHT)),
        // Hover transitions also run before the window receives focus.
        inactive_frame_interval: None,
        ..Default::default()
    };
    let events = view.read(cx).events.clone();
    let opening = gpui_kit::open_window(options, cx, move |window, cx| {
        let theme_view = view.downgrade();
        window
            .observe_window_appearance(move |window, cx| {
                if theme_view
                    .upgrade()
                    .is_some_and(|v| v.read(cx).state.appearance == profiles::Appearance::System)
                {
                    palette::apply(window.appearance(), cx);
                }
                window.refresh();
            })
            .detach();
        #[cfg(target_os = "linux")]
        window.set_app_id("org.forby.client");
        window.on_window_should_close(cx, move |_, _| {
            let _ = events.try_send(Action::Close);
            false
        });
        view
    });
    cx.spawn(async move |_| opening.await.map(|(window, _)| window))
}

struct Desktop {
    view: Entity<Forby>,
    worker: mpsc::Sender<Command>,
    tray: Option<Tray>,
    window: Option<AnyWindowHandle>,
    bounds: WindowBounds,
}

impl Desktop {
    async fn show_window(&mut self, cx: &mut AsyncApp) -> anyhow::Result<AnyWindowHandle> {
        if let Some(window) = self.window
            && window
                .update(cx, |_, window, _| window.activate_window())
                .is_ok()
        {
            return Ok(window);
        }
        let window = cx
            .update(|cx| open_window(self.view.clone(), self.bounds, cx))
            .await?;
        self.window = Some(window);
        Ok(window)
    }

    fn dispatch(&mut self, action: Action, cx: &mut App) -> Option<Effect> {
        let has_tray = self.tray.as_ref().is_some_and(|tray| tray.usable);
        let effect = self.view.update(cx, |view, cx| {
            let statistics_only = matches!(action, Action::Worker(worker::Event::Statistics(_)));
            let previous = view.state.appearance;
            let effect = view.state.handle(action, &self.worker, has_tray);
            if previous != view.state.appearance || matches!(effect, Some(Effect::Show)) {
                palette::install(view.state.appearance, cx);
                cx.refresh_windows();
            }
            if statistics_only {
                if self.window.is_some() && view.state.page == Page::Statistics {
                    view.readings.update(cx, |_, cx| cx.notify());
                }
                return effect;
            }
            let visible = match effect {
                Some(Effect::Show) => true,
                Some(Effect::Hide | Effect::Exit(_)) => false,
                _ => self.window.is_some(),
            };
            view.sync_timer(visible, cx);
            if let Some(tray) = &self.tray {
                tray.sync(&view.state);
            }
            cx.notify();
            effect
        });
        self.apply_effect(effect, cx)
    }

    fn apply_effect(&mut self, effect: Option<Effect>, cx: &mut App) -> Option<Effect> {
        match effect {
            Some(Effect::Show | Effect::Exit(_)) => return effect,
            Some(Effect::Hide) => {
                // The worker and view outlive the native window, including on Wayland.
                if let Some(window) = self.window.take()
                    && let Ok(bounds) = window.update(cx, |_, window, _| {
                        let bounds = window.window_bounds();
                        window.remove_window();
                        bounds
                    })
                {
                    self.bounds = bounds;
                    layout::Preferences::save(bounds, self.view.read(cx).panes.server_width);
                }
            }
            Some(Effect::Alert(message)) => {
                if let Some(window) = self.window
                    && window
                        .update(cx, |_, window, cx| {
                            let _answer = window.prompt(
                                PromptLevel::Critical,
                                &message,
                                None,
                                &[PromptButton::ok("Закрыть")],
                                cx,
                            );
                        })
                        .is_ok()
                {
                    return None;
                }
                report_error(&message);
            }
            Some(Effect::Confirm {
                message,
                detail,
                label,
                action,
            }) => {
                if let Some(window) = self.window
                    && let Ok(answer) = window.update(cx, |_, window, cx| {
                        window.prompt(
                            PromptLevel::Warning,
                            &message,
                            detail,
                            &[PromptButton::cancel("Отмена"), PromptButton::new(label)],
                            cx,
                        )
                    })
                {
                    let events = self.view.read(cx).events.clone();
                    cx.spawn(async move |_| {
                        if matches!(answer.await, Ok(1)) {
                            let _ = events.try_send(*action);
                        }
                    })
                    .detach();
                }
            }
            None => {}
        }
        None
    }

    fn quit(&mut self, error: Option<String>, cx: &mut App) {
        if let Some(window) = self.window
            && let Ok(bounds) = window.update(cx, |_, window, _| window.window_bounds())
        {
            layout::Preferences::save(bounds, self.view.read(cx).panes.server_width);
        }
        if let Some(error) = error {
            if let Some(window) = self.window
                && let Ok(answer) = window.update(cx, |_, window, cx| {
                    window.prompt(
                        PromptLevel::Critical,
                        &error,
                        None,
                        &[PromptButton::ok("Закрыть")],
                        cx,
                    )
                })
            {
                cx.spawn(async move |cx| {
                    let _ = answer.await;
                    cx.update(|cx| cx.quit());
                })
                .detach();
                return;
            }
            report_error(&error);
        }
        cx.quit();
    }
}

struct Forby {
    controls: shell::Controls,
    panes: layout::Panes,
    state: State,
    events: Sender<Action>,
    connected_since: Option<Instant>,
    ticker: Option<Task<()>>,
    activity: activity::Activity,
    meter: Option<crate::connection::Meter>,
    session: Entity<connection::Session>,
    readings: Entity<statistics::Readings>,
}

impl Forby {
    fn sync_timer(&mut self, visible: bool, cx: &mut Context<Self>) {
        let meter = match &self.state.network {
            worker::Network::Online { meter, .. } => meter.clone(),
            _ => None,
        };
        if self.meter != meter {
            self.ticker = None;
            self.activity = Default::default();
            self.connected_since = None;
            self.meter = meter;
        }
        if matches!(self.state.network, worker::Network::Online { .. }) {
            self.connected_since.get_or_insert_with(Instant::now);
        } else {
            self.connected_since = None;
        }
        if !visible || self.connected_since.is_none() {
            self.ticker = None;
            self.activity = Default::default();
        } else if self.ticker.is_none() {
            let source = self.meter.clone();
            self.ticker = Some(cx.spawn(async move |view, cx| {
                loop {
                    let interval = cx.background_executor().timer(Duration::from_secs(1));
                    let meter = source.clone();
                    let counts = cx
                        .background_spawn(async move { meter.and_then(|m| m.read().ok()) })
                        .await;
                    if view
                        .update(cx, |this, cx| {
                            if this.meter != source {
                                return;
                            }
                            this.activity.record(Instant::now(), counts);
                            this.session.update(cx, |_, cx| cx.notify());
                        })
                        .is_err()
                    {
                        break;
                    }
                    interval.await;
                }
            }));
        }
    }
}

// A tab stop inside a scrollable row must be visible when reached by keyboard.
fn scroll_row(
    id: &'static str,
    index: usize,
    scroll: &ScrollHandle,
    window: &mut Window,
    cx: &mut App,
) -> Div {
    let row = window.use_keyed_state((id, index), cx, |_, cx| {
        (cx.focus_handle(), std::cell::Cell::new(false))
    });
    let (handle, previous) = row.read(cx);
    let focused = handle.contains_focused(window, cx);
    if !previous.replace(focused) && focused && window.last_input_was_keyboard() {
        scroll.scroll_to_item(index);
    }
    div().track_focus(handle)
}

fn scrollbar(scroll: &(impl base::ScrollbarHandle + Clone)) -> Div {
    div().absolute().inset_0().child(
        Scrollbar::vertical(scroll)
            .mode(ScrollbarMode::Hover)
            .viewport_from_layout()
            .styles(|styles| {
                styles
                    .track(|track| {
                        track
                            .width(dimensions::SCROLL_TRACK)
                            .bg(palette::TRANSPARENT)
                            .border_color(palette::TRANSPARENT)
                    })
                    .thumb(|thumb| {
                        thumb
                            .bg(rgb(palette::current().scroll_thumb))
                            .width(dimensions::SCROLL_THUMB)
                            .radius(radius::SCROLL_THUMB)
                    })
                    .thumb_hover(|thumb| {
                        thumb
                            .bg(rgb(palette::current().muted_text))
                            .width(dimensions::SCROLL_TRACK)
                    })
                    .thumb_active(|thumb| {
                        thumb
                            .bg(rgb(palette::current().focus))
                            .width(dimensions::SCROLL_TRACK)
                    })
            }),
    )
}

fn menu_separator() -> Div {
    div()
        .h(dimensions::BORDER)
        .mx(space::MD)
        .my(space::SM)
        .bg(rgb(palette::current().surface_border))
}

fn menu_panel() -> Div {
    div()
        .flex()
        .flex_col()
        .min_w(dimensions::MENU_MIN_WIDTH)
        .p(space::ICON_GAP)
        .shadow_lg()
        .rounded(radius::GROUP)
        .bg(rgb(palette::current().menu))
        .font_family(typography::SANS)
        .text_color(rgb(palette::current().text))
        .text_size(typography::BODY)
}

fn import_clipboard(cx: &mut App) -> Action {
    Action::Import(
        cx.read_from_clipboard()
            .and_then(|item| item.text())
            .unwrap_or_default(),
    )
}

fn https_label(state: &State, target: ServerTarget) -> (String, u32) {
    let check = state.checks.get(&target).copied();
    if state.stale(state.checked_at.get(&target).copied()) {
        match check {
            Some(ServerCheck::Measured(ms)) => {
                return (format!("{ms} мс*"), palette::current().muted_text);
            }
            Some(ServerCheck::Failed) => {
                return ("Нет ответа*".into(), palette::current().muted_text);
            }
            _ => {}
        }
    }
    match check {
        Some(ServerCheck::Pending) => ("Проверка…".into(), palette::current().pending),
        Some(ServerCheck::Measured(ms)) => (format!("{ms} мс"), palette::current().online),
        Some(ServerCheck::Failed) => ("Нет ответа".into(), palette::current().error),
        None => ("—".into(), palette::current().disabled_text),
    }
}

fn latency_label(state: &State, latency: TcpLatency, selected: bool) -> (String, u32) {
    if state.stale(state.tcp_started) {
        match latency {
            TcpLatency::Measured(ms) => {
                return (format!("{ms} мс*"), palette::current().muted_text);
            }
            TcpLatency::Unreachable => {
                return ("Нет ответа*".into(), palette::current().muted_text);
            }
            _ => {}
        }
    }
    match latency {
        TcpLatency::Unmeasured if state.pinging => ("Проверка…".into(), palette::current().pending),
        TcpLatency::Unmeasured => ("—".into(), palette::current().disabled_text),
        TcpLatency::Unsupported if state.ping_type == profiles::PingType::Tcp => {
            ("Нет TCP".into(), palette::current().muted_text)
        }
        TcpLatency::Unsupported => ("—".into(), palette::current().disabled_text),
        TcpLatency::Unreachable => ("Нет ответа".into(), palette::current().error),
        TcpLatency::Measured(ms) => (
            format!("{ms} мс"),
            match ms {
                0..=100 => palette::current().online,
                101..=250 if selected => palette::current().text,
                101..=250 => palette::current().muted_text,
                _ => palette::current().pending,
            },
        ),
    }
}

fn icon(data: &[u8]) -> Svg {
    svg()
        .text_color(rgb(palette::current().text))
        .size(dimensions::ICON)
        .flex_shrink_0()
        .data(data)
}

fn report_error(message: &str) {
    #[cfg(windows)]
    {
        use windows_sys::Win32::UI::WindowsAndMessaging::{MB_ICONERROR, MB_OK, MessageBoxW};
        let message: Vec<_> = message.encode_utf16().chain([0]).collect();
        let title: Vec<_> = "Forby".encode_utf16().chain([0]).collect();
        unsafe {
            MessageBoxW(
                std::ptr::null_mut(),
                message.as_ptr(),
                title.as_ptr(),
                MB_OK | MB_ICONERROR,
            );
        }
    }
    #[cfg(not(windows))]
    eprintln!("Forby: {message}");
}

#[cfg(test)]
mod tests {
    use super::{
        Instant, ServerCheck, ServerTarget, State, TcpLatency, https_label, latency_label, profiles,
    };

    #[test]
    fn measurement_labels_distinguish_unknown_unsupported_pending_failed_and_stale() {
        let target = ServerTarget {
            revision: 1,
            subscription: 0,
            row: 0,
        };
        let mut state = State::default();
        assert_eq!(latency_label(&state, TcpLatency::Unmeasured, false).0, "—");
        assert_eq!(https_label(&state, target).0, "—");
        state.pinging = true;
        assert_eq!(
            latency_label(&state, TcpLatency::Unmeasured, true).0,
            "Проверка…"
        );
        assert_eq!(
            latency_label(&state, TcpLatency::Unsupported, true).0,
            "Нет TCP"
        );
        state.ping_type = profiles::PingType::HttpsGet;
        assert_eq!(latency_label(&state, TcpLatency::Unsupported, true).0, "—");
        state.ping_type = profiles::PingType::Tcp;
        state.checks.insert(target, ServerCheck::Pending);
        assert_eq!(https_label(&state, target).0, "Проверка…");
        state.pinging = false;
        state.checks.insert(target, ServerCheck::Failed);
        assert_eq!(https_label(&state, target).0, "Нет ответа");
        let then = Instant::now() - super::super::MEASUREMENT_AGE;
        state.tcp_started = Some(then);
        state.checks.insert(target, ServerCheck::Measured(183));
        assert_eq!(
            latency_label(&state, TcpLatency::Measured(44), true).0,
            "44 мс*"
        );
        assert_eq!(https_label(&state, target).0, "183 мс");
        state.checked_at.insert(target, then);
        assert_eq!(https_label(&state, target).0, "183 мс*");
    }
}
