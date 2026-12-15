use super::*;
use gpui_kit::base::Input;
use std::rc::Rc;

fn search_field(search: &Entity<InputState>, window: &Window, cx: &App) -> Div {
    let focused = search.focus_handle(cx).is_focused(window);
    let active = !search.read(cx).value().is_empty();
    let focus = search.focus_handle(cx);
    div()
        .flex()
        .flex_1()
        .min_w_0()
        .items_center()
        .gap(space::MD)
        .cursor_text()
        .on_mouse_down(MouseButton::Left, move |_, window, cx| {
            if !focus.is_focused(window) {
                focus.focus(window, cx);
            }
        })
        .h(dimensions::BUTTON_HEIGHT)
        .px(space::MD)
        .bg(rgb(palette::current().canvas))
        .rounded(radius::CONTROL)
        .border_1()
        .border_color(if focused {
            rgb(palette::current().focus)
        } else {
            rgb(palette::current().canvas)
        })
        .child(
            icon(SEARCH_ICON)
                .size(dimensions::MENU_ICON)
                .text_color(rgb(if focused {
                    palette::current().primary
                } else {
                    palette::current().muted_text
                })),
        )
        .child(
            div()
                .min_w_0()
                .flex_1()
                .line_height(typography::BODY_LINE)
                .child(Input::new(search)),
        )
        .when(active, |field| {
            let search = search.clone();
            field.child(control("clear-search", true, Kind::Quiet, |b| {
                b.size(dimensions::SEARCH_CLEAR)
                    .px_0()
                    .accessibility_label("Очистить поиск")
                    .child(icon(CLOSE_ICON).size(dimensions::MENU_ICON))
                    .on_click(move |_, window, cx| {
                        search.update(cx, |input, cx| {
                            input.set_value("", window, cx);
                            input.focus(window, cx);
                        })
                    })
            }))
        })
}

// Keep the original row numbers for selection and revision-checked worker commands.
fn matches_query(servers: &[worker::ServerRow], query: &str) -> Option<Vec<usize>> {
    let query = query.trim().to_lowercase();
    if query.is_empty() {
        return None;
    }
    Some(
        servers
            .iter()
            .enumerate()
            .filter_map(|(i, server)| {
                (server.name.to_lowercase().contains(&query)
                    || server.outbound.to_lowercase().contains(&query))
                .then_some(i)
            })
            .collect(),
    )
}

#[derive(Default)]
pub(super) struct TableState {
    revision: u64,
    query: String,
    matches: Option<Rc<[usize]>>,
    scroll: UniformListScrollHandle,
    menu: Option<(ServerTarget, Point<Pixels>)>,
    cursor: usize,
    focus: Option<FocusHandle>,
}

impl TableState {
    pub(super) fn count(&self, total: usize) -> usize {
        self.matches.as_ref().map_or(total, |rows| rows.len())
    }

    // Keep keyboard focus distinct from selection. Selecting a server can reconnect the VPN.
    pub(super) fn focus_row(&mut self, index: usize, window: &mut Window, cx: &mut Context<Self>) {
        self.cursor = index;
        let focus = self
            .focus
            .get_or_insert_with(|| cx.focus_handle().tab_stop(true));
        self.scroll.scroll_to_item(index, ScrollStrategy::Nearest);
        focus.focus(window, cx);
        cx.notify();
    }

    fn close_menu(&mut self, cx: &mut Context<Self>) {
        if self.menu.take().is_some() {
            cx.notify();
        }
    }

    fn filter(
        &mut self,
        revision: u64,
        query: &str,
        servers: &[worker::ServerRow],
        selected: Option<usize>,
    ) {
        if self.revision == revision && self.query == query {
            return;
        }
        self.revision = revision;
        self.menu = None;
        self.cursor = 0;
        query.clone_into(&mut self.query);
        self.matches = matches_query(servers, query).map(Rc::from);
        if let Some(row) = selected.filter(|_| self.matches.is_none()) {
            self.cursor = row;
            self.scroll.scroll_to_item(row, ScrollStrategy::Nearest);
        } else {
            self.scroll.scroll_to_item_strict(0, ScrollStrategy::Top);
        }
    }
}

fn row_destination(key: &str, index: usize, count: usize, page: usize) -> Option<usize> {
    let last = count.checked_sub(1)?;
    match key {
        "up" => Some(index.saturating_sub(1)),
        "down" => Some((index + 1).min(last)),
        "pageup" => Some(index.saturating_sub(page)),
        "pagedown" => Some(index.saturating_add(page).min(last)),
        "home" => Some(0),
        "end" => Some(last),
        _ => None,
    }
}

fn menu_anchor(x: Pixels, width: Pixels) -> Anchor {
    if x + dimensions::MENU_MIN_WIDTH + space::MD > width {
        Anchor::TopRight
    } else {
        Anchor::TopLeft
    }
}

pub(super) struct Browser {
    owner: Entity<Forby>,
    viewport: Size<Pixels>,
    pub search: Entity<InputState>,
    pub table: Entity<TableState>,
}

impl Browser {
    fn server_row(
        &self,
        owner: &Forby,
        target: ServerTarget,
        index: usize,
        count: usize,
        focused: bool,
        menu_open: bool,
    ) -> Div {
        let state = &owner.state;
        let ServerTarget {
            revision,
            subscription,
            row,
        } = target;
        let list = List::Servers(subscription);
        let server = &state.subscriptions[subscription].servers[row];
        let name = server.name.as_str();
        let selected = state.selection == Some((subscription, row));
        let enabled = state.can_select();

        let active = matches!(&state.network, worker::Network::Online { selection, .. }
            if selection == &server.selection);
        let pending = selected && state.connection_pending() && state.want_online;
        let marker = if pending {
            Some("Ожидание")
        } else if active {
            Some("Активен")
        } else if selected && state.connection_error.is_some() {
            Some("Ошибка")
        } else {
            None
        };
        let (latency, tint) = latency_label(state, server.tcp_latency, selected);
        let protocol = &server.outbound;
        let stale = latency.ends_with('*') || state.stale(state.checked_at.get(&target).copied());
        let mut hint = format!(
            "{name} · {protocol}\n{}: {latency}",
            state.ping_type.label()
        );
        if state.checks.contains_key(&target) {
            hint.push_str(&format!(" · HTTPS: {}", https_label(state, target).0));
        }
        if stale {
            hint.push_str("\n* Результату больше 10 минут");
        }
        if state.want_online && !selected {
            hint.push_str("\nВыбор сменит подключение");
        }
        let description = format!(
            "{hint}, {} {}",
            if selected { "выбран" } else { "" },
            marker.unwrap_or_default()
        );
        let view = self.owner.downgrade();
        let context = self.table.clone();
        let table = self.table.clone();
        let events = owner.events.clone();
        let p = palette::current();
        let selection = control(
            (
                "entry",
                revision.wrapping_mul(1_000_003).wrapping_add(row as u64),
            ),
            enabled,
            Kind::Row(selected),
            |b| {
                b.focusable(false)
                    .role(Role::ListBoxOption)
                    .when(focused, |b| b.aria_active_descendant())
                    .selected(selected)
                    .aria_selected(selected)
                    .aria_position_in_set(index + 1)
                    .aria_size_of_set(count)
                    .accessibility_label(description)
                    .when(!menu_open, |b| b.tooltip(control::hint(hint)))
                    .w_full()
                    .h_full()
                    .rounded(radius::CONTROL)
                    .justify_start()
                    .gap(space::MD)
                    .px(space::LG)
                    .when(focused, |b| b.border_color(rgb(p.focus)))
                    .child(
                        div()
                            .flex()
                            .flex_1()
                            .min_w_0()
                            .items_center()
                            .gap(space::SM)
                            .child(
                                div()
                                    .flex()
                                    .flex_col()
                                    .flex_1()
                                    .min_w_0()
                                    .gap(space::XS)
                                    .child(
                                        flags::server_label(name)
                                            .line_height(px(20.))
                                            .text_size(typography::LARGE)
                                            .when(selected, |label| {
                                                label.font_weight(typography::EMPHASIS)
                                            }),
                                    )
                                    .child(
                                        div()
                                            .flex()
                                            .items_center()
                                            .pl(px(30.))
                                            .gap(space::ICON_GAP)
                                            .text_size(typography::CAPTION)
                                            .line_height(px(15.))
                                            .text_color(rgb(p.muted_text))
                                            .when_some(marker, |line, label| {
                                                let color = if pending {
                                                    p.pending
                                                } else if active {
                                                    p.online
                                                } else {
                                                    p.error
                                                };
                                                line.child(
                                                    div()
                                                        .flex_shrink_0()
                                                        .font_weight(typography::EMPHASIS)
                                                        .text_color(rgb(color))
                                                        .child(label),
                                                )
                                                .child("·")
                                            })
                                            .child(
                                                div()
                                                    .min_w_0()
                                                    .truncate()
                                                    .child(protocol.to_uppercase()),
                                            ),
                                    ),
                            )
                            .when(selected, |slot| {
                                slot.child(icon(CHECK_ICON).size(px(18.)).text_color(rgb(p.focus)))
                            }),
                    )
                    .child(
                        div()
                            .flex_shrink_0()
                            .text_size(px(13.))
                            .font_family(typography::MONO)
                            .text_color(rgb(tint))
                            .whitespace_nowrap()
                            .child(latency),
                    )
                    .on_mouse_down(MouseButton::Right, move |event, window, cx| {
                        context.update(cx, |table, cx| {
                            table.focus_row(index, window, cx);
                            table.menu = Some((target, event.position));
                        });
                        cx.stop_propagation();
                    })
                    .on_click(move |event, window, cx| {
                        table.update(cx, |table, cx| table.focus_row(index, window, cx));
                        let _ = events.try_send(Action::SelectRow {
                            revision,
                            list,
                            row,
                        });
                        if event.click_count() == 2 {
                            let _ = view.update(cx, |owner, cx| {
                                let layout = layout::Layout::new(
                                    window.viewport_size(),
                                    owner.panes.server_width,
                                );
                                layout.set_details(&mut owner.panes, true);
                                if !layout.split {
                                    owner.controls.details.focus(window, cx);
                                }
                                cx.notify();
                            });
                        }
                    })
            },
        );
        div()
            .w_full()
            .h(dimensions::ROW_HEIGHT)
            .py(space::XS)
            .px(space::MD)
            .child(selection)
    }
    pub fn new(owner: Entity<Forby>, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let search = cx.new(|cx| {
            let mut field = InputState::new(window, cx).placeholder("Поиск");
            field.set_accessibility(
                base::input::InputAccessibility::new(Some(Role::SearchInput))
                    .with_label(Some("Поиск по названию сервера или протоколу".into())),
            );
            field
        });
        let table = cx.new(|cx| TableState {
            focus: Some(cx.focus_handle().tab_stop(true)),
            ..Default::default()
        });
        cx.observe(&owner, |_, _, cx| cx.notify()).detach();
        cx.observe(&search, |_, _, cx| cx.notify()).detach();
        cx.observe(&table, |_, _, cx| cx.notify()).detach();
        Self {
            owner,
            viewport: window.viewport_size(),
            search,
            table,
        }
    }
}

impl Forby {
    fn ping_button(
        pinging: bool,
        can_ping: bool,
        ping_type: profiles::PingType,
        events: Sender<Action>,
        window: &mut Window,
        cx: &mut App,
    ) -> control::Control {
        let label = match ping_type {
            profiles::PingType::Tcp => "TCP-пинг",
            profiles::PingType::HttpsGet => "HTTPS-пинг",
        };
        let face = control::swap(
            "ping-action",
            pinging,
            dimensions::PING_FACE,
            window,
            cx,
            |&pinging| {
                div()
                    .flex()
                    .items_center()
                    .justify_center()
                    .gap(space::ICON_GAP)
                    .when(pinging, |b| b.child(spinner("ping-progress")).child("Стоп"))
                    .when(!pinging, |b| {
                        b.child(icon(TIMER_ICON).text_color(rgb(if can_ping {
                            palette::current().muted_text
                        } else {
                            palette::current().disabled_text
                        })))
                        .child(label)
                    })
            },
        )
        .flex_1();
        control("ping", can_ping, Kind::Quiet, |b| {
            b.px_0()
                .w(dimensions::PING_BUTTON_WIDTH)
                .flex_shrink_0()
                .tooltip(control::hint(if pinging {
                    format!("Остановить {label}")
                } else {
                    format!("Проверить {label} всех подписок")
                }))
                .accessibility_label(if pinging {
                    "Остановить проверку пинга"
                } else {
                    "Проверить пинг всех серверов"
                })
                .child(face)
                .on_click(move |_, _, _| {
                    let _ = events.try_send(Action::Ping);
                })
        })
    }
}
impl Render for Browser {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let owner = self.owner.read(cx);
        let mut view = div().flex().flex_col().size_full().min_w_0().min_h_0();
        let Some(list @ List::Servers(subscription)) = owner.state.list() else {
            return view;
        };
        let revision = owner.state.revision;
        let events = owner.events.clone();
        let enabled = owner.state.can_select();
        let can_ping = owner.state.can_ping();
        let pinging = owner.state.pinging;
        let ping_type = owner.state.ping_type;
        let total = list.len(&owner.state);
        let selected = list.selected(&owner.state);
        let search = &self.search;
        let table = &self.table;
        let query = search.read(cx).value();
        table.update(cx, |table, cx| {
            let servers = &self.owner.read(cx).state.subscriptions[subscription].servers;
            table.filter(revision, &query, servers, selected)
        });
        let filtered = table.read(cx).matches.clone();
        let count = table.read(cx).count(total);

        let toolbar = div()
            .flex()
            .items_center()
            .flex_shrink_0()
            .gap(space::SM)
            .h(dimensions::LIST_TOOLBAR)
            .px(space::LG)
            .child(search_field(search, window, cx))
            .child(Forby::ping_button(
                pinging,
                can_ping,
                ping_type,
                events.clone(),
                window,
                cx,
            ));
        view = view.child(toolbar);
        if count == 0 {
            let input = search.clone();
            return view.child(
                div()
                    .flex_1()
                    .flex()
                    .items_center()
                    .justify_center()
                    .text_color(rgb(palette::current().muted_text))
                    .flex_col()
                    .gap(space::LG)
                    .child(if total == 0 {
                        "В подписке нет серверов"
                    } else {
                        "Серверы не найдены"
                    })
                    .when(total != 0, |column| {
                        column.child(control("reset-filter", true, Kind::Tool, |b| {
                            b.child("Очистить поиск").on_click(move |_, window, cx| {
                                input.update(cx, |field, cx| {
                                    field.set_value("", window, cx);
                                    field.focus(window, cx);
                                });
                            })
                        }))
                    }),
            );
        }
        let scroll = &table.read(cx).scroll;
        let menu = table.read(cx).menu;
        let cursor = table.read(cx).cursor;
        let focus = table
            .read(cx)
            .focus
            .clone()
            .expect("browser owns list focus");
        // Preserve the user's scroll position. Follow the cursor only if it was in view
        // before resizing and still has keyboard focus.
        if self.viewport != window.viewport_size() && focus.is_focused(window) {
            let visible = {
                let scroll = scroll.0.borrow();
                let top = scroll.base_handle.offset().y + dimensions::ROW_HEIGHT * cursor as f32;
                top >= px(0.) && top < scroll.base_handle.bounds().size.height
            };
            if visible {
                scroll.scroll_to_item(cursor, ScrollStrategy::Nearest);
            }
        }
        self.viewport = window.viewport_size();
        let keys = table.clone();
        let indices = filtered.clone();
        let page = ((scroll.0.borrow().base_handle.bounds().size.height / dimensions::ROW_HEIGHT)
            as usize)
            .max(1);
        let navigate = move |event: &KeyDownEvent, window: &mut Window, cx: &mut App| {
            let key = &event.keystroke;
            let row = indices.as_ref().map_or(cursor, |rows| rows[cursor]);
            if key.key == "contextmenu" || (key.key == "f10" && key.modifiers.shift) {
                let target = ServerTarget {
                    revision,
                    subscription,
                    row,
                };
                keys.update(cx, |table, cx| {
                    let handle = &table.scroll.0.borrow().base_handle;
                    let bounds = handle.bounds();
                    let y = (handle.offset().y + dimensions::ROW_HEIGHT * (cursor as f32 + 0.5))
                        .clamp(px(0.), bounds.size.height);
                    table.menu = Some((
                        target,
                        point(bounds.origin.x + space::DESKTOP, bounds.origin.y + y),
                    ));
                    cx.notify();
                });
            } else if key.modifiers.modified() {
                return;
            } else if let Some(next) = row_destination(&key.key, cursor, count, page) {
                keys.update(cx, |table, cx| table.focus_row(next, window, cx));
            } else if matches!(key.key.as_str(), "enter" | "space") && !event.is_held && enabled {
                let _ = events.try_send(Action::SelectRow {
                    revision,
                    list,
                    row,
                });
            } else {
                return;
            }
            window.prevent_default();
            cx.stop_propagation();
        };
        let focused_row = filtered.as_ref().map_or(cursor, |rows| rows[cursor]);
        let row_focus = focus.clone();
        let rows = uniform_list(
            ("servers", subscription),
            count,
            cx.processor(move |this, range: std::ops::Range<usize>, window, cx| {
                let owner = this.owner.read(cx);
                let show_focus = row_focus.is_focused(window) && window.last_input_was_keyboard();
                range
                    .map(|index| {
                        let row = filtered.as_ref().map_or(index, |rows| rows[index]);
                        let target = ServerTarget {
                            revision,
                            subscription,
                            row,
                        };
                        this.server_row(
                            owner,
                            target,
                            index,
                            count,
                            show_focus && cursor == index,
                            menu.is_some(),
                        )
                    })
                    .collect()
            }),
        )
        .flex_1()
        .min_h_0();
        let body = div()
            .relative()
            .flex()
            .flex_col()
            .flex_1()
            .min_h_0()
            .id("list-focus")
            .role(Role::ListBox)
            .track_focus(&focus)
            .aria_label(format!("Серверы, {count}"))
            .aria_description(format!(
                "{}. Стрелки для перемещения, Enter для выбора, Shift+F10 для проверки",
                list.label(&self.owner.read(cx).state, focused_row)
                    .unwrap_or_default()
            ))
            .on_key_down(navigate)
            .child(rows.track_scroll(scroll))
            .when(self.owner.read(cx).state.page == Page::Connection, |b| {
                b.child(scrollbar(scroll))
            });
        view.child(body.when_some(menu, |body, (target, position)| {
            let table = table.clone();
            let size = window.viewport_size();
            let mut position = position;
            position.x = position
                .x
                .clamp(space::MD, (size.width - space::MD).max(space::MD));
            position.y = position
                .y
                .clamp(space::MD, (size.height - space::MD).max(space::MD));
            let anchor = menu_anchor(position.x, size.width);
            if anchor == Anchor::TopRight {
                position.x = position.x.max(dimensions::MENU_MIN_WIDTH + space::MD);
            }
            let anchor = if position.y + px(158.) > size.height {
                if anchor == Anchor::TopRight {
                    Anchor::BottomRight
                } else {
                    Anchor::BottomLeft
                }
            } else {
                anchor
            };
            let menu = self
                .owner
                .read(cx)
                .server_menu(table.clone(), target, anchor);
            body.on_scroll(move |_, _, cx| table.update(cx, TableState::close_menu))
                .child(anchored().position(position).child(menu))
        }))
    }
}
fn check_button(
    events: &Sender<Action>,
    cx: &Context<PopoverState>,
    focus: &FocusHandle,
    enabled: bool,
    target: ServerTarget,
) -> control::Control {
    let events = events.clone();
    control("check-server", enabled, Kind::Menu, |button| {
        button
            .track_focus(focus)
            .justify_start()
            .gap(space::MD)
            .child(icon(CLOCK_ICON).text_color(rgb(if !enabled {
                palette::current().disabled_text
            } else {
                palette::current().muted_text
            })))
            .child("Проверить по HTTPS")
            .on_click(cx.listener(move |popover, _, window, cx| {
                popover.dismiss(window, cx);
                let _ = events.try_send(Action::CheckServer(target));
            }))
    })
}

impl Forby {
    fn server_menu(
        &self,
        table: Entity<TableState>,
        target: ServerTarget,
        anchor: Anchor,
    ) -> Popover {
        let events = self.events.clone();
        let enabled = self.state.can_check(target);
        let name = self.state.subscriptions[target.subscription].servers[target.row]
            .name
            .clone();
        let protocol = self.state.subscriptions[target.subscription].servers[target.row]
            .outbound
            .clone();
        let (https, tint) = https_label(&self.state, target);
        let focus = self.controls.server_check.clone();
        // The popover owns focus and dismissal. Its trigger is a point in window coordinates.
        Popover::new("server-menu")
            .when(enabled, |menu| menu.track_focus(&focus))
            .size_0()
            .anchor(anchor)
            .offset(space::XS)
            .trigger_with(|_, _, _| div().into_any_element())
            .open(true)
            .on_open_change(move |open, _, cx| {
                if !open {
                    table.update(cx, TableState::close_menu);
                }
            })
            .content(move |_, _, cx| {
                reveal(
                    "server-menu-enter",
                    menu_panel()
                        .w(dimensions::MENU_MIN_WIDTH)
                        .child(
                            div()
                                .px(space::MD)
                                .py(space::SM)
                                .font_weight(typography::EMPHASIS)
                                .child(flags::label(&name)),
                        )
                        .child(
                            div()
                                .px(space::MD)
                                .truncate()
                                .text_color(rgb(palette::current().muted_text))
                                .child(protocol),
                        )
                        .child(
                            div()
                                .flex()
                                .px(space::MD)
                                .py(space::MD)
                                .justify_between()
                                .child("HTTPS")
                                .child(
                                    div()
                                        .font_family(typography::MONO)
                                        .text_color(rgb(tint))
                                        .child(https),
                                ),
                        )
                        .child(menu_separator())
                        .child(check_button(&events, cx, &focus, enabled, target)),
                )
            })
    }
}

#[cfg(test)]
mod tests {
    use super::{
        Anchor, ServerTarget, TableState, dimensions, matches_query, menu_anchor, point, px, space,
    };
    use crate::{
        profiles::{Profile, ProfileSelection},
        worker::{ServerRow, TcpLatency},
    };

    fn server(name: &str, outbound: &str) -> ServerRow {
        let profile = Profile {
            name: name.into(),
            config: serde_json::json!({ "outbounds": [outbound] }),
        };
        ServerRow {
            name: name.into(),
            outbound: outbound.into(),
            tcp_latency: TcpLatency::Unmeasured,
            selection: ProfileSelection::new("test", &profile),
        }
    }

    #[test]
    fn arrow_navigation_stays_in_the_visible_results_and_leaves_enter_to_selection() {
        assert_eq!(super::row_destination("down", 0, 0, 8), None);
        assert_eq!(super::row_destination("pagedown", 2, 55, 17), Some(19));
        assert_eq!(super::row_destination("pageup", 2, 55, 17), Some(0));
        assert_eq!(super::row_destination("down", 0, 3, 8), Some(1));
        assert_eq!(super::row_destination("down", 2, 3, 8), Some(2));
        assert_eq!(super::row_destination("up", 0, 3, 8), Some(0));
        assert_eq!(super::row_destination("up", 2, 3, 8), Some(1));
        assert_eq!(super::row_destination("home", 2, 3, 8), Some(0));
        assert_eq!(super::row_destination("end", 0, 3, 8), Some(2));
        assert_eq!(super::row_destination("enter", 1, 3, 8), None);
    }

    #[test]
    fn server_menu_opens_from_the_click_and_flips_near_the_right_edge() {
        for width in [dimensions::WINDOW_WIDTH, dimensions::MIN_WIDTH] {
            let last_start = width - dimensions::MENU_MIN_WIDTH - space::MD;
            assert_eq!(menu_anchor(space::MD, width), Anchor::TopLeft);
            assert_eq!(menu_anchor(last_start, width), Anchor::TopLeft);
            assert_eq!(menu_anchor(last_start + px(1.), width), Anchor::TopRight);
            assert_eq!(menu_anchor(width - space::LG, width), Anchor::TopRight);
        }
    }

    #[test]
    fn server_menu_survives_redraws_but_not_filter_or_revision_changes() {
        let mut table = TableState::default();
        let rows = [server("A", "tcp"), server("B", "ws")];
        let target = ServerTarget {
            revision: 1,
            subscription: 0,
            row: 1,
        };
        let menu = Some((target, point(px(380.), px(145.))));
        table.filter(1, "", &rows, None);
        table.menu = menu;
        table.filter(1, "", &rows, None);
        assert_eq!(table.menu, menu);
        table.filter(1, "tcp", &rows, None);
        assert!(table.menu.is_none());
        table.menu = menu;
        table.filter(2, "tcp", &rows, None);
        assert!(table.menu.is_none());
    }

    #[test]
    fn search_keeps_worker_indices_for_name_and_protocol_matches() {
        let servers = [
            server("🇱🇻 Рига", "vless tcp reality"),
            server("🇫🇮 Хельсинки", "vless ws tls"),
            server("🇩🇪 Берлин", "trojan tcp tls"),
        ];
        assert_eq!(matches_query(&servers, "   "), None);
        assert_eq!(matches_query(&servers, "  хЕЛЬС  "), Some(vec![1]));
        assert_eq!(matches_query(&servers, "TLS"), Some(vec![1, 2]));
        assert_eq!(matches_query(&servers, "🇩🇪"), Some(vec![2]));
        assert_eq!(matches_query(&servers, "unknown"), Some(vec![]));
    }

    #[test]
    fn refresh_invalidates_cached_search_results() {
        let mut table = TableState::default();
        let mut rows = vec![server("A", "tcp"), server("B", "ws")];
        table.filter(1, "ws", &rows, Some(1));
        assert_eq!(table.matches.as_deref(), Some([1].as_slice()));
        rows.remove(0);
        table.filter(2, "ws", &rows, Some(0));
        assert_eq!(table.matches.as_deref(), Some([0].as_slice()));
        table.filter(2, "", &rows, Some(0));
        assert!(table.matches.is_none());
    }
}
