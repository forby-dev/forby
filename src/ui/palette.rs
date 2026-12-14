use gpui_kit::{
    App, Hsla,
    base::{Theme, ThemeAppearance},
    rgb,
};

use gpui_kit::WindowAppearance;
use std::cell::Cell;

pub(super) struct Palette {
    pub canvas: u32,
    pub panel: u32,
    pub menu: u32,
    pub surface_border: u32,
    pub control_border: u32,
    pub scroll_thumb: u32,
    pub text: u32,
    pub muted_text: u32,
    pub disabled_text: u32,
    pub primary: u32,
    pub primary_text: u32,
    pub disconnect: u32,
    pub primary_disabled: u32,
    pub focus: u32,
    pub selected: u32,
    pub selected_hover: u32,
    pub hover: u32,
    pub pressed: u32,
    pub online: u32,
    pub pending: u32,
    pub pending_panel: u32,
    pub error: u32,
    pub error_panel: u32,
    pub data_proxy: u32,
    pub data_blocked: u32,
    pub data_direct: u32,
}
const DARK: Palette = Palette {
    canvas: 0x191c22,
    panel: 0x242831,
    menu: 0x292e38,
    surface_border: 0x383f4c,
    control_border: 0x707b90,
    scroll_thumb: 0x74747a,
    text: 0xf3f6fc,
    muted_text: 0xb5bfce,
    disabled_text: 0x939fb2,
    primary: 0x99bcff,
    disconnect: 0xe0e6f0,
    primary_text: 0x102038,
    primary_disabled: 0x363d4a,
    focus: 0xa6c8ff,
    selected: 0x293f62,
    selected_hover: 0x30496c,
    hover: 0x303743,
    pressed: 0x3a4659,
    online: 0x78e2bb,
    pending: 0xfaca86,
    pending_panel: 0x4c3b28,
    error: 0xff9f9e,
    error_panel: 0x4e3437,
    data_proxy: 0x98bff7,
    data_blocked: 0xee898c,
    data_direct: 0x71deb0,
};
const LIGHT: Palette = Palette {
    canvas: 0xf1f4f9,
    panel: 0xffffff,
    menu: 0xffffff,
    surface_border: 0xdfe5ee,
    control_border: 0x8794a8,
    scroll_thumb: 0x90939c,
    text: 0x182339,
    muted_text: 0x505e73,
    disabled_text: 0x65738a,
    primary: 0x174fc1,
    disconnect: 0x253953,
    primary_text: 0xffffff,
    primary_disabled: 0xe1e7f0,
    focus: 0x174cb2,
    selected: 0xdfebff,
    selected_hover: 0xd4e4ff,
    hover: 0xedf2f9,
    pressed: 0xd3e0f6,
    online: 0x006348,
    pending: 0x804401,
    pending_panel: 0xffeccb,
    error: 0xa82036,
    error_panel: 0xffe6eb,
    data_proxy: 0x336daf,
    data_blocked: 0xd04950,
    data_direct: 0x008670,
};
// GPUI paints the app's single window and its overlays on the same UI thread.
thread_local! { static LIGHT_MODE: Cell<bool> = const { Cell::new(false) }; }
pub(super) fn light() -> bool {
    LIGHT_MODE.get()
}
pub(super) fn current() -> &'static Palette {
    if light() { &LIGHT } else { &DARK }
}

pub(super) const TRANSPARENT: Hsla = Hsla::transparent_black();

pub(super) fn install(theme: crate::profiles::Appearance, cx: &mut App) {
    use crate::profiles::Appearance;
    let appearance = match theme {
        Appearance::System => cx.window_appearance(),
        Appearance::Dark => WindowAppearance::Dark,
        Appearance::Light => WindowAppearance::Light,
    };
    apply(appearance, cx);
}

pub(super) fn apply(appearance: WindowAppearance, cx: &mut App) {
    LIGHT_MODE.set(matches!(
        appearance,
        WindowAppearance::Light | WindowAppearance::VibrantLight
    ));
    let theme = Theme::global_mut(cx);
    theme.appearance = if light() {
        ThemeAppearance::Light
    } else {
        ThemeAppearance::Dark
    };
    let colors = &mut theme.tokens.colors;
    colors.background = rgb(current().canvas).into();
    colors.foreground = rgb(current().text).into();
    colors.surface = rgb(current().panel).into();
    colors.surface_foreground = colors.foreground;
    colors.primary = rgb(current().primary).into();
    colors.primary_foreground = rgb(current().primary_text).into();
    colors.secondary = rgb(current().menu).into();
    colors.secondary_foreground = colors.foreground;
    colors.muted = rgb(current().primary_disabled).into();
    colors.muted_foreground = rgb(current().muted_text).into();
    colors.accent = rgb(current().selected).into();
    colors.accent_foreground = colors.foreground;
    colors.destructive = rgb(current().error).into();
    colors.destructive_foreground = colors.primary_foreground;
    colors.border = rgb(current().surface_border).into();
    colors.input = rgb(current().control_border).into();
    colors.ring = rgb(current().focus).into();
    colors.selection = colors.accent;
}

#[cfg(test)]
mod tests {
    use super::{DARK, LIGHT};

    fn luminance(color: u32) -> f64 {
        let channel = |shift: u32| {
            let v = ((color >> shift) & 255) as f64 / 255.;
            if v <= 0.04045 {
                v / 12.92
            } else {
                ((v + 0.055) / 1.055).powf(2.4)
            }
        };
        0.2126 * channel(16) + 0.7152 * channel(8) + 0.0722 * channel(0)
    }

    fn contrast(fg: u32, bg: u32) -> f64 {
        let (a, b) = (luminance(fg), luminance(bg));
        (a.max(b) + 0.05) / (a.min(b) + 0.05)
    }

    #[test]
    fn small_text_and_keyboard_focus_remain_legible_in_both_themes() {
        for p in [&LIGHT, &DARK] {
            for bg in [
                p.panel,
                p.menu,
                p.canvas,
                p.selected,
                p.selected_hover,
                p.hover,
            ] {
                for fg in [p.text, p.muted_text, p.online, p.pending, p.error] {
                    assert!(contrast(fg, bg) >= 4.5, "{fg:x} on {bg:x}");
                }
                assert!(contrast(p.focus, bg) >= 3.);
            }
            for (fg, bg) in [
                (p.primary_text, p.primary),
                (p.primary_text, p.disconnect),
                (p.error, p.error_panel),
                (p.pending, p.pending_panel),
                (p.primary_text, p.error),
            ] {
                assert!(contrast(fg, bg) >= 4.5, "{fg:x} on {bg:x}");
            }
        }
    }
}
