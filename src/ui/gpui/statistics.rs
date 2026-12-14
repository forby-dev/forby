use super::*;

fn number(value: u64) -> String {
    let mut digits = value.to_string();
    let mut index = digits.len();
    while index > 3 {
        index -= 3;
        digits.insert(index, ' ');
    }
    digits
}

fn share(value: u64, total: u64) -> String {
    match (value, total) {
        (_, 0) => String::new(),
        (0, _) => "0 %".into(),
        (n, t) if n == t => "100 %".into(),
        (n, t) => {
            let percent = n as f64 / t as f64 * 100.;
            if percent < 0.1 {
                "<0,1 %".into()
            } else if percent > 99.9 {
                ">99,9 %".into()
            } else {
                format!("{percent:.1} %").replace('.', ",")
            }
        }
    }
}

// Each tick invalidates the readings, leaving the cached browser and its input intact.
pub(super) struct Readings(WeakEntity<Forby>);

impl Readings {
    pub fn new(cx: &mut Context<Forby>) -> Entity<Self> {
        let owner = cx.weak_entity();
        cx.new(|_| Self(owner))
    }
}

impl Render for Readings {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let Some(view) = self.0.upgrade() else {
            return div();
        };
        let handle = &view.read(cx).controls.page_scroll;
        let compact = window.viewport_size().width < px(660.);
        let short = window.viewport_size().height < px(510.);
        div()
            .size_full()
            .relative()
            .child(
                div()
                    .id("statistics-content")
                    .size_full()
                    .overflow_y_scroll()
                    .track_scroll(handle)
                    .child(view.read(cx).statistics_page(compact, short)),
            )
            .child(scrollbar(handle))
    }
}

impl Forby {
    fn statistics_page(&self, compact: bool, short: bool) -> Div {
        let p = palette::current();

        let events = self.events.clone();
        let snapshot = self.state.statistics;
        let counts = snapshot.counts;
        let total = counts.total();
        let rows = [
            ("Проксировано", counts.proxied, p.data_proxy),
            ("Напрямую", counts.direct, p.data_direct),
            ("Заблокировано", counts.blocked, p.data_blocked),
        ];
        let enabled = self.state.can_reset() && (total != 0 || snapshot.warning.is_some());
        let reset = control("clear-statistics", enabled, Kind::Tool, |b| {
            b.accessibility_label("Сбросить статистику запросов")
                .child(icon(TRASH_ICON).text_color(rgb(p.muted_text)))
                .child("Сбросить…")
                .on_click(move |_, _, _| {
                    let _ = events.try_send(Action::ResetStatistics);
                })
        });
        let bar = div()
            .flex()
            .w_full()
            .h(dimensions::STATISTICS_BAR)
            .rounded_full()
            .overflow_hidden()
            .flex_shrink_0()
            .gap(space::XS)
            .when(total == 0, |bar| bar.bg(rgb(p.surface_border)))
            .children(
                rows.into_iter()
                    .filter(|(_, n, _)| *n > 0)
                    .map(|(_, n, color)| div().flex_grow(n as f32).min_w(px(2.)).bg(rgb(color))),
            );
        div()
            .flex()
            .flex_col()
            .w_full()
            .gap(if short { space::SM } else { space::MD })
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap(space::MD)
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .text_color(rgb(p.muted_text))
                            .child(if compact {
                                "Все подписки с момента сброса"
                            } else {
                                "По всем подпискам с последнего сброса"
                            }),
                    )
                    .child(reset),
            )
            .child(
                div()
                    .flex()
                    .items_center()
                    .justify_between()
                    .mb(if short { space::XS } else { space::LG })
                    .text_size(if compact && total >= 1_000_000_000_000 {
                        px(17.)
                    } else {
                        typography::TITLE
                    })
                    .font_weight(typography::EMPHASIS)
                    .child("Всего")
                    .child(div().font_family(typography::MONO).child(number(total))),
            )
            .child(bar)
            .children(rows.map(|(label, n, color)| {
                div()
                    .flex()
                    .items_center()
                    .py(if short { space::ICON_GAP } else { space::LG })
                    .when(compact && n >= 1_000_000_000, |r| r.flex_wrap())
                    .gap(space::LG)
                    .border_b_1()
                    .border_color(rgb(p.surface_border))
                    .child(
                        div()
                            .size(dimensions::STATUS_DOT)
                            .rounded_full()
                            .bg(rgb(color)),
                    )
                    .child(div().flex_1().text_size(typography::DETAIL).child(label))
                    .child(
                        div()
                            .w(px(76.))
                            .text_right()
                            .font_family(typography::MONO)
                            .text_color(rgb(p.muted_text))
                            .child(share(n, total)),
                    )
                    .child(
                        div()
                            .when(!compact, |v| v.w(px(262.)))
                            .when(compact && n < 1_000_000_000, |v| v.w(px(106.)))
                            .when(compact && n >= 1_000_000_000, |v| v.w_full())
                            .text_right()
                            .font_family(typography::MONO)
                            .text_size(px(16.))
                            .child(number(n)),
                    )
            }))
            .when_some(snapshot.warning, |body, warning| {
                body.child(
                    div()
                        .py(space::MD)
                        .text_color(rgb(p.pending))
                        .child(warning),
                )
            })
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn percentages_distinguish_rare_requests_from_zero_and_all() {
        assert_eq!(super::share(0, 0), "");
        assert_eq!(super::share(0, 3), "0 %");
        assert_eq!(super::share(1, 3), "33,3 %");
        assert_eq!(super::share(1, 10_000), "<0,1 %");
        assert_eq!(super::share(9_999, 10_000), ">99,9 %");
        assert_eq!(super::share(3, 3), "100 %");
    }

    #[test]
    fn groups_digits_without_rounding() {
        assert_eq!(super::number(0), "0");
        assert_eq!(super::number(123), "123");
        assert_eq!(super::number(1_234_567), "1 234 567");
        assert_eq!(super::number(u64::MAX), "18 446 744 073 709 551 615");
    }
}
