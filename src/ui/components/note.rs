//! One-line notes that stand in for content: nothing here, still loading, or it failed. They carry
//! no margin; the parent's gap spaces them.

use gpui::{Div, IntoElement, ParentElement, SharedString, Styled, div};

use crate::ui::components::spinner::spinner_line;
use crate::ui::theme;

fn note() -> Div {
    div().text_size(theme::TEXT_SM)
}

pub fn muted_note(text: SharedString) -> impl IntoElement {
    note().text_color(theme::text_muted()).child(text)
}

pub fn error_note(text: SharedString) -> impl IntoElement {
    note().text_color(theme::error()).child(text)
}

pub fn loading_note(id: &'static str, text: impl Into<SharedString>) -> impl IntoElement {
    spinner_line(id, text)
        .text_size(theme::TEXT_SM)
        .text_color(theme::text_muted())
}
