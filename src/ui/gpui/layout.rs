use super::*;

/// Keep explicit preferences separate from the constraints of the current window.
#[derive(Default)]
pub(super) struct Panes {
    pub server_width: Option<f32>,
    pub collapsed: bool,
    pub drill_in: bool,
    pub dragging: Option<Pixels>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum View {
    Split,
    Servers,
    Details,
}

#[derive(Clone, Copy)]
pub(super) struct Layout {
    pub margin: Pixels,
    pub servers: Pixels,
    pub max_servers: Pixels,
    pub compact: bool,
    pub short: bool,
    pub compact_mode: bool,
    pub split: bool,
}

impl Layout {
    pub const MIN_SERVERS: Pixels = px(298.);
    const MIN_DETAILS: Pixels = px(426.);

    pub fn new(viewport: Size<Pixels>, width: Option<f32>) -> Self {
        let split = viewport.width >= dimensions::SPLIT_WIDTH;
        let compact = viewport.width < px(660.);
        let short = viewport.height < px(510.);
        let margin = if short || compact {
            space::LG
        } else if viewport.width < px(1040.) {
            space::XL
        } else {
            space::DESKTOP
        };
        let available = viewport.width - margin * 2. - dimensions::DIVIDER;
        let max_servers = (available - Self::MIN_DETAILS)
            .min(px(560.))
            .max(Self::MIN_SERVERS);
        let servers = width
            .filter(|w| w.is_finite())
            .map(px)
            .unwrap_or((available * 0.34).clamp(px(320.), px(460.)))
            .clamp(Self::MIN_SERVERS, max_servers);
        let compact_mode = compact || (split && available - servers < px(510.));
        Self {
            margin,
            servers,
            max_servers,
            compact,
            short,
            split,
            compact_mode,
        }
    }

    pub fn view(self, panes: &Panes, has_list: bool) -> View {
        if !has_list || (!self.split && panes.drill_in) {
            View::Details
        } else if self.split && !panes.collapsed {
            View::Split
        } else {
            View::Servers
        }
    }

    pub fn set_details(self, panes: &mut Panes, show: bool) {
        if self.split {
            panes.collapsed = !show;
        } else {
            panes.drill_in = show;
        }
    }

    pub fn resize(self, width: Pixels) -> Option<f32> {
        Some(width.clamp(Self::MIN_SERVERS, self.max_servers).into())
    }
}

// Save normal logical dimensions, never device coordinates or profile data.
#[derive(serde::Serialize, serde::Deserialize, Default, PartialEq, Debug)]
pub(super) struct Preferences {
    width: f32,
    height: f32,
    maximized: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub server_width: Option<f32>,
}

impl Preferences {
    pub fn load() -> Option<Self> {
        let file = profiles::data_directory().ok()?.join("window.json");
        serde_json::from_slice(&std::fs::read(file).ok()?).ok()
    }

    fn bounded_size(&self, available: Size<Pixels>) -> Size<Pixels> {
        size(
            px(self.width)
                .min(available.width)
                .max(dimensions::MIN_WIDTH),
            px(self.height)
                .min(available.height)
                .max(dimensions::MIN_HEIGHT),
        )
    }

    pub fn bounds(saved: Option<&Self>, login: bool, cx: &App) -> WindowBounds {
        let available = cx
            .primary_display()
            .map(|d| d.visible_bounds().size)
            .unwrap_or(size(dimensions::WINDOW_WIDTH, dimensions::WINDOW_HEIGHT));
        let initial = Self {
            width: dimensions::WINDOW_WIDTH.into(),
            height: dimensions::WINDOW_HEIGHT.into(),
            ..Self::default()
        };
        let restore = Bounds::centered(None, saved.unwrap_or(&initial).bounded_size(available), cx);
        if !login && saved.is_some_and(|prefs| prefs.maximized) {
            WindowBounds::Maximized(restore)
        } else {
            WindowBounds::Windowed(restore)
        }
    }

    pub fn save(bounds: WindowBounds, server_width: Option<f32>) {
        let size = bounds.get_bounds().size;
        if size.width <= px(0.) || size.height <= px(0.) {
            return;
        }
        let prefs = Self {
            width: size.width.into(),
            height: size.height.into(),
            server_width,
            maximized: matches!(bounds, WindowBounds::Maximized(_)),
        };
        if let Ok(dir) = profiles::data_directory() {
            let _ = profiles::write_json(&dir.join("window.json"), &prefs);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::{Layout, Panes, Preferences, View, dimensions as d, px, size};

    #[test]
    fn old_windows_restore_with_available_space_and_optional_sidebar_width() {
        let mut saved: Preferences =
            serde_json::from_str(r#"{"width":400,"height":360,"maximized":false,"panel":520}"#)
                .unwrap();
        assert_eq!(
            saved.bounded_size(size(px(1920.), px(1080.))),
            size(d::MIN_WIDTH, d::MIN_HEIGHT)
        );
        assert_eq!(saved.server_width, None);
        saved.width = 2560.;
        saved.height = 1440.;
        saved.server_width = Some(380.);
        let screen = size(px(1024.), px(600.));
        assert_eq!(saved.bounded_size(screen), screen);
        let json = serde_json::to_string(&saved).unwrap();
        assert_eq!(serde_json::from_str::<Preferences>(&json).unwrap(), saved);
    }

    #[test]
    fn split_fits_both_panes_without_overwriting_requested_width() {
        for width in 800..=3840 {
            for preferred in [None, Some(-1.), Some(420.), Some(9999.)] {
                let viewport = size(px(width as f32), px(560.));
                let l = Layout::new(viewport, preferred);
                let right = viewport.width - l.margin * 2. - l.servers - d::DIVIDER;
                assert!(right >= Layout::MIN_DETAILS);
                assert!(l.servers >= Layout::MIN_SERVERS && l.servers <= px(560.));
                assert_eq!(l.resize(px(0.)), Some(Layout::MIN_SERVERS.into()));
                assert_eq!(l.resize(px(10000.)), Some(l.max_servers.into()));
            }
        }
    }

    #[test]
    fn compact_navigation_does_not_change_desktop_preference() {
        let mut panes = Panes::default();
        let wide = Layout::new(size(px(800.), px(600.)), None);
        let narrow = Layout::new(size(px(799.), px(600.)), None);
        assert_eq!(wide.view(&panes, true), View::Split);
        assert_eq!(narrow.view(&panes, true), View::Servers);
        narrow.set_details(&mut panes, true);
        assert_eq!(narrow.view(&panes, true), View::Details);
        wide.set_details(&mut panes, false);
        assert_eq!(wide.view(&panes, true), View::Servers);
        assert_eq!(wide.view(&panes, false), View::Details);
        narrow.set_details(&mut panes, false);
        assert_eq!(wide.view(&panes, true), View::Servers);
        wide.set_details(&mut panes, true);
        assert_eq!(narrow.view(&panes, true), View::Servers);
    }
}
