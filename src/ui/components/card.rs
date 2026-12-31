use gpui::{AnyElement, Div, IntoElement, ParentElement, Styled, div, prelude::FluentBuilder, px};

use crate::ui::theme;

/// Narrowest a card gets before the row wraps and the cards stack.
const CARD_MIN_W: f32 = 340.0;

pub fn heading(title: &str, count: Option<usize>) -> Div {
    div()
        .flex()
        .items_center()
        .gap(px(6.0))
        .child(
            div()
                .text_size(theme::TEXT_MD)
                .font_weight(gpui::FontWeight::SEMIBOLD)
                .child(title.to_string()),
        )
        .when_some(count, |s, n| {
            s.child(
                div()
                    .px(px(6.0))
                    .rounded(px(8.0))
                    .bg(theme::hover())
                    .text_size(theme::TEXT_XS)
                    .text_color(theme::text_muted())
                    .child(n.to_string()),
            )
        })
}

/// Bordered section: header (title, optional count badge, optional right-side action) then body.
pub fn card(
    title: &str,
    count: Option<usize>,
    action: Option<AnyElement>,
    body: Vec<AnyElement>,
) -> impl IntoElement {
    div()
        .flex()
        .flex_col()
        .flex_1()
        .min_w(px(CARD_MIN_W))
        .p(px(10.0))
        .gap(px(6.0))
        .rounded(px(6.0))
        .border_1()
        .border_color(theme::border_subtle())
        .bg(theme::bg_panel())
        .shadow(theme::shadow_raised())
        .child(
            div()
                .flex()
                .items_center()
                .justify_between()
                .gap(px(8.0))
                .child(heading(title, count))
                .when_some(action, |s, a| s.child(a)),
        )
        .children(body)
}

/// Panel around a list that grows with its rows and scrolls with the page.
pub fn framed_list(rows: Vec<AnyElement>) -> Div {
    div()
        .flex()
        .flex_col()
        .p(px(12.0))
        .rounded(px(10.0))
        .bg(theme::bg_panel())
        .shadow(theme::shadow_raised())
        .border_1()
        .border_color(theme::border_subtle())
        .children(rows)
}

/// Hairline between list rows: every row but the first gets a top border.
pub fn row_base(index: usize) -> Div {
    div()
        .flex()
        .items_center()
        .gap(px(8.0))
        .py(px(5.0))
        .when(index > 0, |s| {
            s.border_t_1().border_color(theme::border_subtle())
        })
}
