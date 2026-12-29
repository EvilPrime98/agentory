//! Icon button: a 24 px target, the WCAG 2.2 minimum, around a smaller glyph.

use gpui::{
    Div, ElementId, InteractiveElement, IntoElement, ParentElement, Stateful,
    StatefulInteractiveElement, Styled, div, px,
};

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
        .cursor_pointer()
        .child(glyph)
}

/// The glyph is the only label, so give the button a tooltip.
pub fn icon_button(id: impl Into<ElementId>, glyph: impl IntoElement) -> Stateful<Div> {
    base(id, glyph)
        .hover(|s| s.bg(theme::hover()))
        .active(|s| s.bg(theme::pressed()))
}

pub fn icon_toggle(id: impl Into<ElementId>, on: bool, glyph: impl IntoElement) -> Stateful<Div> {
    if on {
        base(id, glyph).bg(theme::accent_soft())
    } else {
        icon_button(id, glyph)
    }
}
