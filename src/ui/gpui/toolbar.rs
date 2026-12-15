use super::*;

impl Forby {
    pub(super) fn subscription_picker(
        &self,
        compact: bool,
        cx: &Context<Self>,
    ) -> control::Control {
        let state = &self.state;
        let p = palette::current();
        let sub = state.selected_subscription();
        let title = sub.map_or("Подписки", |s| s.title.as_str());
        let info = sub.and_then(|s| s.user_info.as_ref());
        let expiry = info.and_then(|v| subscription_expiry(v.expires_at, profiles::now()));
        let traffic = info.and_then(subscription_traffic);
        let warning = info.is_some_and(|v| {
            v.expires_at.is_some_and(|end| end != 0 && end <= profiles::now())
                || matches!((v.used_bytes,v.total_bytes),(Some(used), Some(total)) if total > 0 && used >= total)
        });
        let subtitle = [traffic, expiry]
            .into_iter()
            .flatten()
            .collect::<Vec<_>>()
            .join(" · ");
        let label = format!("Подписки · {title}  {subtitle}");
        control("subscriptions", state.revision != 0, Kind::Tool, |b| {
            b.track_focus(&self.controls.subscriptions)
                .h(dimensions::TOP_BAR)
                .w_full()
                .flex_shrink_0()
                .px(if compact { space::MD } else { space::XL })
                .gap(if compact { space::SM } else { space::LG })
                .rounded(radius::PANEL)
                .accessibility_label(label.clone())
                .tooltip(control::hint(label))
                .when(!compact, |b| {
                    b.child(
                        icon(LAYERS_ICON)
                            .size(px(20.))
                            .text_color(rgb(p.muted_text)),
                    )
                })
                .child(
                    div()
                        .flex()
                        .flex_col()
                        .items_start()
                        .gap(space::SM)
                        .line_height(px(17.))
                        .flex_1()
                        .min_w_0()
                        .child(
                            flags::label(title)
                                .max_w_full()
                                .text_size(typography::LARGE)
                                .font_weight(typography::EMPHASIS),
                        )
                        .when(!subtitle.is_empty(), |d| {
                            d.child(
                                div()
                                    .max_w_full()
                                    .truncate()
                                    .text_size(typography::CAPTION)
                                    .text_color(rgb(if warning { p.error } else { p.muted_text }))
                                    .child(subtitle),
                            )
                        }),
                )
                .child(
                    icon(CHEVRON_ICON)
                        .size(px(16.))
                        .text_color(rgb(p.muted_text)),
                )
                .on_click(cx.listener(|this, _, _, _| {
                    let _ = this.events.try_send(Action::Navigate(Page::Subscriptions));
                }))
        })
    }

    pub(super) fn tools(
        &self,
        layout: layout::Layout,
        view: layout::View,
        has_list: bool,
        cx: &Context<Self>,
    ) -> Div {
        use layout::View;
        let p = palette::current();
        let enabled = self.state.revision != 0 && !self.state.closing && !self.state.resetting;
        let compact = layout.compact;
        let settings = control("settings", enabled, Kind::Tool, |b| {
            b.h_full()
                .track_focus(&self.controls.settings)
                .px(if compact { space::LG } else { space::XL })
                .rounded(radius::PANEL)
                .gap(space::MD)
                .accessibility_label("Настройки")
                .tooltip(control::hint(if cfg!(target_os = "macos") {
                    "Настройки · ⌘,"
                } else {
                    "Настройки · Ctrl+,"
                }))
                .child(icon(SETTINGS_ICON).text_color(rgb(p.muted_text)))
                .on_click(cx.listener(|this, _, _, _| {
                    let _ = this.events.try_send(Action::Navigate(Page::Settings));
                }))
        });
        let expanded = view != View::Servers;
        let show_back = has_list && !layout.split && expanded;
        let label = if show_back {
            "К списку серверов"
        } else if expanded {
            "Скрыть сведения"
        } else {
            "Показать сведения"
        };
        let details = control("details", true, Kind::Tool, |b| {
            b.h_full()
                .px(space::XL)
                .rounded(radius::PANEL)
                .track_focus(&self.controls.details)
                .aria_expanded(expanded)
                .accessibility_label(label)
                .tooltip(control::hint(format!(
                    "{label} · {}",
                    if cfg!(target_os = "macos") {
                        "⌘I"
                    } else {
                        "Ctrl+I"
                    }
                )))
                .child(
                    icon(if show_back { BACK_ICON } else { PANEL_ICON })
                        .text_color(rgb(p.muted_text)),
                )
                .when(show_back, |b| b.child("Серверы"))
                .on_click(cx.listener(move |this, _, window, cx| {
                    this.change_details(layout, !expanded, window, cx);
                }))
        });
        let mut bar = div()
            .flex()
            .items_center()
            .flex_shrink_0()
            .gap(space::MD)
            .h(dimensions::TOP_BAR);
        if show_back {
            bar = bar.child(details).child(div().flex_1());
        } else {
            let width = if view == View::Split {
                layout.servers
            } else {
                px(310.)
            };
            let refresh = control(
                "refresh-selected",
                self.state.can_edit() && self.state.selected_subscription().is_some(),
                Kind::Tool,
                |b| {
                    b.h_full()
                        .px(space::LG)
                        .rounded(radius::PANEL)
                        .accessibility_label("Обновить выбранную подписку")
                        .tooltip(control::hint("Обновить выбранную подписку"))
                        .child(icon(REFRESH_ICON).text_color(rgb(p.muted_text)))
                        .on_click(cx.listener(|this, _, _, _| {
                            let _ = this.events.try_send(Action::RefreshSelected);
                        }))
                },
            );
            bar = bar
                .child(
                    div()
                        .flex()
                        .items_center()
                        .gap(space::SM)
                        .h(dimensions::TOP_BAR)
                        .min_w_0()
                        .w(width)
                        .child(
                            div()
                                .flex_1()
                                .min_w_0()
                                .child(self.subscription_picker(compact, cx)),
                        )
                        .child(refresh),
                )
                .child(div().flex_1().min_w_0());
        }
        bar.when(self.state.selected_server().is_some(), |bar| {
            bar.child(self.mode_menu(layout.compact_mode))
        })
        .child(settings)
    }

    fn requests_button(&self, enabled: bool, cx: &Context<Self>) -> control::Control {
        control(
            "requests",
            enabled,
            if self.state.page == Page::Connection {
                Kind::Tool
            } else {
                Kind::Quiet
            },
            |b| {
                b.track_focus(&self.controls.requests)
                    .when(self.state.page == Page::Connection, |b| {
                        b.h_full().rounded(radius::PANEL).px(space::LG)
                    })
                    .child(icon(STATISTICS_ICON).text_color(rgb(palette::current().muted_text)))
                    .accessibility_label("Статистика запросов")
                    .tooltip(control::hint("Статистика запросов"))
                    .child("Запросы")
                    .on_click(cx.listener(|this, _, _, _| {
                        let _ = this.events.try_send(Action::Navigate(Page::Statistics));
                    }))
            },
        )
    }

    pub(super) fn page_header(&self, layout: layout::Layout, cx: &Context<Self>) -> Div {
        let compact = layout.compact;
        let title = match self.state.page {
            Page::Settings => "Настройки",
            Page::Subscriptions => "Подписки",
            Page::Statistics => "Запросы",
            Page::Connection => unreachable!(),
        };
        let back = self.state.back_page();
        let mut header = div()
            .flex()
            .items_center()
            .flex_shrink_0()
            .h(dimensions::SERVER_TOOLBAR)
            .gap(if compact { space::SM } else { space::LG })
            .child(control("back", true, Kind::Quiet, |b| {
                b.track_focus(&self.controls.back)
                    .size(dimensions::BUTTON_HEIGHT)
                    .accessibility_label("Назад")
                    .tooltip(control::hint("Назад · Esc"))
                    .child(icon(BACK_ICON))
                    .on_click(cx.listener(move |this, _, _, _| {
                        let _ = this.events.try_send(Action::Navigate(back));
                    }))
            }))
            .child(
                div()
                    .id("page-title")
                    .role(Role::Heading)
                    .aria_label(title)
                    .text_size(typography::TITLE)
                    .font_weight(typography::EMPHASIS)
                    .child(title),
            )
            .child(div().flex_1());
        match self.state.page {
            Page::Settings => header
                .child(self.requests_button(true, cx))
                .child(self.journal_button(compact, cx)),
            Page::Subscriptions => {
                if !self.state.subscriptions.is_empty() {
                    let text = if self.state.subscriptions.len() == 1 {
                        "Обновить"
                    } else {
                        "Обновить все"
                    };
                    header = header.child(control(
                        "refresh",
                        self.state.can_edit(),
                        Kind::Quiet,
                        |b| {
                            b.accessibility_label("Обновить подписки")
                                .tooltip(control::hint("Обновить подписки"))
                                .child(
                                    icon(REFRESH_ICON)
                                        .text_color(rgb(palette::current().muted_text)),
                                )
                                .when(!compact, |b| b.child(text))
                                .on_click(cx.listener(|this, _, _, _| {
                                    let _ = this.events.try_send(Action::Refresh);
                                }))
                        },
                    ));
                }
                header.child(self.import_button(compact, cx))
            }
            _ => header,
        }
    }

    fn mode_menu(&self, compact: bool) -> Popover {
        let mode = self.state.mode;
        let enabled = self.state.can_select();
        let events = self.events.clone();
        let online = self.state.want_online;
        let trigger = self.controls.mode.clone();
        let handles = self.controls.modes.clone();
        let start = MODES
            .iter()
            .position(|&item| item == mode)
            .unwrap_or_default();
        Popover::new("mode-select")
            .track_focus(&handles[start])
            .anchor(Anchor::TopRight)
            .offset(space::MD)
            .trigger_with(move |open, _, _| {
                let p = palette::current();
                control("mode", enabled, Kind::Tool, |b| {
                    b.track_focus(&trigger)
                        .tooltip(control::hint("Режим подключения"))
                        .px(if compact { space::MD } else { space::XL })
                        .h(dimensions::TOP_BAR)
                        .rounded(radius::PANEL)
                        .gap(space::MD)
                        .accessibility_label(format!("Режим подключения, {}", mode.label()))
                        .aria_expanded(open)
                        .when(!compact, |b| {
                            b.child(div().text_color(rgb(p.muted_text)).child("Режим"))
                        })
                        .child(
                            div()
                                .text_size(typography::LARGE)
                                .font_weight(typography::EMPHASIS)
                                .child(mode.label()),
                        )
                        .child(
                            icon(CHEVRON_ICON)
                                .size(px(16.))
                                .text_color(rgb(p.muted_text)),
                        )
                })
                .into_any_element()
            })
            .content(move |_, _, cx| {
                let p = palette::current();
                let notes = [
                    "Только приложения с системным прокси",
                    "Через виртуальный сетевой интерфейс",
                    "TUN и системный прокси одновременно",
                ];
                menu_panel()
                    .w(px(330.))
                    .on_key_down({
                        let handles = handles.clone();
                        move |event, window, cx| {
                            if event.keystroke.modifiers.modified() {
                                return;
                            }
                            let Some(current) = handles.iter().position(|h| h.is_focused(window))
                            else {
                                return;
                            };
                            let next = match event.keystroke.key.as_str() {
                                "up" | "left" => (current + handles.len() - 1) % handles.len(),
                                "down" | "right" => (current + 1) % handles.len(),
                                "home" => 0,
                                "end" => handles.len() - 1,
                                _ => return,
                            };
                            handles[next].focus(window, cx);
                            window.prevent_default();
                            cx.stop_propagation();
                        }
                    })
                    .children(MODES.into_iter().zip(notes).enumerate().map(
                        |(index, (item, detail))| {
                            let active = mode == item;
                            let events = events.clone();
                            control(item.label(), enabled, Kind::Row(active), |b| {
                                b.h(px(60.))
                                    .track_focus(&handles[index])
                                    .accessibility_label(format!("{} · {detail}", item.label()))
                                    .w_full()
                                    .justify_between()
                                    .selected(active)
                                    .aria_toggled(active.into())
                                    .child(
                                        div()
                                            .flex()
                                            .flex_col()
                                            .items_start()
                                            .gap(space::SM)
                                            .line_height(px(17.))
                                            .child(
                                                div()
                                                    .font_weight(typography::EMPHASIS)
                                                    .child(item.label()),
                                            )
                                            .child(
                                                div()
                                                    .text_color(rgb(p.muted_text))
                                                    .text_size(typography::CAPTION)
                                                    .child(detail),
                                            ),
                                    )
                                    .when(active, |b| b.child(icon(CHECK_ICON)))
                                    .on_click(cx.listener(move |popover, _, window, cx| {
                                        popover.dismiss(window, cx);
                                        if !active {
                                            let _ = events.try_send(Action::SetMode { mode: item });
                                        }
                                    }))
                            })
                        },
                    ))
                    .when(online, |d| {
                        d.child(menu_separator()).child(
                            div()
                                .p(space::MD)
                                .text_color(rgb(p.muted_text))
                                .child("Смена режима переподключит VPN."),
                        )
                    })
            })
    }

    pub(super) fn journal_button(&self, compact: bool, cx: &Context<Self>) -> control::Control {
        control("journal", true, Kind::Quiet, |b| {
            b.accessibility_label("Открыть журнал")
                .tooltip(control::hint("Открыть журнал"))
                .child(icon(JOURNAL_ICON).text_color(rgb(palette::current().muted_text)))
                .when(!compact, |b| b.child("Открыть журнал"))
                .on_click(cx.listener(|this, _, _, _| {
                    let _ = this.events.try_send(Action::Journal);
                }))
        })
    }

    pub(super) fn import_button(&self, compact: bool, cx: &Context<Self>) -> control::Control {
        let enabled = self.state.can_edit();
        let label = if self.state.importing {
            "Добавляем подписку…"
        } else if self.state.subscriptions.is_empty() {
            "Вставить ссылку из буфера"
        } else {
            "Добавить из буфера"
        };
        control(
            "paste",
            enabled,
            Kind::Primary(super::super::ConnectionStatus::Offline.button_colors(enabled)),
            |b| {
                b.px(if compact { space::MD } else { space::XL })
                    .accessibility_label(label)
                    .tooltip(control::hint(label))
                    .gap(space::MD)
                    .h(if compact {
                        dimensions::BUTTON_HEIGHT
                    } else {
                        px(44.)
                    })
                    .rounded(radius::PRIMARY)
                    .font_weight(typography::EMPHASIS)
                    .when(self.state.importing, |b| b.child(spinner("importing")))
                    .when(!self.state.importing, |b| {
                        b.child(icon(PASTE_ICON).text_color(rgb(palette::current().primary_text)))
                    })
                    .child(if compact { "Из буфера" } else { label })
                    .on_click(cx.listener(|this, _, _, cx| {
                        let _ = this.events.try_send(import_clipboard(cx));
                    }))
            },
        )
    }
}
