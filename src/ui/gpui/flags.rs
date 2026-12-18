use std::{borrow::Cow, collections::HashMap, ops::Range, sync::LazyLock};

use anyhow::Result;
use gpui_kit::{AssetSource, Div, SharedString, div, img, prelude::*};
use rust_embed::RustEmbed;
use unicode_segmentation::UnicodeSegmentation;

use super::{
    icon, palette,
    theme::{dimensions, space},
};

const GLOBE: &[u8] = include_bytes!("../../../assets/forby/proxy.svg");

#[derive(RustEmbed)]
#[folder = "assets/twemoji/flags"]
pub(super) struct Flags;

impl AssetSource for Flags {
    fn load(&self, path: &str) -> Result<Option<Cow<'static, [u8]>>> {
        Ok(Self::get(path).map(|file| file.data))
    }

    fn list(&self, path: &str) -> Result<Vec<SharedString>> {
        Ok(Self::iter()
            .filter(|name| name.starts_with(path))
            .map(|name| name.into_owned().into())
            .collect())
    }
}

pub(super) fn label(text: &str) -> Div {
    sized_label(text, dimensions::ICON + space::SM)
}

pub(super) fn prominent_label(text: &str) -> Div {
    sized_label(text, gpui_kit::px(32.))
}

fn sized_label(text: &str, size: gpui_kit::Pixels) -> Div {
    if text.is_ascii() {
        return text_label(text);
    }
    let mut flags = flag_assets(text).peekable();
    if flags.peek().is_none() {
        return text_label(text);
    }

    let mut row = div().min_w_0().flex().items_center().overflow_hidden();
    let mut end = 0;
    for (range, path) in flags {
        if end < range.start {
            row = row.child(text_label(&text[end..range.start]));
        }
        row = row.child(img(path).size(size).flex_shrink_0().mr(space::MD));
        end = range.end;
    }
    if end < text.len() {
        row = row.child(text_label(text[end..].trim_start()));
    }
    row
}

// Align the names in the server list even when a subscription mixes flags, emoji and plain text.
pub(super) fn server_label(text: &str) -> Div {
    let text = text.trim_start();
    let first = text.graphemes(true).next().unwrap_or_default();
    if flag_assets(first).next().is_some() {
        return label(text);
    }
    let emoji = matches!(
        first.chars().next(),
        Some('\u{2600}'..='\u{27bf}' | '\u{1f000}'..='\u{1faff}')
    );
    let marker = div()
        .size(dimensions::ICON + space::SM)
        .flex_shrink_0()
        .flex()
        .items_center()
        .justify_center()
        .when(emoji, |slot| slot.child(first.to_owned()))
        .when(!emoji, |slot| {
            slot.child(icon(GLOBE).text_color(gpui_kit::rgb(palette::current().disabled_text)))
        });
    let name = if emoji {
        text[first.len()..].trim_start()
    } else {
        text
    };
    div()
        .flex()
        .min_w_0()
        .items_center()
        .gap(space::MD)
        .child(marker)
        .child(label(name))
}

fn text_label(text: &str) -> Div {
    div()
        .min_w_0()
        .overflow_hidden()
        .whitespace_nowrap()
        .text_ellipsis_middle()
        .child(text.to_owned())
}

fn flag_assets(text: &str) -> impl Iterator<Item = (Range<usize>, SharedString)> + '_ {
    static FLAGS: LazyLock<HashMap<String, SharedString>> = LazyLock::new(|| {
        Flags::iter()
            .filter_map(|path| {
                let emoji = path
                    .strip_suffix(".png")?
                    .split('-')
                    .map(|code| char::from_u32(u32::from_str_radix(code, 16).ok()?))
                    .collect::<Option<String>>()?;
                Some((emoji, path.into_owned().into()))
            })
            .collect()
    });
    text.grapheme_indices(true).filter_map(|(start, grapheme)| {
        if !matches!(
            grapheme.chars().next()?,
            '\u{1f1e6}'..='\u{1f1ff}' | '\u{1f3f4}'
        ) {
            return None;
        }
        let path = FLAGS.get(grapheme)?;
        Some((start..start + grapheme.len(), path.clone()))
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn flag_assets_cover_country_and_subdivision_emoji() {
        let text =
            "🇱🇻Латвия  🇩🇪 Германия 🌲 🏴\u{e0067}\u{e0062}\u{e0073}\u{e0063}\u{e0074}\u{e007f}";
        let flags: Vec<_> = flag_assets(text).collect();
        let paths: Vec<_> = flags.iter().map(|(_, path)| path.as_str()).collect();
        assert_eq!(
            paths,
            [
                "1f1f1-1f1fb.png",
                "1f1e9-1f1ea.png",
                "1f3f4-e0067-e0062-e0073-e0063-e0074-e007f.png",
            ]
        );
        assert_eq!(&text[flags[0].0.clone()], "🇱🇻");
        for path in paths {
            let image = Flags.load(path).unwrap().unwrap();
            assert!(image.starts_with(b"\x89PNG\r\n\x1a\n"));
        }
    }

    #[test]
    fn letters_unsupported_flags_and_other_emoji_keep_native_text() {
        assert_eq!(flag_assets("lvЛатвия LV 🇱 🇦🇦 🏴 🌲").count(), 0);
    }
}
