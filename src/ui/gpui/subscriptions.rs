use super::*;

impl Forby {
    pub(super) fn subscriptions(&self, window: &mut Window, cx: &mut Context<Self>) -> Div {
        let state = &self.state;
        let p = palette::current();
        let handle = self.controls.page_scroll.clone();
        let compact = window.viewport_size().width < dimensions::SPLIT_WIDTH;
        if state.subscriptions.is_empty() {
            return div().flex().flex_col().size_full().child(
                div()
                    .flex()
                    .flex_1()
                    .items_center()
                    .justify_center()
                    .text_color(rgb(p.muted_text))
                    .child("Скопируйте ссылку провайдера или vless://-ссылку и добавьте её из буфера обмена."),
            );
        }
        let list = div()
            .id("subscriptions-list")
            .size_full()
            .overflow_y_scroll()
            .track_scroll(&handle)
            .children(state.subscriptions.iter().enumerate().map(|(index, sub)| {
                let active = Some(index) == List::Subscriptions.selected(state);
                let revision = state.revision;
                let available = !sub.servers.is_empty();
                let select = control(
                    ("subscription", index),
                    state.can_select() && available,
                    Kind::Row(active),
                    |b| {
                        let label = if active {
                            "К серверам"
                        } else if state.want_online {
                            "Переключиться"
                        } else {
                            "Выбрать"
                        };
                        b.w(if compact { px(140.) } else { px(152.) })
                            .aria_selected(active)
                            .accessibility_label(format!("{label} · {}", sub.title))
                            .when(active, |b| {
                                b.child(icon(CHECK_ICON).text_color(rgb(p.primary)))
                            })
                            .child(label)
                            .when(!active && state.want_online, |b| {
                                b.tooltip(control::hint(
                                    "VPN переподключится к первому серверу подписки",
                                ))
                            })
                            .on_click(cx.listener(move |this, _, _, _| {
                                let _ = this.events.try_send(Action::SelectRow {
                                    revision,
                                    list: List::Subscriptions,
                                    row: index,
                                });
                            }))
                    },
                );
                let remove = control(
                    ("delete", index),
                    state.can_edit() && available,
                    Kind::Quiet,
                    |b| {
                        b.size(dimensions::BUTTON_HEIGHT)
                            .px_0()
                            .child(icon(TRASH_ICON).text_color(rgb(p.error)))
                            .accessibility_label(format!("Удалить подписку {}", sub.title))
                            .tooltip(control::hint("Удалить подписку…"))
                            .on_click(cx.listener(move |this, _, _, _| {
                                let _ = this.events.try_send(Action::Remove {
                                    revision,
                                    subscription: index,
                                });
                            }))
                    },
                );
                let info = div()
                    .flex()
                    .min_w_0()
                    .items_center()
                    .gap(space::MD)
                    .when(!compact, |row| row.flex_1())
                    .when(compact, |row| row.w_full())
                    .child(icon(LAYERS_ICON).size(px(24.)).text_color(rgb(if active {
                        p.primary
                    } else {
                        p.muted_text
                    })))
                    .child(
                        div()
                            .flex()
                            .flex_col()
                            .flex_1()
                            .min_w_0()
                            .gap(space::SM)
                            .child(
                                div()
                                    .id(("subscription-title", index))
                                    .text_size(px(16.))
                                    .font_weight(typography::EMPHASIS)
                                    .tooltip(control::hint(sub.title.clone()))
                                    .child(flags::label(&sub.title)),
                            )
                            .child(summary(sub)),
                    );
                let actions = div()
                    .flex()
                    .items_center()
                    .gap(space::SM)
                    .when(compact, |row| row.w_full().justify_end())
                    .when_some(sub.support.clone(), |row, url| {
                        row.child(control(("support", index), true, Kind::Quiet, |b| {
                            b.role(Role::Link)
                                .accessibility_label(format!("Поддержка · {}", sub.title))
                                .child("Поддержка")
                                .child(icon(SUPPORT_ICON).size(dimensions::MENU_ICON))
                                .on_click(move |_, _, cx| cx.open_url(&url))
                        }))
                    })
                    .child(select)
                    .child(remove);
                super::scroll_row("subscription-row", index, &handle, window, cx)
                    .flex()
                    .items_center()
                    .gap(space::MD)
                    .py(space::LG)
                    .when(compact, |r| r.flex_col())
                    .border_t_1()
                    .border_color(rgb(p.surface_border))
                    .child(info)
                    .child(actions)
            }));
        div().flex().flex_col().size_full().child(
            div()
                .relative()
                .flex_1()
                .min_h_0()
                .child(list)
                .child(scrollbar(&handle)),
        )
    }
}

fn summary(sub: &SubscriptionRow) -> Div {
    let p = palette::current();
    let mut line = div()
        .flex()
        .items_center()
        .gap(space::MD)
        .text_color(rgb(p.muted_text))
        .text_size(px(13.))
        .child(format!("Серверов  {}", sub.servers.len()));
    if let Some(info) = &sub.user_info {
        let now = profiles::now();
        let exhausted = matches!((info.used_bytes,info.total_bytes),(Some(used),Some(total)) if total > 0 && used >= total);
        let expired = info.expires_at.is_some_and(|end| end != 0 && end <= now);
        for (symbol, text, warning) in [
            (TRAFFIC_ICON, subscription_traffic(info), exhausted),
            (
                CLOCK_ICON,
                subscription_expiry(info.expires_at, now),
                expired,
            ),
        ] {
            if let Some(label) = text {
                let color = if warning { p.error } else { p.muted_text };
                line = line.child(
                    div()
                        .flex()
                        .items_center()
                        .gap(space::SM)
                        .text_color(rgb(color))
                        .child(
                            icon(symbol)
                                .size(dimensions::MENU_ICON)
                                .text_color(rgb(color)),
                        )
                        .child(div().min_w_0().truncate().child(label)),
                );
            }
        }
    }
    line
}
