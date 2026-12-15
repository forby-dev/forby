use super::*;
use crate::ui::ConnectionStatus;
use control::{Colors, swap};

pub(super) fn elapsed_time(since: Instant) -> String {
    let t = since.elapsed().as_secs();
    format!("{:02}:{:02}:{:02}", t / 3600, t / 60 % 60, t % 60)
}

impl ConnectionStatus {
    fn tint(self) -> u32 {
        match self {
            Self::Offline => palette::current().muted_text,
            Self::Pending(_) => palette::current().pending,
            Self::Online => palette::current().online,
            Self::Error(_) => palette::current().error,
        }
    }

    pub(super) fn button_colors(self, enabled: bool) -> Colors {
        match (self, enabled) {
            (_, false) => Colors::new(
                palette::current().primary_disabled,
                palette::current().disabled_text,
            ),
            (Self::Offline, _) => {
                Colors::new(palette::current().primary, palette::current().primary_text)
            }
            (Self::Online, _) => Colors::new(
                palette::current().disconnect,
                palette::current().primary_text,
            ),
            (Self::Pending(_), _) => {
                Colors::new(palette::current().pending_panel, palette::current().pending)
            }
            (Self::Error(_), _) => {
                Colors::new(palette::current().primary, palette::current().primary_text)
            }
        }
    }
}

impl Forby {
    pub(super) fn connection(&self, window: &mut Window, cx: &mut Context<Self>) -> Div {
        let p = palette::current();
        let state = &self.state;
        let status = state.status();
        let short = window.viewport_size().height < px(510.);
        let (name, protocol) = state
            .connection_profile()
            .unwrap_or(("Выберите сервер", ""));
        let mode = match state.network {
            worker::Network::Online { mode, .. } if !state.connection_pending() => mode,
            _ => state.mode,
        };
        let details = if mode != state.mode || state.selected_server().is_none() {
            format!("{} · {}", mode.label(), protocol.to_uppercase())
        } else {
            protocol.to_uppercase()
        };
        let badge = div()
            .id("status")
            .role(Role::Status)
            .aria_label(format!("{} · {name}", status.label()))
            .px(space::LG)
            .py(space::SM)
            .rounded_full()
            .bg(rgb(status.tint()).opacity(0.09))
            .flex()
            .gap(space::MD)
            .items_center()
            .text_color(rgb(status.tint()))
            .text_size(typography::LARGE)
            .when(matches!(status, ConnectionStatus::Pending(_)), |row| {
                row.child(spinner("connecting"))
            })
            .when(status == ConnectionStatus::Online, |row| {
                row.child(icon(SHIELD_ICON).text_color(rgb(status.tint())))
            })
            .when(
                matches!(
                    status,
                    ConnectionStatus::Offline | ConnectionStatus::Error(_)
                ),
                |row| row.child(div().size(px(8.)).rounded_full().bg(rgb(status.tint()))),
            )
            .child(status.label());
        let title = div()
            .id("current-server")
            .max_w_full()
            .text_size(if short { px(24.) } else { typography::WELCOME })
            .font_weight(typography::EMPHASIS)
            .tooltip(control::hint(format!("{name} · {details}")))
            .child(flags::prominent_label(name));
        let divider = || {
            div()
                .w(px(1.))
                .h(px(14.))
                .flex_shrink_0()
                .bg(rgb(p.control_border))
        };
        let mut checks = div()
            .flex()
            .items_center()
            .justify_center()
            .gap(if window.viewport_size().width < px(560.) {
                space::SM
            } else {
                space::MD
            })
            .max_w_full()
            .h(dimensions::BUTTON_HEIGHT)
            .text_color(rgb(p.muted_text))
            .child(div().truncate().min_w_0().child(details));
        if let Some((target, server)) = state.selected_server()
            && (!state.target_differs() || state.connection_pending())
        {
            let (latency, _) = latency_label(state, server.tcp_latency, false);
            let (https, color) = https_label(state, target);
            let known = state.checks.contains_key(&target);
            let label = if known {
                format!("HTTPS  {https}")
            } else {
                "Проверить HTTPS".into()
            };
            let stale = latency.ends_with('*') || https.ends_with('*');
            let hint = if stale {
                "Проверить по HTTPS. * Результату больше 10 минут"
            } else {
                "Проверить доступность сервера по HTTPS"
            };
            checks = checks
                .child(divider())
                .child(
                    div()
                        .flex_shrink_0()
                        .child(format!("{}  {latency}", state.ping_type.label())),
                )
                .child(divider())
                .child(control(
                    "check-selected",
                    state.can_check(target),
                    Kind::Quiet,
                    |b| {
                        b.px(space::MD)
                            .flex_shrink_0()
                            .tooltip(control::hint(hint))
                            .accessibility_label(format!("Проверить по HTTPS, {name}, {https}"))
                            .child(
                                icon(REFRESH_ICON)
                                    .size(px(14.))
                                    .text_color(rgb(p.muted_text)),
                            )
                            .child(
                                div()
                                    .text_color(rgb(if known { color } else { p.muted_text }))
                                    .child(label),
                            )
                            .on_click(cx.listener(move |this, _, _, _| {
                                let _ = this.events.try_send(Action::CheckServer(target));
                            }))
                    },
                ));
        }
        div()
            .flex()
            .flex_1()
            .min_h_0()
            .flex_col()
            .items_center()
            .justify_center()
            .w_full()
            .gap(if short { space::SM } else { space::XL })
            .child(badge)
            .child(title)
            .child(self.toggle(status, false, window, cx))
            .child(checks)
    }

    pub(super) fn summary(&self, window: &mut Window, cx: &mut Context<Self>) -> Div {
        let p = palette::current();
        let status = self.state.status();
        let (name, _) = self
            .state
            .connection_profile()
            .unwrap_or(("Выберите сервер", ""));
        let layout = layout::Layout::new(window.viewport_size(), self.panes.server_width);
        let mode = match self.state.network {
            worker::Network::Online { mode, .. } if !self.state.connection_pending() => mode,
            _ => self.state.mode,
        };
        let status_text = if matches!(status, ConnectionStatus::Online | ConnectionStatus::Offline)
        {
            format!("{} · {}", status.label(), mode.label())
        } else {
            status.label().to_string()
        };
        let hint = format!("Сведения о подключении · {status_text} · {name}");
        let details = control("summary", true, Kind::Quiet, |b| {
            b.track_focus(&self.controls.summary)
                .flex_1()
                .min_w_0()
                .h_full()
                .justify_start()
                .gap(space::MD)
                .accessibility_label(hint.clone())
                .tooltip(control::hint(hint))
                .child(
                    div()
                        .flex()
                        .flex_col()
                        .items_start()
                        .min_w_0()
                        .gap(space::SM)
                        .child(
                            div()
                                .text_size(typography::CAPTION)
                                .text_color(rgb(status.tint()))
                                .line_height(px(16.))
                                .truncate()
                                .max_w_full()
                                .child(status_text),
                        )
                        .child(
                            flags::label(name)
                                .max_w_full()
                                .line_height(px(20.))
                                .font_weight(typography::EMPHASIS),
                        ),
                )
                .child(
                    icon(CHEVRON_ICON)
                        .size(px(16.))
                        .text_color(rgb(p.muted_text))
                        .with_transformation(Transformation::rotate(radians(std::f32::consts::PI))),
                )
                .on_click(cx.listener(move |this, _, window, cx| {
                    if this.state.page != Page::Connection {
                        let _ = this.events.try_send(Action::Navigate(Page::Connection));
                    }
                    this.change_details(layout, true, window, cx);
                }))
        });
        div()
            .flex()
            .w_full()
            .h(dimensions::SUMMARY)
            .flex_shrink_0()
            .items_center()
            .gap(space::MD)
            .p(space::MD)
            .bg(rgb(p.panel))
            .rounded(radius::PANEL)
            .child(details)
            .child(self.toggle(status, true, window, cx))
    }

    fn toggle(
        &self,
        status: ConnectionStatus,
        summary: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> control::Control {
        let short = window.viewport_size().height < px(510.);
        let enabled = self.state.can_toggle();
        let retry = self.state.toggle_label() == "Повторить";
        let (label, symbol) = if retry {
            ("Повторить", REFRESH_ICON)
        } else if matches!(status, ConnectionStatus::Pending(_)) {
            (self.state.toggle_label(), CLOSE_ICON)
        } else {
            (
                match status {
                    ConnectionStatus::Offline => "Подключиться",
                    ConnectionStatus::Online => "Отключиться",
                    _ => self.state.toggle_label(),
                },
                POWER_ICON,
            )
        };
        let face = swap(
            "action-face",
            (label, symbol, enabled, status.button_colors(enabled).text),
            dimensions::ACTION_FACE,
            window,
            cx,
            |&(label, symbol, enabled, tint)| {
                div()
                    .flex()
                    .items_center()
                    .justify_center()
                    .gap(space::MD)
                    .when(enabled, |row| {
                        row.child(icon(symbol).size(dimensions::POWER_ICON).text_color(tint))
                    })
                    .child(label)
            },
        )
        .flex_1();
        control(
            "toggle",
            enabled,
            Kind::Primary(status.button_colors(enabled)),
            |button| {
                button
                    .track_focus(&self.controls.toggle)
                    .accessibility_label(label)
                    .flex_shrink_0()
                    .w(if summary {
                        px(164.)
                    } else {
                        dimensions::PRIMARY_WIDTH
                    })
                    .h(if summary || short {
                        px(46.)
                    } else {
                        dimensions::PRIMARY_HEIGHT
                    })
                    .rounded(radius::PRIMARY)
                    .text_size(if summary { typography::BODY } else { px(17.) })
                    .font_weight(typography::EMPHASIS)
                    .child(face)
                    .on_click(cx.listener(|this, _, _, _| {
                        let _ = this.events.try_send(Action::Toggle);
                    }))
            },
        )
    }
}

pub(super) struct Session(pub WeakEntity<Forby>);

impl Render for Session {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let Some(view) = self.0.upgrade() else {
            return div();
        };
        let owner = view.read(cx);

        let p = palette::current();
        let compact = window.viewport_size().width < px(560.);
        let totals = owner.activity.session_bytes();
        let rates = owner.activity.bytes_per_second();
        let elapsed = owner
            .connected_since
            .map(elapsed_time)
            .unwrap_or_else(|| "00:00:00".to_owned());
        let now_online = owner.connected_since.is_some();
        let show_rates = rates.is_some() && now_online;
        let tile = |image, label| {
            div()
                .flex()
                .flex_col()
                .items_center()
                .justify_center()
                .flex_1()
                .h_full()
                .gap(space::XS)
                .child(metric_label(image, label, compact))
        };
        let time = tile(
            icon(CLOCK_ICON).size(px(16.)).text_color(rgb(p.muted_text)),
            "Время сеанса",
        )
        .id("session-time")
        .role(Role::Group)
        .aria_label(format!("Время сеанса · {elapsed}"))
        .child(
            div()
                .flex()
                .items_center()
                .justify_center()
                .h(if show_rates { px(46.) } else { px(28.) })
                .font_family(typography::MONO)
                .text_size(if compact { px(16.) } else { px(20.) })
                .child(elapsed),
        );
        let traffic = |index: usize, label: &'static str| {
            let angle = if index == 0 {
                std::f32::consts::FRAC_PI_2
            } else {
                -std::f32::consts::FRAC_PI_2
            };
            let arrow = icon(ARROW_ICON)
                .size(px(16.))
                .text_color(rgb(p.muted_text))
                .with_transformation(Transformation::rotate(radians(angle)));
            let value = totals
                .filter(|_| now_online)
                .map(|values| transfer_size(values[index]))
                .unwrap_or_else(|| "—".into());
            let speed = rates
                .filter(|_| now_online)
                .map(|r| format!("{}/с", transfer_size(r[index])));
            tile(arrow, label)
                .id(("traffic", index))
                .role(Role::Group)
                .aria_label(format!(
                    "{label} · {value} {}",
                    speed.as_deref().unwrap_or_default()
                ))
                .child(
                    div()
                        .font_weight(typography::EMPHASIS)
                        .text_size(if compact { px(16.) } else { px(18.) })
                        .line_height(px(28.))
                        .child(value),
                )
                .when_some(speed, |block, speed| {
                    block.child(
                        div()
                            .text_size(typography::CAPTION)
                            .line_height(px(16.))
                            .text_color(rgb(p.muted_text))
                            .child(speed),
                    )
                })
        };
        div()
            .flex()
            .flex_shrink_0()
            .w_full()
            .max_w(px(840.))
            .rounded(radius::PANEL)
            .bg(rgb(p.panel))
            .items_center()
            .h(if window.viewport_size().height < px(510.) {
                px(78.)
            } else {
                dimensions::METRICS
            })
            .child(time)
            .child(
                div()
                    .h(px(42.))
                    .w(dimensions::BORDER)
                    .bg(rgb(p.surface_border)),
            )
            .child(traffic(0, "Получено"))
            .child(
                div()
                    .h(px(42.))
                    .w(dimensions::BORDER)
                    .bg(rgb(p.surface_border)),
            )
            .child(traffic(1, "Отправлено"))
    }
}

fn metric_label(image: Svg, text: &'static str, compact: bool) -> Div {
    div()
        .flex()
        .items_center()
        .gap(space::ICON_GAP)
        .text_size(if compact {
            typography::CAPTION
        } else {
            typography::BODY
        })
        .text_color(rgb(palette::current().muted_text))
        .when(!compact, |row| row.child(image))
        .child(text)
}

fn transfer_size(bytes: u64) -> String {
    let units = ["Б", "КиБ", "МиБ", "ГиБ", "ТиБ", "ПиБ", "ЭиБ"];
    let mut value = bytes as f64;
    let mut unit = 0;
    while value >= 1024. && unit + 1 < units.len() {
        value /= 1024.;
        unit += 1;
    }
    let amount = if value.fract() == 0. || value >= 100. {
        format!("{value:.0}")
    } else {
        format!("{value:.1}").replace('.', ",")
    };
    format!("{amount} {}", units[unit])
}

#[cfg(test)]
mod tests {
    #[test]
    fn transfer_sizes_use_binary_units_and_a_decimal_comma() {
        assert_eq!(super::transfer_size(0), "0 Б");
        assert_eq!(super::transfer_size(1023), "1023 Б");
        assert_eq!(super::transfer_size(1536), "1,5 КиБ");
        assert_eq!(super::transfer_size(1 << 30), "1 ГиБ");
        assert_eq!(super::transfer_size(u64::MAX), "16 ЭиБ");
    }
}
