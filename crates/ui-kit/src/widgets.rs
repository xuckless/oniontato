//! Widgets the screens share, drawn from theme tokens.

use std::sync::Arc;

use parallax::{
    TestTextExt as _,
    gpui::{self, Image, ImageFormat, ImageSource, KeyBinding, NoAction},
    prelude::*,
    widgets::{Avatar, AvatarSize, AvatarStatus, Heading, Space, Text, generic::Select},
};

use crate::theme::{on_potato, potato};

/// The key context of a [`choice`].
const CHOICE: &str = "Choice";

/// Binds what [`choice`] needs, once at start.
pub(crate) fn bind_choice_keys(cx: &mut App) {
    let keys = ["up", "down", "home", "end", "pageup", "pagedown"];
    cx.bind_keys(keys.map(|key| KeyBinding::new(key, NoAction, Some(CHOICE))));
}

/// A select that can be worked with the keys wherever it stands. A `ScrollView` around it binds the arrow keys to
/// scrolling, which would take them before the select's list hears them; this gives them back.
pub fn choice(select: Select) -> Div {
    div().key_context(CHOICE).child(select)
}

/// The format of an encoded picture, by its first bytes.
pub fn image_format(bytes: &[u8]) -> Option<ImageFormat> {
    match bytes {
        [0x89, b'P', b'N', b'G', ..] => Some(ImageFormat::PNG),
        [0xFF, 0xD8, 0xFF, ..] => Some(ImageFormat::JPEG),
        [b'G', b'I', b'F', b'8', ..] => Some(ImageFormat::GIF),
        [
            b'R',
            b'I',
            b'F',
            b'F',
            _,
            _,
            _,
            _,
            b'W',
            b'E',
            b'B',
            b'P',
            ..,
        ] => Some(ImageFormat::WEBP),
        _ => None,
    }
}

/// An encoded picture as an image source; `None` for a format we don't know.
pub fn image_source(bytes: &Arc<[u8]>) -> Option<ImageSource> {
    let format = image_format(bytes)?;
    Some(Arc::new(Image::from_bytes(format, bytes.to_vec())).into())
}

/// A person's or org's picture, with initials until there is one. `online` draws the presence dot.
pub fn avatar(
    name: &str,
    picture: Option<&Arc<[u8]>>,
    size: AvatarSize,
    online: Option<bool>,
) -> Avatar {
    let mut avatar = Avatar::new().name(name.to_owned()).size(size);
    if let Some(source) = picture.and_then(image_source) {
        avatar = avatar.src(source);
    }
    match online {
        Some(true) => avatar.status(AvatarStatus::Online),
        Some(false) => avatar.status(AvatarStatus::Offline),
        _ => avatar,
    }
}

/// A count in a pill: unread in the theme's quiet colours, mentions in potato. `None` for zero.
pub fn count_badge(count: u32, mention: bool, cx: &App) -> Option<Div> {
    if count == 0 {
        return None;
    }
    let theme = cx.theme();
    let (fill, ink) = match mention {
        true => (potato(), on_potato()),
        false => (theme.colors.muted, theme.colors.foreground),
    };
    let text = if count > 99 {
        "99+".to_owned()
    } else {
        count.to_string()
    };
    Some(
        div()
            .flex_none()
            .flex()
            .justify_center()
            .px_1p5()
            .min_w(rems(1.25))
            .rounded(theme.radius.full)
            .bg(fill)
            .text_color(ink)
            .text_size(theme.text.caption.size)
            .child(text),
    )
}

/// The middle of a screen with nothing on it: a title and what to do about it. Add actions as children.
pub fn empty_state(
    title: impl Into<SharedString>,
    hint: impl Into<SharedString>,
    window: &Window,
    cx: &App,
) -> Div {
    div()
        .size_full()
        .flex()
        .flex_col()
        .items_center()
        .justify_center()
        .gap(Space::Related.px(window, cx))
        .p(Space::Section.px(window, cx))
        .text_center()
        .child(Heading::h3(title))
        .child(Text::muted(hint))
}

/// A selectable row: the list's conversations and the people.
pub fn row(
    id: impl Into<gpui::ElementId>,
    selected: bool,
    window: &Window,
    cx: &App,
) -> Stateful<Div> {
    let theme = cx.theme();
    let (accent, ink) = (theme.colors.accent, theme.colors.accent_foreground);
    div()
        .id(id)
        .flex()
        .items_center()
        .gap(Space::Related.px(window, cx))
        .w_full()
        .min_h(theme.size.min_touch_target)
        .px(Space::Related.px(window, cx))
        .py(Space::Tight.px(window, cx))
        .rounded(theme.radius.md)
        .cursor_pointer()
        .focusable()
        .tab_stop(true)
        .border_1()
        .border_color(gpui::transparent_black())
        .focus_visible(|style| style.border_color(theme.colors.ring))
        .when(selected, |row| row.bg(accent).text_color(ink))
        .when(!selected, |row| {
            row.hover(|style| style.bg(theme.colors.muted))
        })
}

/// A small heading over a part of a list.
pub fn section_label(text: impl Into<SharedString>, window: &Window, cx: &App) -> Div {
    div()
        .px(Space::Related.px(window, cx))
        .pt(Space::Group.px(window, cx))
        .pb(Space::Inline.px(window, cx))
        .child(Text::caption(text))
}

/// A page's title row: the name, then actions added as children at the end.
pub fn page_header(title: impl Into<SharedString>, window: &Window, cx: &App) -> Div {
    let theme = cx.theme();
    div()
        .flex()
        .flex_none()
        .items_center()
        .gap(Space::Related.px(window, cx))
        .p(Space::Group.px(window, cx))
        .border_b_1()
        .border_color(theme.colors.border)
        .child(div().flex_1().min_w_0().child(Heading::h3(title)))
}

/// A line the person is told, which tests can read back: what is protected, what went wrong.
pub fn note(words: impl Into<SharedString>) -> impl IntoElement {
    let words = words.into();
    Text::muted(words.clone()).test_text(words)
}
