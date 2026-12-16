use super::*;
use layout::{Layout, View};

pub(super) struct Controls {
    pub root: FocusHandle,
    pub page_scroll: ScrollHandle,
    pub subscriptions: FocusHandle,
    pub settings: FocusHandle,
    pub requests: FocusHandle,
    pub back: FocusHandle,
    pub summary: FocusHandle,
    pub details: FocusHandle,
    pub toggle: FocusHandle,
    pub server_check: FocusHandle,
    pub mode: FocusHandle,
    pub modes: [FocusHandle; 3],
    return_focus: Option<FocusHandle>,
    divider: FocusHandle,
}

impl Controls {
    pub fn new(cx: &App) -> Self {
        Self {
            root: cx.focus_handle(),
            page_scroll: ScrollHandle::new(),
            subscriptions: cx.focus_handle(),
            settings: cx.focus_handle(),
            requests: cx.focus_handle(),
            back: cx.focus_handle(),
            summary: cx.focus_handle(),
            details: cx.focus_handle(),
            toggle: cx.focus_handle(),
            server_check: cx.focus_handle(),
            mode: cx.focus_handle(),
            modes: std::array::from_fn(|_| cx.focus_handle()),
            return_focus: None,
            divider: cx.focus_handle().tab_stop(true),
        }
    }
}

impl Render for Forby {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let page = self.state.page;
        let size = window.viewport_size();
        let layout = Layout::new(size, self.panes.server_width);
        let has_connection = self.state.selected_server().is_some()
            || matches!(self.state.network, worker::Network::Online { .. })
            || self.state.connection_pending();

        // Keep the search, scroll position and keyboard cursor alive across page changes.
        let browser = self.state.selected_subscription().map(|sub| {
            let key = sub
                .servers
                .first()
                .map_or(0, |row| row.selection.subscription_key());
            let owner = cx.entity();
            window
                .use_keyed_state(("browser", key), cx, |window, cx| {
                    cx.new(|cx| servers::Browser::new(owner, window, cx))
                })
                .read(cx)
                .clone()
        });
        let view = layout.view(&self.panes, browser.is_some() && has_connection);
        self.sync_page_focus(layout, window, cx);
        let p = palette::current();
        let back = self.state.back_page();
        let can_paste = self.state.can_edit()
            && (page == Page::Subscriptions || (page == Page::Connection && browser.is_none()));
        let mut root = div()
            .size_full()
            .flex()
            .flex_col()
            .overflow_hidden()
            .track_focus(&self.controls.root)
            .bg(rgb(p.canvas))
            .font_family(typography::SANS)
            .text_color(rgb(p.text))
            .text_size(typography::BODY)
            .on_action(cx.listener(|this, _: &commands::CloseWindow, _, _| {
                let _ = this.events.try_send(Action::Close);
            }))
            .on_action(|_: &commands::Minimize, window, _| window.minimize_window())
            .on_action(|_: &commands::Zoom, window, _| window.zoom_window())
            .on_action(cx.listener(|this, _: &commands::ShowSettings, window, cx| {
                if this.state.revision != 0 && !this.state.resetting {
                    if this.state.page == Page::Connection {
                        this.controls.return_focus = window.focused(cx);
                    }
                    let _ = this.events.try_send(Action::Navigate(Page::Settings));
                }
            }))
            .on_key_down(cx.listener(move |this, event: &KeyDownEvent, window, cx| {
                let key = &event.keystroke;
                if event.is_held {
                    return;
                }
                if key.key == "escape" && page != Page::Connection {
                    let _ = this.events.try_send(Action::Navigate(back));
                } else if key.key == "escape"
                    && view == View::Details
                    && this.panes.drill_in
                    && has_connection
                {
                    this.panes.drill_in = false;
                    this.controls.summary.focus(window, cx);
                    cx.notify();
                } else if key.modifiers.secondary(cx) && key.key == "v" && can_paste {
                    let _ = this.events.try_send(import_clipboard(cx));
                } else {
                    return;
                }
                window.prevent_default();
                cx.stop_propagation();
            }))
            .children(self.feedback_banner(layout, cx));

        let mut content = div()
            .flex()
            .flex_1()
            .min_h_0()
            .flex_col()
            .p(layout.margin)
            .gap(if layout.short { space::MD } else { space::LG });
        if page != Page::Connection {
            return self.secondary_page(root, content, layout, has_connection, window, cx);
        }

        let can_change_view = browser.is_some() && has_connection;
        if let Some(browser) = &browser {
            let search = browser.read(cx).search.clone();
            let input = search.clone();
            let search_exit = self.controls.root.clone();
            let table = browser.read(cx).table.clone();
            let total = self
                .state
                .selected_subscription()
                .map_or(0, |s| s.servers.len());
            root = root
                .on_action(
                    cx.listener(move |this, _: &commands::FindServer, window, cx| {
                        this.panes.drill_in = false;
                        input.update(cx, |field, cx| field.focus(window, cx));
                        cx.notify();
                    }),
                )
                .capture_key_down(move |event, window, cx| {
                    let key = &event.keystroke;
                    if !search.focus_handle(cx).is_focused(window) {
                        return;
                    }
                    if key.key == "down"
                        && !key.modifiers.modified()
                        && table.read(cx).count(total) > 0
                    {
                        table.update(cx, |table, cx| table.focus_row(0, window, cx));
                    } else if key.key == "escape" {
                        search.update(cx, |field, cx| field.set_value("", window, cx));
                        search_exit.focus(window, cx);
                    } else {
                        return;
                    }
                    window.prevent_default();
                    cx.stop_propagation();
                });
        }
        if can_change_view {
            root = root.on_action(cx.listener(
                move |this, _: &commands::ToggleDetails, window, cx| {
                    this.change_details(layout, view == View::Servers, window, cx);
                },
            ));
        }
        content = content.child(self.tools(layout, view, can_change_view, cx));
        let mut body = div().flex().flex_1().min_h_0();
        if view != View::Details
            && let Some(browser) = browser
        {
            body = body.child(
                div()
                    .flex()
                    .flex_col()
                    .min_h_0()
                    .min_w_0()
                    .when(view == View::Split, |col| {
                        col.w(layout.servers).flex_shrink_0()
                    })
                    .when(view == View::Servers, |col| col.flex_1())
                    .bg(rgb(p.panel))
                    .rounded(radius::PANEL)
                    .overflow_hidden()
                    .pb(space::MD)
                    .child(browser.cached(StyleRefinement::default().size_full())),
            );
        }
        if view == View::Split {
            body = body.child(self.divider(layout, window, cx));
            root = root
                .on_mouse_move(cx.listener(move |this, event: &MouseMoveEvent, _, cx| {
                    if let Some(offset) = this.panes.dragging {
                        if event.pressed_button == Some(MouseButton::Left) {
                            this.panes.server_width = layout.resize(event.position.x - offset);
                        } else {
                            this.panes.dragging = None;
                        }
                        cx.notify();
                    }
                }))
                .capture_any_mouse_up(cx.listener(|this, _, _, cx| {
                    if this.panes.dragging.take().is_some() {
                        cx.notify();
                    }
                }));
        } else {
            self.panes.dragging = None;
        }
        if view != View::Servers {
            let details = if has_connection {
                div()
                    .flex()
                    .flex_col()
                    .flex_1()
                    .min_w_0()
                    .items_center()
                    .child(self.connection(window, cx))
                    .child(self.session.clone())
            } else {
                self.empty_state(cx)
            };
            body = body.child(details);
        }
        content = content.child(body);
        if view == View::Servers {
            content = content.child(self.summary(window, cx));
        }
        root.child(content)
    }
}

impl Forby {
    fn sync_page_focus(&mut self, layout: Layout, window: &mut Window, cx: &mut Context<Self>) {
        let page = self.state.page;
        let previous = window.use_keyed_state("workspace", cx, |window, cx| {
            self.controls.root.focus(window, cx);
            let root = self.controls.root.clone();
            cx.on_focus_lost(window, move |_, window, cx| {
                if !window.has_active_prompt() {
                    window
                        .focus_lost_restore_target(cx)
                        .unwrap_or_else(|| root.clone())
                        .focus(window, cx);
                }
            })
            .detach();
            std::cell::Cell::new(Page::Connection)
        });
        let old_page = previous.read(cx).replace(page);
        if old_page != page && !window.has_active_prompt() {
            self.controls.page_scroll.set_offset(Point::default());
            let next = match (old_page, page) {
                (Page::Statistics, Page::Settings) => &self.controls.requests,
                (_, Page::Settings | Page::Subscriptions | Page::Statistics) => &self.controls.back,
                (Page::Subscriptions, _) => &self.controls.subscriptions,
                (Page::Statistics, _)
                    if !self.state.statistics_from_settings && !layout.compact =>
                {
                    &self.controls.requests
                }
                _ => &self.controls.settings,
            };
            if page == Page::Connection
                && let Some(previous) = self.controls.return_focus.take()
            {
                previous.focus(window, cx);
            } else {
                next.focus(window, cx);
            }
        }
    }

    fn secondary_page(
        &mut self,
        mut root: Div,
        mut content: Div,
        layout: Layout,
        has_connection: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Div {
        let p = palette::current();
        let page = self.state.page;
        self.panes.dragging = None;
        let scroll = self.controls.page_scroll.clone();
        root = root.on_key_down(move |event, window, cx| {
            if event.keystroke.modifiers.modified() {
                return;
            }
            let page = scroll.bounds().size.height;
            let top = scroll.offset().y;
            let bottom = -scroll.max_offset().y;
            let y = match event.keystroke.key.as_str() {
                "pageup" => top + page,
                "pagedown" => top - page,
                "home" => px(0.),
                "end" => bottom,
                _ => return,
            };
            scroll.set_offset(point(px(0.), y.max(bottom).min(px(0.))));
            window.refresh();
            window.prevent_default();
            cx.stop_propagation();
        });
        let body = match page {
            Page::Settings => self.settings(window, cx),
            Page::Statistics => div().size_full().child(self.readings.clone()),
            Page::Subscriptions => self.subscriptions(window, cx),
            Page::Connection => unreachable!(),
        };
        let panel = div()
            .flex()
            .flex_col()
            .flex_1()
            .min_h_0()
            .w_full()
            .rounded(radius::PANEL)
            .bg(rgb(p.panel))
            .overflow_hidden()
            .px(if layout.compact {
                space::LG
            } else {
                space::DESKTOP
            })
            .pb(space::LG)
            .child(self.page_header(layout, cx))
            .child(div().min_h_0().flex_1().child(body));
        content = content.items_center().child(panel.max_w(px(876.)));
        if has_connection {
            content = content.child(self.summary(window, cx).max_w(px(876.)));
        }

        root.child(content)
    }

    pub(super) fn change_details(
        &mut self,
        layout: Layout,
        show: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        layout.set_details(&mut self.panes, show);
        if show {
            self.controls.details.focus(window, cx);
        } else {
            self.controls.summary.focus(window, cx);
        }
        cx.notify();
    }

    fn divider(&self, layout: Layout, window: &Window, cx: &Context<Self>) -> impl IntoElement {
        let p = palette::current();
        let highlighted = self.panes.dragging.is_some()
            || (self.controls.divider.is_focused(window) && window.last_input_was_keyboard());
        let help = "Ширина списка серверов · ← → · Двойной щелчок или Enter для сброса";
        div()
            .id("divider")
            .track_focus(&self.controls.divider)
            .role(Role::Splitter)
            .aria_label("Ширина списка серверов")
            .aria_description(help)
            .aria_numeric_value(f32::from(layout.servers) as f64)
            .aria_min_numeric_value(f32::from(Layout::MIN_SERVERS) as f64)
            .aria_max_numeric_value(f32::from(layout.max_servers) as f64)
            .aria_numeric_value_step(16.)
            .tooltip(control::hint(help))
            .group("divider")
            .cursor_col_resize()
            .w(dimensions::DIVIDER)
            .h_full()
            .flex_shrink_0()
            .flex()
            .justify_center()
            .items_center()
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(move |this, event: &MouseDownEvent, window, cx| {
                    this.controls.divider.focus(window, cx);
                    if event.click_count == 2 {
                        this.panes.server_width = None;
                    } else {
                        this.panes.dragging = Some(event.position.x - layout.servers);
                    }
                    cx.notify();
                }),
            )
            .on_key_down(cx.listener(move |this, event: &KeyDownEvent, window, cx| {
                if event.keystroke.modifiers.modified() {
                    return;
                }
                this.panes.server_width = match event.keystroke.key.as_str() {
                    "left" => layout.resize(layout.servers - space::XL),
                    "right" => layout.resize(layout.servers + space::XL),
                    "enter" => None,
                    _ => return,
                };
                window.prevent_default();
                cx.stop_propagation();
                cx.notify();
            }))
            .child(
                div()
                    .w(px(3.))
                    .h(px(48.))
                    .rounded_full()
                    .bg(rgb(if highlighted {
                        p.focus
                    } else {
                        p.control_border
                    }))
                    .group_hover("divider", |d| d.bg(rgb(p.focus))),
            )
    }

    fn feedback_banner(&self, layout: Layout, cx: &Context<Self>) -> Option<Div> {
        let state = &self.state;
        let retry = state.page == Page::Connection
            && state.target_differs()
            && !state.connection_pending()
            && state.want_online;
        let (message, error, dismiss) = if state.worker_lost {
            (
                "Состояние сети неизвестно. Перезапустите Forby.".to_owned(),
                true,
                false,
            )
        } else if let Some((text, error)) = &state.feedback
            && (state.page != Page::Connection || *error && !retry)
        {
            (text.clone(), *error, true)
        } else if retry {
            let name = state.selected_server()?.1.name.as_str();
            let reason = state
                .connection_error
                .unwrap_or("Выбран другой сервер или режим");
            (
                format!("{reason} · {name} · {}", state.mode.label()),
                state.connection_error.is_some(),
                false,
            )
        } else if let Some(error) = state.connection_error {
            if matches!(state.network, worker::Network::Online { .. }) {
                (
                    format!("{error}. Текущее подключение сохранено."),
                    true,
                    false,
                )
            } else {
                (
                    if error == "Ошибка при отключении" {
                        "Проверьте настройки сети. Подробности в журнале."
                    } else {
                        "Проверьте доступность сервера и настройки сети. Подробности в журнале."
                    }
                    .into(),
                    true,
                    false,
                )
            }
        } else if state.want_online
            && state.connection_pending()
            && let worker::Network::Online { server, mode, .. } = &state.network
        {
            (
                format!(
                    "При отмене VPN отключится. Сейчас работает {server} · {}.",
                    mode.label()
                ),
                false,
                false,
            )
        } else if state.busy && !state.subscriptions.is_empty() {
            (
                if state.importing {
                    "Добавляем подписку…"
                } else {
                    "Обновляем подписки…"
                }
                .into(),
                false,
                false,
            )
        } else if let Some((text, error)) = &state.feedback {
            (text.clone(), *error, true)
        } else {
            return None;
        };
        let p = palette::current();
        Some(
            div()
                .flex()
                .flex_shrink_0()
                .items_center()
                .gap(if layout.compact { space::SM } else { space::LG })
                .px(layout.margin)
                .h(dimensions::NOTICE)
                .bg(rgb(if error { p.error_panel } else { p.selected }))
                .text_color(rgb(if error { p.error } else { p.text }))
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .id("notice-text")
                        .role(if error { Role::Alert } else { Role::Status })
                        .aria_label(message.clone())
                        .line_height(px(18.))
                        .overflow_hidden()
                        .tooltip(control::hint(message.clone()))
                        .when(layout.compact && retry, |text| {
                            let name = state
                                .selected_server()
                                .map_or("", |(_, server)| server.name.as_str());
                            text.flex()
                                .flex_col()
                                .child(state.connection_error.unwrap_or("Выбран другой сервер"))
                                .child(flags::label(&format!("{} · {name}", state.mode.label())))
                        })
                        .when(layout.compact && !retry, |text| {
                            text.line_clamp(2).child(message.clone())
                        })
                        .when(!layout.compact, |text| text.child(flags::label(&message))),
                )
                .when(retry, |row| {
                    row.child(control("retry", state.can_select(), Kind::Tool, |b| {
                        b.accessibility_label("Повторить переключение")
                            .child(if layout.compact {
                                "Повторить"
                            } else {
                                "Переключиться"
                            })
                            .on_click(cx.listener(|this, _, _, _| {
                                let _ = this.events.try_send(Action::SwitchSelected);
                            }))
                    }))
                })
                .when(
                    error && state.revision != 0 && state.page != Page::Settings,
                    |row| row.child(self.journal_button(layout.compact, cx)),
                )
                .when(dismiss, |row| {
                    row.child(control("notice-close", true, Kind::Quiet, |b| {
                        b.size(dimensions::BUTTON_HEIGHT)
                            .accessibility_label("Закрыть сообщение")
                            .child(icon(CLOSE_ICON))
                            .on_click(cx.listener(|this, _, _, _| {
                                let _ = this.events.try_send(Action::DismissFeedback);
                            }))
                    }))
                }),
        )
    }

    fn empty_state(&self, cx: &Context<Self>) -> Div {
        let p = palette::current();
        let body = div()
            .relative()
            .flex()
            .flex_col()
            .items_center()
            .justify_center()
            .flex_1()
            .min_h_0()
            .gap(space::XL);
        if self.state.revision == 0 || self.state.closing || self.state.resetting {
            return body
                .when(!self.state.worker_lost, |b| b.child(spinner("loading")))
                .child(self.state.status().label());
        }
        if !self.state.subscriptions.is_empty() {
            return body
                .child(icon(LAYERS_ICON).size(px(32.)).text_color(rgb(p.primary)))
                .child("Нет доступных серверов")
                .child(control(
                    "refresh-empty",
                    self.state.can_edit(),
                    Kind::Tool,
                    |b| {
                        b.child(icon(REFRESH_ICON))
                            .child("Обновить подписки")
                            .on_click(cx.listener(|this, _, _, _| {
                                let _ = this.events.try_send(Action::Refresh);
                            }))
                    },
                ));
        }
        body.child(
            div()
                .flex()
                .flex_col()
                .items_center()
                .gap(space::LG)
                .child(icon(LAYERS_ICON).size(px(38.)).text_color(rgb(p.primary)))
                .child(
                    div()
                        .text_size(typography::WELCOME)
                        .font_weight(typography::EMPHASIS)
                        .child("Добавьте подписку"),
                )
                .child(
                    div()
                        .text_size(typography::BODY)
                        .text_center()
                        .text_color(rgb(p.muted_text))
                        .child("Скопируйте ссылку у вашего VPN-провайдера или vless://-ссылку."),
                ),
        )
        .child(self.import_button(false, cx))
        .child(
            div()
                .text_color(rgb(p.muted_text))
                .child(if cfg!(target_os = "macos") {
                    "⌘V"
                } else {
                    "Ctrl+V"
                }),
        )
    }
}
