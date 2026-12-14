use gpui_kit::{prelude::*, *};

use super::{
    ERROR_ICON, Kind, TRASH_ICON, control, dimensions, icon, palette, radius, reveal, space,
    typography,
};

pub(super) fn build(
    level: PromptLevel,
    message: &str,
    detail: Option<&str>,
    answers: &[PromptButton],
    handle: PromptHandle,
    window: &mut Window,
    cx: &mut App,
) -> RenderablePromptHandle {
    let view = cx.new(|cx| Dialog {
        message: message.into(),
        detail: detail.map(SharedString::from),
        answers: answers
            .iter()
            .map(|answer| (answer.clone(), cx.focus_handle()))
            .collect(),
        focus: cx.focus_handle(),
        warning: matches!(level, PromptLevel::Warning),
    });
    handle.with_view(view, window, cx)
}

struct Dialog {
    message: SharedString,
    detail: Option<SharedString>,
    answers: Vec<(PromptButton, FocusHandle)>,
    focus: FocusHandle,
    warning: bool,
}

impl Dialog {
    fn key_down(&mut self, event: &KeyDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        let focused = self
            .answers
            .iter()
            .position(|(_, handle)| handle.is_focused(window));
        if event.is_held && matches!(event.keystroke.key.as_str(), "enter" | "space" | "escape") {
            cx.stop_propagation();
            window.prevent_default();
            return;
        }
        match event.keystroke.key.as_str() {
            "escape" | "."
                if event.keystroke.key == "escape"
                    || (cfg!(target_os = "macos") && event.keystroke.modifiers.platform) =>
            {
                if let Some(index) = self
                    .answers
                    .iter()
                    .position(|(answer, _)| answer.is_cancel())
                    .or_else(|| (self.answers.len() == 1).then_some(0))
                {
                    cx.emit(PromptResponse(index));
                }
            }
            "tab" if !self.answers.is_empty() => {
                let count = self.answers.len();
                let next = if event.keystroke.modifiers.shift {
                    (focused.unwrap_or(0) + count - 1) % count
                } else {
                    focused.map_or(0, |i| (i + 1) % count)
                };
                self.answers[next].1.focus(window, cx);
            }
            "enter" if focused.is_none() && !self.answers.is_empty() => cx.emit(PromptResponse(0)),
            _ => return,
        }
        cx.stop_propagation();
        window.prevent_default();
    }
}

impl Render for Dialog {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let actions = div().flex().justify_end().gap(space::MD).children(
            self.answers
                .iter()
                .enumerate()
                .map(|(index, (answer, handle))| {
                    let kind = if self.warning && !answer.is_cancel() {
                        Kind::Primary(control::Colors::new(
                            palette::current().error,
                            palette::current().primary_text,
                        ))
                    } else {
                        Kind::Quiet
                    };
                    control(("prompt-answer", index), true, kind, |button| {
                        button
                            .track_focus(handle)
                            .px(space::LG)
                            .font_weight(typography::EMPHASIS)
                            .child(answer.label().clone())
                            .on_click(cx.listener(move |_, _, _, cx| {
                                cx.emit(PromptResponse(index));
                                cx.stop_propagation();
                            }))
                    })
                }),
        );
        let body = div()
            .id("dialog-body")
            .max_h(dimensions::DIALOG_BODY.min(window.viewport_size().height - px(110.)))
            .overflow_y_scroll()
            .text_size(typography::DETAIL)
            .line_height(typography::DIALOG_LINE)
            .child(
                div()
                    .font_weight(typography::EMPHASIS)
                    .child(self.message.clone()),
            )
            .children(self.detail.clone().map(|detail| {
                div()
                    .mt(space::MD)
                    .text_size(typography::BODY)
                    .text_color(rgb(palette::current().muted_text))
                    .child(detail)
            }));
        div()
            .size_full()
            .occlude()
            .id("confirmation")
            .role(Role::AlertDialog)
            .aria_label(self.message.clone())
            .when_some(self.detail.clone(), |d, detail| d.aria_description(detail))
            .track_focus(&self.focus)
            .capture_key_down(cx.listener(Self::key_down))
            .flex()
            .items_center()
            .justify_center()
            .bg(rgb(0x101216).opacity(if palette::light() { 0.32 } else { 0.64 }))
            .child(reveal(
                "dialog",
                div()
                    .shadow_lg()
                    .w(dimensions::DIALOG_WIDTH.min(window.viewport_size().width - space::XL * 2.))
                    .flex()
                    .flex_col()
                    .gap(space::XL)
                    .p(space::XL)
                    .rounded(radius::PANEL)
                    .bg(rgb(palette::current().menu))
                    .text_color(rgb(palette::current().text))
                    .font_family(typography::SANS)
                    .text_size(typography::BODY)
                    .child(
                        div()
                            .flex()
                            .gap(space::LG)
                            .child(
                                icon(
                                    if self.warning
                                        && self.answers.iter().any(|(button, _)| {
                                            matches!(
                                                button.label().as_ref(),
                                                "Удалить" | "Сбросить"
                                            )
                                        })
                                    {
                                        TRASH_ICON
                                    } else {
                                        ERROR_ICON
                                    },
                                )
                                .mt(space::XS)
                                .size(dimensions::DIALOG_ICON)
                                .text_color(rgb(palette::current().error)),
                            )
                            .child(body.flex_1().min_w_0()),
                    )
                    .child(actions),
            ))
    }
}

impl EventEmitter<PromptResponse> for Dialog {}

impl Focusable for Dialog {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.answers
            .first()
            .map_or_else(|| self.focus.clone(), |(_, focus)| focus.clone())
    }
}
