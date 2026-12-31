use gpui::{App, KeyDownEvent, MouseButton, StatefulInteractiveElement, Styled, Window};

use crate::ui::theme;

pub trait Tabbable: StatefulInteractiveElement {
    /// A Tab stop with a ring that only shows while navigating by keyboard. Give the element an
    /// id and a 1 px border (transparent will do): the ring is that border.
    ///
    /// A mouse click leaves focus where it was, so pressing a button does not take the caret away
    /// from a field or the terminal.
    fn tabbable(self) -> Self {
        self.focusable()
            .tab_stop(true)
            .focus_visible(|s| s.border_color(theme::text()))
            .on_mouse_down(MouseButton::Left, |_, window, _| window.prevent_default())
    }
}

impl<E: StatefulInteractiveElement> Tabbable for E {}

/// GPUI does not move focus on Tab by itself. Put this on a root element: whatever uses Tab for
/// something else (terminal, code editor) stops the event before it gets there.
pub fn on_tab(event: &KeyDownEvent, window: &mut Window, cx: &mut App) {
    let ks = &event.keystroke;
    if ks.key != "tab" || ks.modifiers.control || ks.modifiers.alt || ks.modifiers.platform {
        return;
    }
    step(ks.modifiers.shift, window, cx);
    cx.stop_propagation();
}

pub fn step(back: bool, window: &mut Window, cx: &mut App) {
    if back {
        window.focus_prev(cx);
    } else {
        window.focus_next(cx);
    }
}
