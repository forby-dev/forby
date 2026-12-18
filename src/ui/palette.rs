use gpui_kit::{
    App, Hsla,
    base::{Theme, ThemeAppearance},
    rgb,
};

use crate::profiles::Appearance;
use gpui_kit::WindowAppearance;
use std::cell::Cell;

pub(super) struct Palette {
    light: bool,
    pub disconnect_text: u32,
    pub error_text: u32,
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
    light: false,
    disconnect_text: 0x06111b,
    error_text: 0x06111b,
    canvas: 0x06111b,
    panel: 0x0e1d2b,
    menu: 0x132838,
    surface_border: 0x233d50,
    control_border: 0x607f94,
    scroll_thumb: 0x57788d,
    text: 0xe7f7fb,
    muted_text: 0xabc5d2,
    disabled_text: 0x819eaf,
    primary: 0x22c7ee,
    disconnect: 0xff8a78,
    primary_text: 0x06111b,
    primary_disabled: 0x20394b,
    focus: 0x22c7ee,
    selected: 0x103547,
    selected_hover: 0x134054,
    hover: 0x172f41,
    pressed: 0x214354,
    online: 0x61dfbc,
    pending: 0xffc580,
    pending_panel: 0x423324,
    error: 0xff998b,
    error_panel: 0x42272b,
    data_proxy: 0x22c7ee,
    data_blocked: 0xff8a78,
    data_direct: 0x61dfbc,
};
const LIGHT: Palette = Palette {
    light: true,
    disconnect_text: 0xffffff,
    error_text: 0xffffff,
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
const fn mix(base: u32, tint: u32, percent: u32) -> u32 {
    let mut result = 0;
    let mut shift = 0;
    while shift < 24 {
        let a = (base >> shift) & 255;
        let b = (tint >> shift) & 255;
        result |= ((a * (100 - percent) + b * percent) / 100) << shift;
        shift += 8;
    }
    result
}

const fn scheme(colors: [u32; 5], light: bool, labels: [u32; 2]) -> Palette {
    let [canvas, panel, primary, disconnect, text] = colors;
    let [primary_text, disconnect_text] = labels;
    let base = if light { &LIGHT } else { &DARK };
    let focus = mix(primary, text, if light { 40 } else { 22 });
    Palette {
        light,
        canvas,
        panel,
        primary,
        disconnect,
        text,
        primary_text,
        disconnect_text,
        menu: mix(panel, text, 3),
        surface_border: mix(panel, text, 14),
        control_border: mix(panel, text, 52),
        scroll_thumb: mix(panel, text, 52),
        muted_text: mix(panel, text, 76),
        disabled_text: mix(panel, text, 60),
        primary_disabled: mix(panel, text, 12),
        focus,
        selected: mix(panel, primary, 13),
        selected_hover: mix(panel, primary, 18),
        hover: mix(panel, text, 6),
        pressed: mix(panel, text, 10),
        data_proxy: focus,
        ..*base
    }
}

pub(super) const THEMES: &[(Appearance, &str, &Palette)] = &[
    (Appearance::System, "Системная", &DARK),
    (Appearance::Light, "Светлая", &LIGHT),
    (Appearance::Dark, "Бирюза", &DARK),
    (
        Appearance::Ember,
        "Угли",
        &scheme(
            [0x140e0b, 0x221813, 0xff6a1a, 0xffc46b, 0xfbf1e8],
            false,
            [0x06111b, 0x06111b],
        ),
    ),
    (
        Appearance::Lagoon,
        "Лагуна",
        &scheme(
            [0xeef5f7, 0xffffff, 0x1f5bd8, 0x2ec4b6, 0x0d1b2a],
            true,
            [0xffffff, 0x06111b],
        ),
    ),
    (
        Appearance::Forest,
        "Лес",
        &scheme(
            [0x0f1511, 0x1a231c, 0xa3e35f, 0xf2d366, 0xeef4ea],
            false,
            [0x06111b, 0x06111b],
        ),
    ),
    (
        Appearance::Clay,
        "Терракота",
        &scheme(
            [0xf7f1e8, 0xfffcf7, 0xc2410c, 0x2f6e5e, 0x1e1a16],
            true,
            [0xffffff, 0xffffff],
        ),
    ),
    (
        Appearance::Iris,
        "Ирис",
        &scheme(
            [0x16112a, 0x231b3f, 0x9277ff, 0xff7eb8, 0xf4efff],
            false,
            [0x06111b, 0x06111b],
        ),
    ),
    (
        Appearance::Mint,
        "Мята",
        &scheme(
            [0xedf6ef, 0xfbfefb, 0x0b7a52, 0x93e9c0, 0x0d1f16],
            true,
            [0xffffff, 0x06111b],
        ),
    ),
    (
        Appearance::Cherry,
        "Вишня",
        &scheme(
            [0x170b0f, 0x27141b, 0xff3355, 0xffb3bf, 0xfff0f3],
            false,
            [0x06111b, 0x06111b],
        ),
    ),
    (
        Appearance::Honey,
        "Мёд",
        &scheme(
            [0xfff8e5, 0xfffdf7, 0xeca400, 0x2b3990, 0x221b0e],
            true,
            [0x06111b, 0xffffff],
        ),
    ),
    (
        Appearance::Rose,
        "Роза",
        &scheme(
            [0xfff1f6, 0xffffff, 0xd92a75, 0xff9b42, 0x2b0f1e],
            true,
            [0xffffff, 0x06111b],
        ),
    ),
];

// GPUI paints the app's single window and its overlays on the same UI thread.
thread_local! { static CURRENT: Cell<&'static Palette> = const { Cell::new(&DARK) }; }
pub(super) fn light() -> bool {
    current().light
}
pub(super) fn current() -> &'static Palette {
    CURRENT.get()
}

pub(super) const TRANSPARENT: Hsla = Hsla::transparent_black();

pub(super) fn install(theme: Appearance, cx: &mut App) {
    if theme == Appearance::System {
        return apply(cx.window_appearance(), cx);
    }
    let colors = THEMES.iter().find(|entry| entry.0 == theme).unwrap().2;
    install_colors(colors, cx);
}

pub(super) fn apply(appearance: WindowAppearance, cx: &mut App) {
    let light = matches!(
        appearance,
        WindowAppearance::Light | WindowAppearance::VibrantLight
    );
    install_colors(if light { &LIGHT } else { &DARK }, cx);
}

fn install_colors(palette: &'static Palette, cx: &mut App) {
    CURRENT.set(palette);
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
    colors.destructive_foreground = rgb(current().error_text).into();
    colors.border = rgb(current().surface_border).into();
    colors.input = rgb(current().control_border).into();
    colors.ring = rgb(current().focus).into();
    colors.selection = colors.accent;
}

#[cfg(test)]
mod tests {
    use super::THEMES;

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
    fn theme_choices_have_unique_names_and_persisted_values() {
        for (index, &(theme, name, _)) in THEMES.iter().enumerate() {
            let json = serde_json::to_string(&theme).unwrap();
            assert_eq!(
                serde_json::from_str::<super::Appearance>(&json).unwrap(),
                theme
            );
            assert!(
                THEMES[..index]
                    .iter()
                    .all(|&(other, label, _)| other != theme && label != name)
            );
        }
    }

    #[test]
    fn small_text_and_keyboard_focus_remain_legible_in_all_themes() {
        for &(_, _, p) in THEMES {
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
                (p.disconnect_text, p.disconnect),
                (p.error, p.error_panel),
                (p.pending, p.pending_panel),
                (p.error_text, p.error),
            ] {
                assert!(contrast(fg, bg) >= 4.5, "{fg:x} on {bg:x}");
            }
        }
    }
}
