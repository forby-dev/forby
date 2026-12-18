use gpui_kit::{Pixels, px};

pub mod space {
    use super::*;

    pub const XS: Pixels = px(2.);
    pub const SM: Pixels = px(4.);
    pub const MD: Pixels = px(8.);
    pub const LG: Pixels = px(12.);
    pub const XL: Pixels = px(16.);
    pub const DESKTOP: Pixels = px(24.);

    pub const SWITCH_INSET: Pixels = px(3.);
    pub const ICON_GAP: Pixels = px(6.);
}

pub mod radius {
    use super::*;

    pub const SCROLL_THUMB: Pixels = px(2.);
    pub const CONTROL: Pixels = px(8.);
    pub const GROUP: Pixels = px(9.);
    pub const PRIMARY: Pixels = px(12.);
    pub const PANEL: Pixels = px(12.);
}

pub mod dimensions {
    use super::*;

    pub const WINDOW_WIDTH: Pixels = px(1160.);
    pub const WINDOW_HEIGHT: Pixels = px(740.);
    pub const MIN_WIDTH: Pixels = px(400.);
    pub const MIN_HEIGHT: Pixels = px(400.);
    pub const SPLIT_WIDTH: Pixels = px(800.);
    pub const TOP_BAR: Pixels = px(52.);
    pub const SUMMARY: Pixels = px(68.);
    pub const DIVIDER: Pixels = px(24.);
    pub const METRICS: Pixels = px(78.);
    pub const LIST_TOOLBAR: Pixels = px(58.);
    pub const SERVER_TOOLBAR: Pixels = px(60.);
    pub const NOTICE: Pixels = px(44.);
    pub const BUTTON_HEIGHT: Pixels = px(36.);
    pub const THEME_WIDTH: Pixels = px(148.);
    pub const SWITCH_WIDTH: Pixels = px(38.);
    pub const SWITCH_HEIGHT: Pixels = px(22.);
    pub const SWITCH_KNOB: Pixels = px(16.);
    pub const SEARCH_CLEAR: Pixels = px(26.);
    pub const ROW_HEIGHT: Pixels = px(52.);
    pub const PRIMARY_HEIGHT: Pixels = px(50.);
    pub const PRIMARY_WIDTH: Pixels = px(252.);
    pub const PING_BUTTON_WIDTH: Pixels = px(112.);
    pub const ICON: Pixels = px(18.);
    pub const MENU_ICON: Pixels = px(15.);
    pub const POWER_ICON: Pixels = px(18.);
    pub const BORDER: Pixels = px(1.);
    pub const STATUS_DOT: Pixels = px(9.);
    pub const PING_FACE: Pixels = px(22.);
    pub const ACTION_FACE: Pixels = px(24.);
    pub const DIALOG_ICON: Pixels = px(22.);
    pub const DIALOG_BODY: Pixels = px(320.);
    pub const DIALOG_WIDTH: Pixels = px(490.);
    pub const TOOLTIP_WIDTH: Pixels = px(440.);
    pub const STATISTICS_BAR: Pixels = px(10.);
    pub const MENU_MIN_WIDTH: Pixels = px(252.);
    pub const SCROLL_TRACK: Pixels = px(6.);
    pub const SCROLL_THUMB: Pixels = px(4.);
}

pub mod typography {
    use super::*;
    use gpui_kit::FontWeight;

    pub const SANS: &str = ".SystemUIFont";
    pub const BODY_LINE: Pixels = px(19.);
    pub const DIALOG_LINE: Pixels = px(22.);
    pub const BODY: Pixels = px(14.);
    pub const CAPTION: Pixels = px(12.);
    pub const DETAIL: Pixels = px(15.);
    pub const LARGE: Pixels = px(15.);
    pub const TITLE: Pixels = px(21.);
    pub const WELCOME: Pixels = px(28.);
    #[cfg(windows)]
    pub const MONO: &str = "Consolas";
    #[cfg(target_os = "macos")]
    pub const MONO: &str = "Menlo";
    #[cfg(target_os = "linux")]
    pub const MONO: &str = "DejaVu Sans Mono";
    pub const EMPHASIS: FontWeight = FontWeight::SEMIBOLD;
}

pub mod motion {
    use std::time::Duration;

    pub const REVEAL_OFFSET: gpui_kit::Pixels = gpui_kit::px(3.);
    pub const SWAP_TRAVEL: f32 = 0.0;
    pub const SELECT: Duration = Duration::from_millis(150);
    pub const PRESS: Duration = Duration::from_millis(38);
    pub const CONTROL: Duration = Duration::from_millis(80);
    pub const REVEAL: Duration = Duration::from_millis(105);
    pub const SPIN: Duration = Duration::from_millis(600);
    pub const SWAP: Duration = Duration::from_millis(110);
}
