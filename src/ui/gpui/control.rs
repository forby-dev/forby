use super::*;
use gpui_kit::IntoElement;
use gpui_kit::base::Easing;
use theme::motion;

#[derive(Clone, Copy)]
pub(super) enum Kind {
    Tool,
    Quiet,
    Menu,
    Danger,
    Row(bool),
    Primary(Colors),
}

#[derive(Clone, Copy, PartialEq, Debug)]
pub(super) struct Colors {
    pub fill: Rgba,
    pub text: Rgba,
}

impl Colors {
    pub(super) fn new(fill: u32, text: u32) -> Self {
        Self {
            fill: rgb(fill),
            text: rgb(text),
        }
    }

    fn interpolate(self, to: Self, t: f32) -> Self {
        // Blend premultiplied colors so a transparent fill never fades through black.
        let alpha = AnimationPhase(t).interpolate(self.fill.a, to.fill.a);
        let fill = if alpha > 0. {
            AnimationPhase(t * to.fill.a / alpha)
                .interpolate(self.fill, to.fill)
                .alpha(alpha)
        } else {
            Rgba::default()
        };
        Self {
            fill,
            text: AnimationPhase(t).interpolate(self.text, to.text),
        }
    }

    pub(super) fn animate(
        self,
        id: impl Into<ElementId>,
        pressed: bool,
        window: &mut Window,
        cx: &mut App,
    ) -> Self {
        let now = Instant::now();
        let transition = window.use_keyed_state(id, cx, |_, _| Transition::new(self, now));
        let (colors, running) = transition.update(cx, |value, cx| {
            value.sample(now, self, pressed, cx.reduce_motion())
        });
        if running {
            window.request_animation_frame();
        }
        colors
    }
}

impl Kind {
    fn colors(self, enabled: bool, hover: bool, pressed: bool) -> Colors {
        if let Self::Primary(mut colors) = self {
            if enabled && (pressed || hover) {
                let amount = if pressed { 0.18 } else { 0.08 };
                colors.fill = AnimationPhase(amount).interpolate(colors.fill, colors.text);
            }
            return colors;
        }

        let clear = Rgba::default();
        let (fill, text) = match self {
            Self::Tool => (rgb(palette::current().panel), palette::current().text),
            Self::Quiet | Self::Row(false) => (clear, palette::current().text),
            // Menu buttons share an opaque surface. Animate only RGB in both directions.
            Self::Menu => (rgb(palette::current().menu), palette::current().text),
            Self::Danger => (rgb(palette::current().menu), palette::current().error),
            Self::Row(true) => (rgb(palette::current().selected), palette::current().text),
            Self::Primary(_) => unreachable!(),
        };
        let fill = match self {
            _ if !enabled => fill,
            _ if pressed => rgb(palette::current().pressed),
            _ if !hover => fill,
            Self::Row(true) => rgb(palette::current().selected_hover),
            Self::Danger => rgb(palette::current().error_panel),
            _ => rgb(palette::current().hover),
        };
        Colors {
            fill,
            text: rgb(if enabled {
                text
            } else {
                palette::current().disabled_text
            }),
        }
    }
}

struct Transition {
    from: Colors,
    to: Colors,
    visible: Colors,
    start: Instant,
    duration: Duration,
}

impl Transition {
    fn new(colors: Colors, now: Instant) -> Self {
        Self {
            from: colors,
            to: colors,
            visible: colors,
            start: now,
            duration: motion::CONTROL,
        }
    }

    fn sample(
        &mut self,
        now: Instant,
        target: Colors,
        pressed: bool,
        reduced: bool,
    ) -> (Colors, bool) {
        if reduced {
            *self = Self::new(target, now);
        } else if target != self.to {
            // Don't advance the old hover for one more frame after the pointer has left.
            self.from = self.visible;
            self.to = target;
            self.start = now;
            self.duration = if pressed {
                motion::PRESS
            } else {
                motion::CONTROL
            };
        } else if self.visible != target {
            let elapsed = now.duration_since(self.start);
            self.visible = if elapsed >= self.duration {
                target
            } else {
                let progress = elapsed.as_secs_f32() / self.duration.as_secs_f32();
                self.from.interpolate(target, Easing::Ease.sample(progress))
            };
        }
        (self.visible, self.visible != target)
    }
}

#[derive(IntoElement)]
pub(super) struct Control {
    id: ElementId,
    button: Button,
    kind: Kind,
}

pub(super) struct Hint(pub SharedString);

impl Render for Hint {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        div()
            .p(space::MD)
            .max_w(dimensions::TOOLTIP_WIDTH)
            .rounded(radius::CONTROL)
            .shadow_lg()
            .text_size(typography::BODY)
            .text_color(rgb(palette::current().text))
            .bg(rgb(palette::current().menu))
            .child(self.0.clone())
    }
}

pub(super) fn hint(message: impl Into<SharedString>) -> impl Fn(&mut Window, &mut App) -> AnyView {
    let message = message.into();
    move |_, cx| cx.new(|_| Hint(message.clone())).into()
}

pub(super) fn control(
    id: impl Into<ElementId>,
    enabled: bool,
    kind: Kind,
    build: impl FnOnce(Button) -> Button,
) -> Control {
    let id = id.into();
    let button = Button::new(id.clone())
        .h(dimensions::BUTTON_HEIGHT)
        .text_size(typography::BODY)
        .px(space::MD)
        .gap(space::ICON_GAP)
        .rounded(radius::CONTROL)
        .border_1()
        .border_color(palette::TRANSPARENT)
        .disabled(!enabled)
        .focus_visible(move |style| {
            let p = palette::current();
            let color = match kind {
                Kind::Primary(colors) => colors.text,
                _ => rgb(p.focus),
            };
            style.border_2().border_color(color)
        });
    Control {
        id,
        button: build(button),
        kind,
    }
}

#[derive(Default)]
struct Pointer {
    hover: bool,
    pressed: bool,
}

impl RenderOnce for Control {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        let enabled = !self.button.is_disabled();
        let pointer = window.use_keyed_state(self.id.clone(), cx, |_, _| Pointer::default());
        let state = pointer.read(cx);
        let pressed = enabled && state.pressed && state.hover;
        let target = self.kind.colors(enabled, state.hover, pressed);
        let colors = target.animate(self.id, pressed, window, cx);
        let down = pointer.clone();
        let up = pointer.clone();
        let release = move |event: &MouseUpEvent, _: &mut Window, cx: &mut App| {
            if event.button == MouseButton::Left && up.read(cx).pressed {
                up.update(cx, |state, cx| {
                    state.pressed = false;
                    cx.notify();
                });
            }
        };
        // GPUI suppresses a click target's hover on mouse movement during a press.
        // Track the same bounds independently, leaving activation on the button.
        let hover_area = div()
            .id("hover")
            .absolute()
            .inset(-dimensions::BORDER)
            .on_hover(move |hover, _, cx| {
                pointer.update(cx, |state, cx| {
                    state.hover = *hover;
                    cx.notify();
                })
            });
        self.button
            .bg(colors.fill)
            .text_color(colors.text)
            .child(hover_area)
            .on_mouse_down(MouseButton::Left, move |_, _, cx| {
                down.update(cx, |state, cx| {
                    state.pressed = enabled;
                    cx.notify();
                })
            })
            .on_mouse_up_out(MouseButton::Left, release.clone())
            .capture_any_mouse_up(release)
    }
}

pub(super) fn position(
    id: &'static str,
    target: impl Into<AnimationPhase>,
    window: &mut Window,
    cx: &mut App,
) -> f32 {
    base::transition(
        id,
        target.into().0,
        base::Transition::new(motion::SELECT).easing(Easing::EaseInOut),
        window,
        cx,
    )
}

pub(super) fn tint(
    id: &'static str,
    active: bool,
    window: &mut Window,
    cx: &mut App,
) -> AnimationPhase {
    AnimationPhase(base::transition(
        (id, "tint"),
        AnimationPhase::from(active).0,
        base::Transition::new(motion::CONTROL).easing(Easing::Ease),
        window,
        cx,
    ))
}

pub(super) fn reveal<E: IntoElement + Styled + 'static>(
    id: impl Into<ElementId>,
    element: E,
) -> impl IntoElement {
    element.with_animation(
        id,
        Animation::new(motion::REVEAL).with_easing(|t| Easing::EaseOut.sample(t)),
        |el, t| {
            el.relative()
                .top(motion::REVEAL_OFFSET * (1. - t))
                .opacity(t)
        },
    )
}

// Keep both faces inside one stable layout box. Only the current action owns input.
struct Swap<T> {
    current: T,
    previous: Option<T>,
    start: Instant,
}

impl<T: PartialEq> Swap<T> {
    fn new(current: T, start: Instant) -> Self {
        Self {
            current,
            previous: None,
            start,
        }
    }

    fn advance(&mut self, next: T, now: Instant, reduced: bool) -> f32 {
        if reduced {
            *self = Self::new(next, now);
            return 1.;
        }
        let t = now.duration_since(self.start).as_secs_f32() / motion::SWAP.as_secs_f32();
        if self.current != next {
            let old = std::mem::replace(&mut self.current, next);
            // A very fast connection can finish before the pending face has appeared.
            if self.previous.is_some() && t < 0.4 {
                if self.previous.as_ref() == Some(&self.current) {
                    self.previous = None;
                    return 1.;
                }
                return t;
            }
            self.previous = Some(old);
            self.start = now;
            return 0.;
        }
        if t >= 1. {
            self.previous = None;
        }
        if self.previous.is_none() { 1. } else { t }
    }
}

pub(super) fn swap<T: Clone + PartialEq + 'static>(
    id: impl Into<ElementId>,
    value: T,
    height: Pixels,
    window: &mut Window,
    cx: &mut App,
    face: impl Fn(&T) -> Div,
) -> Div {
    let now = Instant::now();
    let state = window.use_keyed_state(id, cx, |_, _| Swap::new(value.clone(), now));
    let t = state.update(cx, |state, cx| {
        state.advance(value, now, cx.reduce_motion())
    });
    let state = state.read(cx);
    let layer = |item, offset: f32, alpha| {
        face(item)
            .absolute()
            .left_0()
            .top(height * offset)
            .w_full()
            .h_full()
            .opacity(alpha)
    };
    let mut slot = div().relative().h(height).overflow_hidden();
    if let Some(old) = &state.previous {
        window.request_animation_frame();
        let exit = Easing::EaseOut.sample(t / 0.6);
        if exit < 1. {
            slot = slot.child(layer(old, -exit * motion::SWAP_TRAVEL, 1. - exit));
        }
    }
    let enter = Easing::EaseOut.sample(t);
    slot.child(layer(
        &state.current,
        (1. - enter) * motion::SWAP_TRAVEL,
        enter,
    ))
}

#[derive(IntoElement)]
struct Spinner(&'static str);

impl RenderOnce for Spinner {
    fn render(self, _: &mut Window, cx: &mut App) -> impl IntoElement {
        let id = self.0;
        if cx.reduce_motion() {
            return icon(CLOCK_ICON)
                .text_color(rgb(palette::current().pending))
                .into_any_element();
        }
        icon(REFRESH_ICON)
            .text_color(rgb(palette::current().pending))
            .with_animation(
                id,
                Animation::new(motion::SPIN)
                    .with_easing(linear)
                    .repeat_synced(),
                |svg, phase| {
                    svg.with_transformation(Transformation::rotate(radians(
                        phase * std::f32::consts::TAU,
                    )))
                },
            )
            .into_any_element()
    }
}

pub(super) fn spinner(id: &'static str) -> impl IntoElement {
    Spinner(id)
}

#[cfg(test)]
mod tests {
    use super::{Instant, Kind, Rgba, Swap, Transition, motion, rgb};
    use crate::ui::{ConnectionStatus, palette};

    #[test]
    fn swap_keeps_the_outgoing_face_only_until_the_transition_finishes() {
        let start = Instant::now();
        let mut swap = Swap::new("offline", start);
        assert_eq!(swap.advance("offline", start, false), 1.);
        assert_eq!(swap.advance("pending", start, false), 0.);
        let halfway = start + motion::SWAP / 2;
        assert_eq!(swap.advance("pending", halfway, false), 0.5);
        assert_eq!(swap.previous, Some("offline"));
        assert_eq!(swap.advance("online", halfway, false), 0.);
        assert_eq!(swap.previous, Some("pending"));
        assert_eq!(swap.advance("online", halfway + motion::SWAP, false), 1.);
        assert_eq!(swap.previous, None);
    }

    #[test]
    fn rapid_changes_skip_unseen_faces_and_reduced_motion_settles_at_once() {
        let start = Instant::now();
        let mut swap = Swap::new("offline", start);
        swap.advance("pending", start, false);
        swap.advance("online", start + motion::SWAP / 10, false);
        assert_eq!(swap.previous, Some("offline"));
        assert_eq!(swap.advance("offline", start + motion::SWAP / 5, false), 1.);
        assert_eq!(swap.previous, None);
        assert_eq!(swap.advance("pending", start + motion::SWAP, true), 1.);
        assert_eq!(swap.current, "pending");
        assert_eq!(swap.previous, None);
    }

    #[test]
    fn primary_press_animates_fill() {
        let kind = Kind::Primary(ConnectionStatus::Offline.button_colors(true));
        let rest = kind.colors(true, false, false);
        let down = kind.colors(true, true, true);
        let start = Instant::now();
        let mut tween = Transition::new(rest, start);
        tween.sample(start, down, true, false);
        let (mid, running) = tween.sample(start + motion::PRESS / 2, down, true, false);
        assert!(running);
        for end in [rest, down] {
            assert_ne!(mid.fill, end.fill);
        }
        assert_eq!(
            tween.sample(start + motion::PRESS, down, true, false),
            (down, false)
        );
    }

    #[test]
    fn connection_button_tracks_status_even_under_the_pointer() {
        let statuses = [
            ConnectionStatus::Offline,
            ConnectionStatus::Pending("Подключаем…"),
            ConnectionStatus::Online,
            ConnectionStatus::Error("Ошибка"),
        ];
        for (index, current) in statuses.iter().enumerate() {
            for other in &statuses[..index] {
                for hover in [false, true] {
                    let button = |status: ConnectionStatus| {
                        Kind::Primary(status.button_colors(true)).colors(true, hover, false)
                    };
                    if matches!(
                        (current, other),
                        (ConnectionStatus::Error(_), ConnectionStatus::Offline)
                    ) {
                        assert_eq!(button(*current).fill, button(*other).fill);
                    } else {
                        assert_ne!(button(*current).fill, button(*other).fill);
                    }
                }
            }
        }
    }

    #[test]
    fn hover_never_brightens_after_the_pointer_leaves() {
        let start = Instant::now();
        let rest = Kind::Row(false).colors(true, false, false);
        let hover = Kind::Row(false).colors(true, true, false);
        let mut tween = Transition::new(rest, start);
        tween.sample(start, hover, false, false);
        let next = start + motion::CONTROL / 4;
        assert_eq!(tween.sample(next, rest, false, false), (rest, false));

        tween.sample(next, hover, false, false);
        let (visible, _) = tween.sample(next + motion::CONTROL / 4, hover, false, false);
        assert!((visible.fill.a - 0.409).abs() < 0.001);
        let leave = next + motion::CONTROL / 2;
        assert_eq!(tween.sample(leave, rest, false, false), (visible, true));
        let (fading, _) = tween.sample(leave + motion::CONTROL / 4, rest, false, false);
        assert!(fading.fill.a < visible.fill.a);
        assert_eq!(
            tween.sample(leave + motion::CONTROL, rest, false, false),
            (rest, false)
        );
    }

    #[test]
    fn menu_hover_moves_each_channel_in_one_direction_on_enter_and_leave() {
        for (kind, highlight) in [
            (Kind::Menu, palette::current().hover),
            (Kind::Danger, palette::current().error_panel),
        ] {
            let rest = kind.colors(true, false, false);
            let hover = kind.colors(true, true, false);
            assert_eq!(rest.fill, rgb(palette::current().menu));
            assert_eq!(hover.fill, rgb(highlight));
            let mut now = Instant::now();
            let mut tween = Transition::new(rest, now);
            let mut last = rest;
            for target in [hover, rest, hover, rest] {
                for step in 0..=20 {
                    let at = now + motion::CONTROL * step / 20;
                    let (current, _) = tween.sample(at, target, false, false);
                    assert_eq!(current.fill.a, 1.);
                    assert_eq!(current.text, rest.text);
                    for channel in [|c: Rgba| c.r, |c: Rgba| c.g, |c: Rgba| c.b] {
                        let a = channel(last.fill);
                        let b = channel(target.fill);
                        assert!((a.min(b)..=a.max(b)).contains(&channel(current.fill)));
                    }
                    last = current;
                }
                assert_eq!(last, target);
                now += motion::CONTROL;
            }
        }
    }

    #[test]
    fn interrupted_transition_starts_at_visible_color_and_stops() {
        let start = Instant::now();
        let rest = Kind::Row(false).colors(true, false, false);
        let hover = Kind::Row(false).colors(true, true, false);
        let selected = Kind::Row(true).colors(true, false, false);
        let mut tween = Transition::new(rest, start);
        assert_eq!(tween.sample(start, hover, false, false), (rest, true));
        let middle = start + motion::CONTROL / 2;
        let (visible, _) = tween.sample(middle, hover, false, false);
        assert_ne!(visible, rest);
        assert_ne!(visible, hover);
        assert_eq!(
            tween.sample(middle, selected, false, false),
            (visible, true)
        );
        assert_eq!(
            tween.sample(middle + motion::CONTROL, selected, false, false),
            (selected, false)
        );
        assert_eq!(
            tween.sample(middle + motion::CONTROL, rest, false, true),
            (rest, false)
        );
    }

    #[test]
    fn disabled_controls_ignore_pointer() {
        for kind in [
            Kind::Tool,
            Kind::Danger,
            Kind::Row(true),
            Kind::Row(false),
            Kind::Primary(ConnectionStatus::Pending("Загрузка…").button_colors(false)),
        ] {
            assert_eq!(
                kind.colors(false, false, false),
                kind.colors(false, true, true)
            );
        }
    }
}
