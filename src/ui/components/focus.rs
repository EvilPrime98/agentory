use gpui::{InteractiveElement, MouseButton, StatefulInteractiveElement, StyleRefinement, Styled};

use crate::ui::theme;

pub fn focus_ring(style: StyleRefinement) -> StyleRefinement {
    style.border_color(theme::text_muted())
}

/// Keeps a mouse click on the element from taking the keyboard focus, so the terminal keeps it.
pub fn keep_focus<E: InteractiveElement>(element: E) -> E {
    element.on_mouse_down(MouseButton::Left, |_, window, _| window.prevent_default())
}

/// gpui clicks a focused element on Enter and Space.
pub fn tabbable<E: StatefulInteractiveElement + Styled>(element: E) -> E {
    keep_focus(element.tab_index(0).border_1().focus_visible(focus_ring))
}
