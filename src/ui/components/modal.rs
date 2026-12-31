use std::rc::Rc;

use gpui::{
    App, Div, FocusHandle, InteractiveElement, KeyBinding, MouseButton, ParentElement,
    SharedString, Stateful, Styled, Window, actions, div, px,
};

use crate::ui::components::focus;
use crate::ui::theme;

actions!(modal, [Dismiss]);

const CONTEXT: &str = "Modal";

/// Tab stops in the window to walk before giving up on finding one inside the dialog.
const MAX_STEPS: usize = 2000;

pub fn bind_keys(cx: &mut App) {
    cx.bind_keys([KeyBinding::new("escape", Dismiss, Some(CONTEXT))]);
}

pub fn card(width: f32, title: impl Into<SharedString>) -> Div {
    div()
        .flex()
        .flex_col()
        .gap(px(14.0))
        .w(px(width))
        .max_w_full()
        .p(px(20.0))
        .bg(theme::bg_modal())
        .shadow(theme::shadow_modal())
        .border_1()
        .border_color(theme::border_subtle())
        .rounded(px(14.0))
        .child(
            div()
                .text_size(theme::TEXT_LG)
                .font_weight(gpui::FontWeight::BOLD)
                .text_color(theme::text())
                .child(title.into()),
        )
}

pub fn actions_row() -> Div {
    div().flex().justify_end().gap(px(8.0)).mt(px(4.0))
}

/// `card` centred over the window. `focus` marks what counts as inside the dialog: give the
/// keyboard to it, or to a field in the card, when opening.
pub fn modal(
    focus: &FocusHandle,
    card: Div,
    on_dismiss: impl Fn(&mut Window, &mut App) + 'static,
) -> Stateful<Div> {
    let on_dismiss = Rc::new(on_dismiss);
    let escape = on_dismiss.clone();
    let inside = focus.clone();
    div()
        .id("modal-overlay")
        .key_context(CONTEXT)
        .track_focus(focus)
        .on_action(move |_: &Dismiss, window, cx| escape(window, cx))
        .on_key_down(move |event, window, cx| {
            if event.keystroke.key != "tab" {
                return;
            }
            let back = event.keystroke.modifiers.shift;
            focus::step(back, window, cx);
            for _ in 0..MAX_STEPS {
                if inside.contains_focused(window, cx) {
                    break;
                }
                focus::step(back, window, cx);
            }
            cx.stop_propagation();
        })
        .absolute()
        .inset_0()
        .flex()
        .items_center()
        .justify_center()
        .p(px(16.0))
        .bg(theme::scrim())
        .occlude()
        .on_mouse_down(MouseButton::Left, move |_, window, cx| {
            on_dismiss(window, cx)
        })
        .child(
            card.id("modal-card")
                // Clicks inside must not reach the dismissing backdrop.
                .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation()),
        )
}
