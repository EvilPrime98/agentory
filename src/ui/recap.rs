use gpui::{AnyElement, App, IntoElement, ParentElement, Styled, div, prelude::*, px};

use crate::i18n::{t, t_args};
use crate::model::single_line;
use crate::state::Stores;
use crate::state::focus::{Item, Waiting};
use crate::ui::icons::{Icon, icon};
use crate::ui::shell::inbox::kind_color;
use crate::ui::theme;

const MAX_PROMPT_CHARS: usize = 200;

fn waiting_on_you(item: &Item) -> String {
    if item.kind == Waiting::Permission {
        let prompt: String = single_line(&item.prompt)
            .chars()
            .take(MAX_PROMPT_CHARS)
            .collect();
        return t_args("focus.you.permission", &[("prompt", &prompt)]);
    }
    if let Some(summary) = &item.summary {
        return summary.you.clone();
    }
    match (item.kind, &item.question) {
        (_, Some(question)) => question.clone(),
        (Waiting::Question, None) => t("focus.you.question"),
        _ => t("focus.you.review"),
    }
}

fn line(label: String, text: String) -> gpui::Div {
    div()
        .flex()
        .gap(px(6.0))
        .child(
            div()
                .flex_none()
                .font_weight(gpui::FontWeight::SEMIBOLD)
                .text_color(theme::text_muted())
                .child(label),
        )
        .child(div().flex_1().min_w_0().child(text))
}

pub fn recap_card(stores: &Stores, claude_id: &str, cx: &App) -> Option<AnyElement> {
    if !stores.prefs.read(cx).prefs.ai_summaries {
        return None;
    }
    let item = stores.focus.read(cx).board.item(claude_id)?;
    let (goal, result) = match &item.summary {
        Some(s) => (s.goal.clone(), s.result.clone()),
        None => (item.goal.clone(), item.result.clone()),
    };
    let focus = stores.focus.clone();
    let id = item.claude_id.clone();
    Some(
        div()
            .flex()
            .flex_none()
            .items_start()
            .gap(px(10.0))
            .px(px(12.0))
            .py(px(8.0))
            .border_b_1()
            .border_l_2()
            .border_color(kind_color(item.kind))
            .bg(theme::bg_panel())
            .text_size(theme::TEXT_SM)
            .child(
                div()
                    .flex()
                    .flex_col()
                    .flex_1()
                    .min_w_0()
                    .gap(px(2.0))
                    .when(!goal.is_empty(), |s| {
                        s.child(line(t("focus.recap.goal"), goal))
                    })
                    .when(!result.is_empty(), |s| {
                        s.child(line(t("focus.recap.result"), result))
                    })
                    .child(line(t("focus.recap.you"), waiting_on_you(item))),
            )
            .child(
                div()
                    .id("recap-dismiss")
                    .flex_none()
                    .size(px(22.0))
                    .flex()
                    .items_center()
                    .justify_center()
                    .rounded(px(4.0))
                    .cursor_pointer()
                    .hover(|s| s.bg(theme::hover()))
                    .on_click(move |_, _, cx| focus.update(cx, |f, cx| f.dismiss(&id, cx)))
                    .child(icon(Icon::Close, px(12.0)).text_color(theme::text_muted())),
            )
            .into_any_element(),
    )
}
