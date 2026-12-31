//! Checkbox: a 16 px accent box with a tick, plus its label.

use gpui::{
    App, ElementId, InteractiveElement, IntoElement, ParentElement, SharedString,
    StatefulInteractiveElement, Styled, Window, div, prelude::FluentBuilder, px,
};

use crate::ui::components::button::DISABLED_OPACITY;
use crate::ui::components::focus::Tabbable;
use crate::ui::theme;

pub fn checkbox(
    id: impl Into<ElementId>,
    label: impl Into<SharedString>,
    checked: bool,
    on_toggle: impl Fn(bool, &mut Window, &mut App) + 'static,
) -> impl IntoElement {
    checkbox_enabled(id, label, checked, true, on_toggle)
}

pub fn checkbox_enabled(
    id: impl Into<ElementId>,
    label: impl Into<SharedString>,
    checked: bool,
    enabled: bool,
    on_toggle: impl Fn(bool, &mut Window, &mut App) + 'static,
) -> impl IntoElement {
    let mut tick = div()
        .flex()
        .items_center()
        .justify_center()
        .size(px(16.0))
        .flex_none()
        .rounded(px(4.0))
        .border_1()
        .border_color(if checked {
            theme::accent()
        } else {
            theme::border_control()
        });
    if checked {
        tick = tick
            .bg(theme::accent())
            .text_size(theme::TEXT_SM)
            .text_color(theme::on_accent())
            .child("✓");
    }
    div()
        .id(id)
        .flex()
        .items_start()
        .gap(px(8.0))
        // The border is the focus ring; the margin keeps it from moving anything.
        .border_1()
        .border_color(gpui::transparent_black())
        .rounded(px(4.0))
        .m(px(-1.0))
        .text_size(theme::TEXT_MD)
        .text_color(theme::text())
        .tabbable()
        .when(enabled, |s| {
            s.cursor_pointer()
                .on_click(move |_, window, cx| on_toggle(!checked, window, cx))
        })
        .when(!enabled, |s| s.opacity(DISABLED_OPACITY))
        .child(tick.mt(px(1.0)))
        .child(div().flex_1().min_w_0().child(label.into()))
}
