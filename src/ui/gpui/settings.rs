use super::*;

impl Forby {
    pub(super) fn settings(&self, window: &mut Window, cx: &mut Context<Self>) -> Div {
        let compact = window.viewport_size().width < px(660.);
        let handle = self.controls.page_scroll.clone();
        let state = &self.state;
        let p = palette::current();
        let editable = state.revision != 0 && !state.closing && !state.resetting;
        let mut switch =
            |id: &'static str, label: &'static str, on: bool, action: fn(bool) -> Action| {
                let position = control::position(id, on, window, cx);
                let tint = control::tint(id, on, window, cx);
                let travel = dimensions::SWITCH_WIDTH - dimensions::SWITCH_HEIGHT;
                let track = div()
                    .relative()
                    .w(dimensions::SWITCH_WIDTH)
                    .h(dimensions::SWITCH_HEIGHT)
                    .rounded_full()
                    .bg(tint.interpolate(rgb(p.disabled_text), rgb(p.primary)))
                    .child(
                        div()
                            .absolute()
                            .top(space::SWITCH_INSET)
                            .left(space::SWITCH_INSET + travel * position)
                            .size(dimensions::SWITCH_KNOB)
                            .rounded_full()
                            .bg(rgb(p.primary_text)),
                    );
                control(id, editable, Kind::Quiet, |b| {
                    b.role(Role::Switch)
                        .aria_toggled(on.into())
                        .selected(on)
                        .accessibility_label(label)
                        .child(track)
                        .on_click(cx.listener(move |this, _, _, _| {
                            let _ = this.events.try_send(action(!on));
                        }))
                })
            };
        let autostart = switch(
            "autostart",
            "Автозапуск",
            state.autostart,
            Action::SetAutostart,
        );
        let ping = switch(
            "startup-ping",
            "Проверка пинга при запуске",
            state.startup_ping,
            Action::SetStartupPing,
        );
        use profiles::Appearance;
        let themes = div()
            .w_full()
            .flex()
            .flex_wrap()
            .gap(space::SM)
            .p(space::SM)
            .rounded(radius::GROUP)
            .bg(rgb(p.canvas))
            .children(palette::THEMES.iter().map(|&(theme, name, sample)| {
                let active = state.appearance == theme;
                control(name, editable, Kind::Row(active), |b| {
                    b.aria_toggled(active.into())
                        .accessibility_label(format!("Тема · {name}"))
                        .selected(active)
                        .h(dimensions::BUTTON_HEIGHT)
                        .w(dimensions::THEME_WIDTH)
                        .when(theme != Appearance::System, |b| {
                            b.child(div().flex().gap(space::XS).children(
                                [sample.panel, sample.primary, sample.disconnect].map(|color| {
                                    div()
                                        .size(dimensions::STATUS_DOT)
                                        .rounded_full()
                                        .bg(rgb(color))
                                }),
                            ))
                        })
                        .child(name)
                        .when(active, |b| {
                            b.child(
                                icon(CHECK_ICON)
                                    .size(dimensions::MENU_ICON)
                                    .text_color(rgb(p.focus)),
                            )
                        })
                        .on_click(cx.listener(move |this, _, _, _| {
                            if !active {
                                let _ = this.events.try_send(Action::SetAppearance(theme));
                            }
                        }))
                })
            }));
        let ping_type = div()
            .flex()
            .gap(space::SM)
            .p(space::SM)
            .rounded(radius::GROUP)
            .bg(rgb(p.canvas))
            .children(
                [profiles::PingType::Tcp, profiles::PingType::HttpsGet]
                    .into_iter()
                    .map(|kind| {
                        let name = kind.label();
                        let active = state.ping_type == kind;
                        control(name, editable, Kind::Row(active), |b| {
                            b.aria_toggled(active.into())
                                .accessibility_label(format!("Тип пинга · {name}"))
                                .selected(active)
                                .h(px(32.))
                                .w(px(104.))
                                .child(name)
                                .when(active, |b| {
                                    b.child(
                                        icon(CHECK_ICON)
                                            .size(dimensions::MENU_ICON)
                                            .text_color(rgb(p.primary)),
                                    )
                                })
                                .on_click(cx.listener(move |this, _, _, _| {
                                    if !active {
                                        let _ = this.events.try_send(Action::SetPingType(kind));
                                    }
                                }))
                        })
                    }),
            );
        let reset = control("reset", state.can_reset(), Kind::Danger, |b| {
            b.child(icon(TRASH_ICON).text_color(rgb(p.error)))
                .child(div().text_color(rgb(p.error)).child("Сбросить Forby…"))
                .on_click(cx.listener(|this, _, _, _| {
                    let _ = this.events.try_send(Action::Reset);
                }))
        });
        let mut row = |index, title: &'static str, note: &'static str| {
            super::scroll_row("setting", index, &handle, window, cx)
                .flex()
                .items_center()
                .gap(space::MD)
                .when(index == 0 || (compact && matches!(index, 3 | 4)), |r| {
                    r.flex_col().items_start().flex_shrink_0()
                })
                .py(space::XL)
                .border_t_1()
                .border_color(rgb(p.surface_border))
                .child(
                    div()
                        .flex()
                        .flex_col()
                        .when(index != 0, |label| label.flex_1())
                        .min_w_0()
                        .gap(space::XS)
                        .child(
                            div()
                                .text_size(typography::DETAIL)
                                .font_weight(typography::EMPHASIS)
                                .child(title),
                        )
                        .child(div().text_color(rgb(p.muted_text)).child(note)),
                )
        };
        let list = div()
            .id("settings-scroll-list")
            .size_full()
            .overflow_y_scroll()
            .track_scroll(&handle)
            .child(row(0, "Тема", "Системная тема следует настройкам устройства.").child(themes))
            .child(
                row(
                    1,
                    "Автозапуск",
                    "При входе в систему запускать Forby и подключаться к сохранённому серверу.",
                )
                .child(autostart),
            )
            .child(
                row(
                    2,
                    "Проверка пинга",
                    "Измерять задержку серверов при запуске Forby.",
                )
                .child(ping),
            )
            .child(
                row(
                    3,
                    "Тип пинга",
                    "TCP проверяет соединение с портом сервера, HTTPS GET — реальный запрос через сервер.",
                )
                .child(ping_type),
            )
            .child(
                row(
                    4,
                    "Полный сброс",
                    "Отключить VPN, удалить подписки, статистику, журнал и настройки.",
                )
                .child(reset),
            );
        div()
            .size_full()
            .relative()
            .child(list)
            .child(scrollbar(&handle))
    }
}
