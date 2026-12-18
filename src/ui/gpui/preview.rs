use super::*;
use crate::{
    config::Mode,
    profiles::{Profile, ProfileSelection, UserInfo},
    worker::{Network, ServerRow},
};
#[::core::prelude::v1::test]
#[ignore]
fn preview_window() {
    gpui_kit::application()
        .with_assets(flags::Flags)
        .run(open_preview);
}

fn open_preview(cx: &mut App) {
    let (events, receiver) = async_channel::unbounded();
    gpui_kit::init(cx);
    commands::install(&events, cx);
    cx.set_prompt_builder(prompt::build);
    let mode = std::env::var("PREVIEW").unwrap_or_default();
    let sub = |title: &str| SubscriptionRow {
        title: title.into(),
        support: Some("https://example.test".into()),
        user_info: Some(UserInfo {
            used_bytes: Some(37600000000),
            total_bytes: Some(128 << 30),
            expires_at: Some(profiles::now() + 24 * 86400),
        }),
        servers: [
            "🇳🇱 Амстердам",
            "🇩🇪 Франкфурт",
            "🇫🇮 Хельсинки",
            "🇱🇻 Рига",
            "🇵🇱 Варшава",
            "🇪🇪 Таллин",
            "🇩🇪 Берлин",
            "🇫🇷 Париж",
            "🇸🇪 Стокгольм",
            "🇬🇧 Лондон",
            "🇨🇭 Цюрих",
            "🇺🇸 Нью-Йорк",
            "🇪🇸 Мадрид",
            "🇦🇹 Вена",
            "🇵🇹 Лиссабон",
        ]
        .into_iter()
        .enumerate()
        .map(|(i, name)| {
            let profile = Profile {
                name: name.into(),
                config: serde_json::json!({ "outbounds": ["vless"] }),
            };
            ServerRow {
                name: name.into(),
                outbound: [
                    "vless tcp reality",
                    "vless grpc reality",
                    "trojan ws tls",
                    "vless tcp reality",
                    "vless xhttp reality",
                ][i % 5]
                    .into(),
                tcp_latency: match i {
                    7 => TcpLatency::Unreachable,
                    6 => TcpLatency::Measured(178),
                    _ => TcpLatency::Measured(28 + i as u64 * 8),
                },
                selection: ProfileSelection::new(title, &profile),
            }
        })
        .collect(),
    };
    let mut state = State {
        revision: 1,
        selection: Some((0, 2)),
        subscriptions: vec![sub("Northline")],
        mode: Mode::Tun,
        startup_ping: true,
        ..Default::default()
    };
    let mut activity = activity::Activity::default();
    let mut connected_since = None;
    let online = matches!(
        mode.as_str(),
        "online" | "max" | "small" | "wide" | "dark" | "details" | "failed" | "switch" | "stop"
    );
    state.appearance = if matches!(
        mode.as_str(),
        "dark"
            | "details"
            | "pending"
            | "max"
            | "offline"
            | "mode"
            | "small"
            | "settings"
            | "account"
            | "stats"
            | "empty"
    ) {
        profiles::Appearance::Dark
    } else {
        profiles::Appearance::Light
    };
    palette::install(state.appearance, cx);
    state.statistics.counts.proxied = 780;
    state.statistics.counts.direct = 360;
    state.statistics.counts.blocked = 60;
    state.page = match mode.as_str() {
        "settings" => Page::Settings,
        "account" => Page::Subscriptions,
        "stats" | "edge" => Page::Statistics,
        _ => Page::Connection,
    };
    if online {
        state.network = Network::Online {
            mode: state.mode,
            selection: state.selected_server().unwrap().1.selection.clone(),
            server: "🇫🇮 Хельсинки".into(),
            outbound: "trojan ws tls".into(),
            meter: None,
        };
        state.want_online = true;
        let now = Instant::now();
        let mut total = 0;
        for (i, bytes) in [
            0, 5, 2300, 105000, 800000, 5000000, 150000, 16000, 60000, 0, 500, 2000, 207000,
            5800000, 1800000, 20000,
        ]
        .into_iter()
        .enumerate()
        {
            total += bytes;
            activity.record(now + Duration::from_secs(i as u64), Some([total, 0]));
        }
        connected_since = Some(now - Duration::from_secs(3723));
    }
    if matches!(mode.as_str(), "small" | "account" | "subs") {
        state.subscriptions[0].title = "Большое название подписки с очень длинным описанием".into();
        state.subscriptions[0].servers[2].name =
            "🇫🇮 Хельсинки с очень длинным названием сервера в несколько слов".into();
        if let Network::Online { server, .. } = &mut state.network {
            *server = state.subscriptions[0].servers[2].name.clone();
        }
        state
            .subscriptions
            .extend([sub("Work"), sub("Home"), sub("Travel"), sub("Video")]);
    }
    if mode == "subs" {
        for n in 1..=12 {
            state.subscriptions.push(sub(&format!("Test {n}")));
        }
    }
    if mode == "failed" {
        state.selection = Some((0, 3));
        state.connection_error = Some("Не удалось переключиться");
    }
    if mode == "error" {
        state.connection_error = Some("Не удалось подключиться");
    }
    if mode == "pending" {
        state.want_online = true;
        state.connection_request = Some(super::super::ConnectionRequest::Connect(
            state.connection_target().unwrap(),
        ));
        state.pinging = true;
    }
    if mode == "edge" {
        state.statistics.counts.proxied = u64::MAX - 1000;
        state.statistics.warning = Some("Не удалось сохранить статистику. Forby повторит попытку.");
    }
    if mode == "empty" {
        state = State {
            revision: 1,
            appearance: state.appearance,
            ..Default::default()
        };
    }
    if mode == "blank" {
        state.subscriptions[0].servers.clear();
    }
    if mode == "refresh" {
        state.busy = true;
    }
    if mode == "one" {
        state.selection = Some((0, 0));
        state.subscriptions[0].servers.truncate(1);
    }
    if mode == "many" || mode == "verify" {
        let servers = &mut state.subscriptions[0].servers;
        for n in 0..5000 {
            let profile = Profile {
                name: format!("Пользовательская конфигурация №{n}"),
                config: serde_json::Value::Null,
            };
            servers.push(ServerRow {
                name: profile.name.clone(),
                outbound: "vless".into(),
                tcp_latency: TcpLatency::Unmeasured,
                selection: ProfileSelection::new("Northline", &profile),
            });
        }
    }
    if mode == "switch" {
        state.selection = Some((0, 5));
        state.mode = Mode::TunProxy;
        state.connection_request = Some(super::super::ConnectionRequest::Connect(
            state.connection_target().unwrap(),
        ));
    }
    if mode == "stop" {
        state.want_online = false;
        state.connection_request = Some(super::super::ConnectionRequest::Disconnect);
    }
    if mode == "pending" {
        for row in &mut state.subscriptions[0].servers {
            row.tcp_latency = TcpLatency::Unmeasured;
        }
    }
    if mode == "stale" {
        let (target, _) = state.selected_server().unwrap();
        state.subscriptions[target.subscription].servers[target.row].tcp_latency =
            TcpLatency::Measured(183);
        state
            .measured_at
            .insert(target, Instant::now() - Duration::from_secs(605));
    }
    let view = cx.new(|cx| Forby {
        controls: shell::Controls::new(cx),
        panes: layout::Panes {
            drill_in: mode == "details",
            ..Default::default()
        },
        session: {
            let weak = cx.weak_entity();
            cx.new(|_| connection::Session(weak))
        },
        readings: statistics::Readings::new(cx),
        state,
        events,
        ticker: None,
        expiry: None,
        connected_since,
        activity,
        meter: None,
    });
    let size = if matches!(mode.as_str(), "wide" | "dark" | "failed") {
        size(px(1280.), px(800.))
    } else if mode == "small" || mode == "details" || mode == "edge" {
        size(dimensions::MIN_WIDTH, dimensions::MIN_HEIGHT)
    } else {
        size(dimensions::WINDOW_WIDTH, dimensions::WINDOW_HEIGHT)
    };
    let size = std::env::var("PREVIEW_SIZE")
        .ok()
        .and_then(|s| {
            let (w, h) = s.split_once('x')?;
            Some(gpui_kit::size(px(w.parse().ok()?), px(h.parse().ok()?)))
        })
        .unwrap_or(size);
    if mode == "updates" {
        run_updates(&view, cx);
    }
    let ui = view.clone();
    cx.spawn(async move |cx| {
        let (worker, _sink) = mpsc::channel();
        while let Ok(action) = receiver.recv().await {
            if let Action::SetAppearance(theme) = action {
                ui.update(cx, |view, cx| {
                    view.state.appearance = theme;
                    palette::install(theme, cx);
                    cx.refresh_windows();
                    cx.notify();
                });
            } else if matches!(
                action,
                Action::Navigate(_)
                    | Action::DismissFeedback
                    | Action::SelectRow { .. }
                    | Action::SetMode { .. }
                    | Action::PingServer(_)
                    | Action::Ping
                    | Action::Toggle
            ) {
                ui.update(cx, |view, cx| {
                    view.state.handle(action, &worker, false);
                    cx.notify();
                });
            }
        }
    })
    .detach();
    let bounds = WindowBounds::Windowed(Bounds::centered(None, size, cx));
    let opening = open_window(view.clone(), bounds, cx);
    cx.spawn(async move |cx| {
        let window = opening.await.unwrap();
        window.update(cx, |_, window, _| window.set_window_title("Forby Layout QA")).unwrap();
        cx.background_executor().timer(Duration::from_millis(260)).await;
        if mode == "verify" {
            check_navigation(&view,window,cx).await;
            cx.update(|cx|cx.quit());
            return;
        }
        if mode=="prompt" {
            let detail = "Forby отключится, удалит подписки, профили, геоданные и журнал, сбросит настройки и отключит автозапуск. Подписки придётся добавить заново.";
            window.update(cx,|_,window,cx| {
                let _answer=window.prompt(PromptLevel::Warning, "Полностью сбросить Forby?", Some(detail), &[PromptButton::cancel("Отмена"),PromptButton::new("Сбросить")],cx);
            }).unwrap();
        }
        let delay=std::env::var("PREVIEW_MS").ok().and_then(|s|s.parse().ok()).unwrap_or(2200);
        cx.background_executor().timer(Duration::from_millis(delay)).await;
        cx.update(|cx|cx.quit());
    }).detach();
}

// Test-only concurrent result delivery. Exercise the same dispatch and revision checks
// as the desktop without accessing the system proxy, the network or stored profiles.
fn run_updates(view: &Entity<Forby>, cx: &mut App) {
    use worker::Event;
    let (worker, _sink) = mpsc::channel();
    let mut desktop = Desktop {
        view: view.clone(),
        worker,
        tray: None,
        window: None,
        bounds: WindowBounds::default(),
    };
    let (target, _) = view.read(cx).state.selected_server().unwrap();
    desktop.dispatch(Action::PingServer(target), cx);
    desktop.dispatch(Action::Worker(Event::TcpPingStarted), cx);
    cx.spawn(async move |cx| {
        let mut results = Vec::new();
        for row in 0..15 {
            cx.background_executor()
                .timer(Duration::from_millis(140))
                .await;
            let latency = TcpLatency::Measured(30 + row as u64);
            results.push(latency);
            cx.update(|cx| {
                desktop.dispatch(
                    Action::Worker(Event::TcpPingRow {
                        revision: 1,
                        subscription: 0,
                        row,
                        latency,
                    }),
                    cx,
                );
            });
        }
        cx.update(|cx| {
            desktop.dispatch(
                Action::Worker(Event::TcpPingFinished {
                    revision: 1,
                    latencies: results,
                }),
                cx,
            );
            desktop.dispatch(
                Action::Worker(Event::ServerPinged {
                    target,
                    latency: TcpLatency::Measured(152),
                }),
                cx,
            );
            let state = &desktop.view.read(cx).state;
            assert_eq!(
                state.subscriptions[0].servers[2].tcp_latency,
                TcpLatency::Measured(152)
            );
            assert_eq!(
                state.subscriptions[0].servers[0].tcp_latency,
                TcpLatency::Measured(30)
            );
            assert!(!state.pinging);
        });
    })
    .detach();
}
// Exercise the real keymap and focus tree in the isolated native preview.
// Run with PREVIEW=verify, both at the minimum size and with two panes.
async fn check_navigation(view: &Entity<Forby>, window: AnyWindowHandle, cx: &mut AsyncApp) {
    async fn press(window: AnyWindowHandle, key: &'static str, cx: &mut AsyncApp) {
        window
            .update(cx, |_, window, cx| {
                let keystroke = Keystroke::parse(key).unwrap();
                window.dispatch_keystroke(keystroke.clone(), cx);
                window.dispatch_event(PlatformInput::KeyUp(KeyUpEvent { keystroke }), cx);
            })
            .unwrap();
        cx.background_executor()
            .timer(Duration::from_millis(120))
            .await;
    }

    let size = window
        .update(cx, |_, window, _| window.viewport_size())
        .unwrap();
    let layout = layout::Layout::new(size, None);
    let split = layout.split;
    if split {
        let start = point(
            layout.margin + layout.servers + dimensions::DIVIDER * 0.5,
            size.height * 0.5,
        );
        let end = point(start.x - px(16.), start.y);
        window
            .update(cx, |_, window, cx| {
                window.dispatch_event(
                    PlatformInput::MouseMove(MouseMoveEvent {
                        position: start,
                        ..Default::default()
                    }),
                    cx,
                );
                window.dispatch_event(
                    PlatformInput::MouseDown(MouseDownEvent {
                        position: start,
                        button: MouseButton::Left,
                        click_count: 1,
                        ..Default::default()
                    }),
                    cx,
                );
                window.dispatch_event(
                    PlatformInput::MouseMove(MouseMoveEvent {
                        position: end,
                        pressed_button: Some(MouseButton::Left),
                        ..Default::default()
                    }),
                    cx,
                );
                window.dispatch_event(
                    PlatformInput::MouseUp(MouseUpEvent {
                        position: end,
                        button: MouseButton::Left,
                        click_count: 1,
                        ..Default::default()
                    }),
                    cx,
                );
            })
            .unwrap();
        cx.background_executor()
            .timer(Duration::from_millis(120))
            .await;
        view.read_with(cx, |ui, _| {
            assert_eq!(
                ui.panes.server_width,
                layout.resize(layout.servers - px(16.))
            )
        });
        press(window, "right", cx).await;
        view.read_with(cx, |ui, _| {
            assert_eq!(ui.panes.server_width, layout.resize(layout.servers))
        });
        press(window, "enter", cx).await;
        view.read_with(cx, |ui, _| assert_eq!(ui.panes.server_width, None));
    }
    window
        .update(cx, |_, window, cx| {
            view.read(cx).controls.mode.clone().focus(window, cx)
        })
        .unwrap();
    press(window, "enter", cx).await;
    press(window, "up", cx).await;
    window
        .update(cx, |_, window, cx| {
            let ui = view.read(cx);
            assert!(ui.controls.modes[0].is_focused(window));
            assert!(ui.state.mode == Mode::Tun);
        })
        .unwrap();
    press(window, "enter", cx).await;
    view.read_with(cx, |ui, _| assert!(ui.state.mode == Mode::Proxy));
    for key in ["ctrl-f", "down", "end"] {
        press(window, key, cx).await;
    }
    view.read_with(cx, |ui, _| assert_eq!(ui.state.selection, Some((0, 2))));
    press(window, "enter", cx).await;
    view.read_with(cx, |ui, _| assert_eq!(ui.state.selection, Some((0, 5014))));
    press(window, "ctrl-i", cx).await;
    view.read_with(cx, |ui, _| {
        assert!(if split {
            ui.panes.collapsed
        } else {
            ui.panes.drill_in
        })
    });
    press(window, if split { "ctrl-i" } else { "escape" }, cx).await;
    view.read_with(cx, |ui, _| {
        assert!(!ui.panes.collapsed && !ui.panes.drill_in)
    });
    for key in ["ctrl-f", "t", "l", "s", "down", "down", "enter"] {
        press(window, key, cx).await;
    }
    view.read_with(cx, |ui, _| assert_eq!(ui.state.selection, Some((0, 7))));
    let before = window
        .update(cx, |_, window, cx| window.focused(cx).unwrap())
        .unwrap();
    press(window, "ctrl-,", cx).await;
    window
        .update(cx, |_, window, cx| {
            let ui = view.read(cx);
            assert_eq!(ui.state.page, Page::Settings);
            assert!(ui.controls.back.is_focused(window));
        })
        .unwrap();
    for _ in 0..8 {
        press(window, "tab", cx).await;
    }
    view.read_with(cx, |ui, _| {
        let scroll = &ui.controls.page_scroll;
        if scroll.max_offset().y > px(0.) {
            assert!(scroll.offset().y < px(0.));
        }
    });
    press(window, "escape", cx).await;
    window
        .update(cx, |_, window, cx| {
            let ui = view.read(cx);
            assert_eq!(ui.state.page, Page::Connection);
            assert!(before.is_focused(window));
        })
        .unwrap();
    for key in ["ctrl-f", "down", "end", "enter"] {
        press(window, key, cx).await;
    }
    view.read_with(cx, |ui, _| assert_eq!(ui.state.selection, Some((0, 12))));
    press(window, "shift-f10", cx).await;
    window
        .update(cx, |_, window, cx| {
            assert!(view.read(cx).controls.server_check.is_focused(window));
        })
        .unwrap();
    press(window, "enter", cx).await;
    view.read_with(cx, |ui, _| {
        let target = ui.state.selected_server().unwrap().0;
        assert_eq!(
            ui.state.subscriptions[target.subscription].servers[target.row].tcp_latency,
            TcpLatency::Unmeasured
        );
        assert!(ui.state.pinging);
    });
    let answer = window
        .update(cx, |_, window, cx| {
            window.prompt(
                PromptLevel::Warning,
                "Сбросить статистику?",
                None,
                &[
                    PromptButton::cancel("Отмена"),
                    PromptButton::new("Сбросить"),
                ],
                cx,
            )
        })
        .unwrap();
    cx.background_executor()
        .timer(Duration::from_millis(130))
        .await;
    press(window, "tab", cx).await;
    press(window, "escape", cx).await;
    window
        .update(cx, |_, window, _| assert!(!window.has_active_prompt()))
        .unwrap();
    assert_eq!(answer.await.unwrap(), 0);
    view.read_with(cx, |ui, _| assert!(!ui.state.connection_pending()));
    println!("Verified keyboard navigation, selection, filter, focus and cancellation");
}
