//! Icon button: a 24 px target, the WCAG 2.2 minimum, around a smaller glyph.

use gpui::{
    App, ClickEvent, Div, ElementId, InteractiveElement, IntoElement, ParentElement, Stateful,
    StatefulInteractiveElement, Styled, Window, div, prelude::FluentBuilder, px,
};

use crate::ui::components::button::DISABLED_OPACITY;
use crate::ui::components::focus::Tabbable;
use crate::ui::icons::{Icon, icon};
use crate::ui::theme;

fn base(id: impl Into<ElementId>, glyph: impl IntoElement) -> Stateful<Div> {
    div()
        .id(id)
        .flex()
        .flex_none()
        .items_center()
        .justify_center()
        .size(px(24.0))
        .rounded(px(4.0))
        .border_1()
        .border_color(gpui::transparent_black())
        .tabbable()
        .child(glyph)
}

/// The glyph is the only label, so give the button a tooltip.
pub fn icon_button(id: impl Into<ElementId>, glyph: impl IntoElement) -> Stateful<Div> {
    base(id, glyph)
        .cursor_pointer()
        .hover(|s| s.bg(theme::hover()))
        .active(|s| s.bg(theme::pressed()))
}

pub fn icon_toggle(id: impl Into<ElementId>, on: bool, glyph: impl IntoElement) -> Stateful<Div> {
    if on {
        base(id, glyph).cursor_pointer().bg(theme::accent_soft())
    } else {
        icon_button(id, glyph)
    }
}

pub fn glyph_button(
    id: impl Into<ElementId>,
    glyph: Icon,
    on_click: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static,
) -> Stateful<Div> {
    glyph_button_enabled(id, glyph, true, on_click)
}

pub fn glyph_button_enabled(
    id: impl Into<ElementId>,
    glyph: Icon,
    enabled: bool,
    on_click: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static,
) -> Stateful<Div> {
    let glyph = icon(glyph, px(14.0)).text_color(theme::text_muted());
    if enabled {
        icon_button(id, glyph).on_click(on_click)
    } else {
        base(id, glyph).when(true, |s| s.opacity(DISABLED_OPACITY))
    }
}
