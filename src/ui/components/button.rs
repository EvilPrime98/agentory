//! Button: 34 px tall, 4 px radius, 13 px / 600. The compact one is 26 px for dense panels.

use gpui::{
    App, ClickEvent, ElementId, InteractiveElement, ParentElement, SharedString, Stateful,
    StatefulInteractiveElement, Styled, Window, div, prelude::FluentBuilder, px,
};

use crate::ui::components::focus::Tabbable;
use crate::ui::theme;

pub const DISABLED_OPACITY: f32 = 0.4;

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum ButtonVariant {
    /// Solid accent; the confirm button in dialogs (`classic`).
    Classic,
    Secondary,
    #[allow(dead_code)]
    Ghost,
}

pub fn button(
    id: impl Into<ElementId>,
    label: impl Into<SharedString>,
    variant: ButtonVariant,
    on_click: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static,
) -> Stateful<gpui::Div> {
    let base = div()
        .id(id)
        .flex()
        .items_center()
        .justify_center()
        .gap(px(6.0))
        .h(px(34.0))
        .min_w(px(96.0))
        .px(px(16.0))
        .rounded(px(4.0))
        .border_1()
        .border_color(gpui::transparent_black())
        .text_size(theme::TEXT_MD)
        .font_weight(gpui::FontWeight::SEMIBOLD)
        .whitespace_nowrap()
        .cursor_pointer()
        .tabbable()
        .on_click(on_click)
        .child(label.into());
    match variant {
        ButtonVariant::Classic => base
            .bg(theme::accent())
            .text_color(theme::on_accent())
            .shadow(theme::shadow_control())
            .hover(|s| s.bg(theme::accent_hover()))
            .active(|s| s.bg(theme::accent()).shadow(Vec::new())),
        ButtonVariant::Secondary => base
            .bg(theme::bg_panel())
            .shadow(theme::shadow_control())
            .border_color(theme::border_subtle())
            .text_color(theme::text())
            .hover(|s| {
                s.bg(theme::btn_hover())
                    .border_color(theme::border_strong())
            })
            .active(|s| s.bg(theme::btn_active())),
        ButtonVariant::Ghost => base
            .text_color(theme::text_secondary())
            .hover(|s| s.bg(theme::hover_soft()).text_color(theme::text()))
            .active(|s| s.bg(theme::pressed())),
    }
}

fn compact(id: impl Into<ElementId>, label: impl Into<SharedString>) -> Stateful<gpui::Div> {
    div()
        .id(id)
        .flex()
        .items_center()
        .justify_center()
        .h(px(26.0))
        .px(px(10.0))
        .rounded(px(4.0))
        .border_1()
        .border_color(theme::border_subtle())
        .text_size(theme::TEXT_SM)
        .whitespace_nowrap()
        .tabbable()
        .child(label.into())
}

/// Compact text button for dense panels.
pub fn small_button(
    id: impl Into<ElementId>,
    label: impl Into<SharedString>,
    on_click: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static,
) -> Stateful<gpui::Div> {
    small_button_enabled(id, label, true, on_click)
}

/// [`small_button`] that dims and ignores clicks while `enabled` is false. It keeps its Tab stop,
/// so focus is still there once it works again.
pub fn small_button_enabled(
    id: impl Into<ElementId>,
    label: impl Into<SharedString>,
    enabled: bool,
    on_click: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static,
) -> Stateful<gpui::Div> {
    compact(id, label)
        .text_color(theme::text_secondary())
        .when(enabled, |s| {
            s.cursor_pointer()
                .hover(|s| s.bg(theme::hover()).text_color(theme::text()))
                .on_click(on_click)
        })
        .when(!enabled, |s| s.opacity(DISABLED_OPACITY))
}

/// Compact solid-accent button: the one primary action of a form.
pub fn small_primary_button(
    id: impl Into<ElementId>,
    label: impl Into<SharedString>,
    on_click: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static,
) -> Stateful<gpui::Div> {
    compact(id, label)
        .bg(theme::accent())
        .border_color(gpui::transparent_black())
        .text_color(theme::on_accent())
        .font_weight(gpui::FontWeight::SEMIBOLD)
        .shadow(theme::shadow_control())
        .cursor_pointer()
        .hover(|s| s.bg(theme::accent_hover()))
        .on_click(on_click)
}
