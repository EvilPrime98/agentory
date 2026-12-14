use gpui::{
    AnyElement, Context, EventEmitter, IntoElement, ParentElement, Render, SharedString, Styled,
    Window, div, prelude::*, px,
};

use crate::backend::transcripts::age;
use crate::i18n::{t, t_args};
use crate::route::{Navigate, Route};
use crate::state::Stores;
use crate::state::focus::{Idea, Item, Waiting, now_ms};
use crate::state::sessions;
use crate::ui::components::focus::tabbable;
use crate::ui::components::tooltip::tooltip;
use crate::ui::icons::{Icon, icon};
use crate::ui::theme;

const WAITING_MAX_H: f32 = 200.0;
const PARKED_MAX_H: f32 = 150.0;

pub struct Inbox {
    stores: Stores,
    parked_open: bool,
}

impl EventEmitter<Navigate> for Inbox {}

fn short_age(since_ms: i64) -> String {
    let (unit, n) = age(since_ms, now_ms());
    t_args(&format!("focus.age.{unit}"), &[("n", &n.to_string())])
}

pub fn kind_color(kind: Waiting) -> gpui::Rgba {
    match kind {
        Waiting::Finished => theme::success(),
        Waiting::Permission | Waiting::Question => theme::warning(),
    }
}

fn icon_button(
    id: impl Into<SharedString>,
    glyph: Icon,
    hint: String,
) -> gpui::Stateful<gpui::Div> {
    tabbable(div().id(id.into()))
        .flex_none()
        .size(px(20.0))
        .flex()
        .items_center()
        .justify_center()
        .rounded(px(4.0))
        .cursor_pointer()
        .hover(|s| s.bg(theme::hover()))
        .tooltip(tooltip(hint))
        .child(icon(glyph, px(12.0)).text_color(theme::text_muted()))
}

fn heading(label: String) -> gpui::Div {
    div()
        .text_size(px(11.0))
        .font_weight(gpui::FontWeight::BOLD)
        .text_color(theme::text_muted())
        .child(label)
}

impl Inbox {
    pub fn new(stores: Stores, cx: &mut Context<Self>) -> Self {
        cx.observe(&stores.focus, |_, _, cx| cx.notify()).detach();
        cx.observe(&stores.projects, |_, _, cx| cx.notify())
            .detach();
        cx.observe(&stores.sessions, |_, _, cx| cx.notify())
            .detach();
        Self {
            stores,
            parked_open: false,
        }
    }

    fn project_name(&self, project_id: &str, cx: &gpui::App) -> Option<String> {
        self.stores
            .projects
            .read(cx)
            .get(project_id)
            .map(|p| p.display_name().to_string())
    }

    fn waiting_row(&self, item: &Item, cx: &mut Context<Self>) -> AnyElement {
        let session = if item.goal.is_empty() {
            self.stores
                .sessions
                .read(cx)
                .find_conversation(&item.claude_id)
                .map_or_else(|| item.session_name.clone(), |s| s.name.clone())
        } else {
            item.goal.clone()
        };
        let title = match self.project_name(&item.project_id, cx) {
            Some(project) => format!("{project} · {session}"),
            None => session,
        };
        let detail = format!(
            "{} · {}",
            t(item.kind.label_key()),
            short_age(item.since_ms)
        );
        let (claude_id, cwd, project_id) = (
            item.claude_id.clone(),
            item.cwd.clone(),
            item.project_id.clone(),
        );
        let dismiss_id = item.claude_id.clone();
        div()
            .flex()
            .items_center()
            .gap(px(4.0))
            .px(px(6.0))
            .rounded(px(6.0))
            .hover(|s| s.bg(theme::hover()))
            .child(
                tabbable(div().id(SharedString::from(format!("waiting-{claude_id}"))))
                    .rounded(px(4.0))
                    .flex()
                    .flex_1()
                    .min_w_0()
                    .items_center()
                    .gap(px(8.0))
                    .py(px(3.0))
                    .cursor_pointer()
                    .on_click(cx.listener(move |_, _, _, cx| {
                        if sessions::open_conversation(&claude_id, cwd.clone(), &project_id, cx) {
                            cx.emit(Navigate(Route::Sessions));
                        }
                    }))
                    .child(
                        div()
                            .flex_none()
                            .size(px(8.0))
                            .rounded_full()
                            .bg(kind_color(item.kind)),
                    )
                    .child(
                        div()
                            .flex()
                            .flex_col()
                            .flex_1()
                            .min_w_0()
                            .child(div().truncate().text_size(px(12.5)).child(title))
                            .child(
                                div()
                                    .truncate()
                                    .text_size(px(11.0))
                                    .text_color(theme::text_muted())
                                    .child(detail),
                            ),
                    ),
            )
            .child(
                icon_button(
                    format!("dismiss-{dismiss_id}"),
                    Icon::Close,
                    t("focus.dismiss"),
                )
                .on_click(cx.listener(move |this, _, _, cx| {
                    this.stores
                        .focus
                        .update(cx, |f, cx| f.dismiss(&dismiss_id, cx));
                })),
            )
            .into_any_element()
    }

    fn idea_row(&self, idea: &Idea, cx: &mut Context<Self>) -> AnyElement {
        let project = self.project_name(&idea.project_id, cx);
        let delete_id = idea.id.clone();
        let (text, project_id) = (idea.text.clone(), idea.project_id.clone());
        div()
            .flex()
            .items_center()
            .gap(px(2.0))
            .px(px(6.0))
            .rounded(px(6.0))
            .hover(|s| s.bg(theme::hover()))
            .child(
                div()
                    .id(SharedString::from(format!("idea-{}", idea.id)))
                    .flex()
                    .flex_col()
                    .flex_1()
                    .min_w_0()
                    .py(px(3.0))
                    .tooltip(tooltip(idea.text.clone()))
                    .child(
                        div()
                            .truncate()
                            .text_size(px(12.5))
                            .child(idea.text.clone()),
                    )
                    .children(project.map(|name| {
                        div()
                            .truncate()
                            .text_size(px(11.0))
                            .text_color(theme::text_muted())
                            .child(name)
                    })),
            )
            .child(
                icon_button(
                    format!("start-idea-{}", idea.id),
                    Icon::Play,
                    t("focus.start_idea"),
                )
                .on_click(cx.listener(move |_, _, _, cx| {
                    cx.emit(Navigate(Route::Sessions));
                    sessions::begin_new_input(&project_id, Some(text.clone()), cx);
                })),
            )
            .child(
                icon_button(
                    format!("delete-idea-{delete_id}"),
                    Icon::Trash,
                    t("common.delete"),
                )
                .on_click(cx.listener(move |this, _, _, cx| {
                    this.stores
                        .focus
                        .update(cx, |f, cx| f.delete_idea(&delete_id, cx));
                })),
            )
            .into_any_element()
    }
}

impl Render for Inbox {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let focus = self.stores.focus.read(cx);
        let waiting = focus.board.waiting.clone();
        let parked = focus.board.parked.clone();
        if waiting.is_empty() && parked.is_empty() {
            return div();
        }
        let rows: Vec<AnyElement> = waiting.iter().map(|i| self.waiting_row(i, cx)).collect();
        let open = self.parked_open;
        let ideas: Vec<AnyElement> = if open {
            parked.iter().map(|i| self.idea_row(i, cx)).collect()
        } else {
            Vec::new()
        };

        div()
            .flex()
            .flex_col()
            .flex_none()
            .px(px(8.0))
            .py(px(6.0))
            .border_b_1()
            .border_color(theme::border_subtle())
            .when(!waiting.is_empty(), |s| {
                s.child(
                    heading(t_args(
                        "focus.waiting",
                        &[("n", &waiting.len().to_string())],
                    ))
                    .px(px(6.0))
                    .py(px(4.0)),
                )
                .child(
                    div()
                        .id("waiting-list")
                        .max_h(px(WAITING_MAX_H))
                        .overflow_y_scroll()
                        .children(rows),
                )
            })
            .when(!parked.is_empty(), |s| {
                s.child(
                    tabbable(div().id("parked-toggle"))
                        .flex()
                        .items_center()
                        .gap(px(4.0))
                        .px(px(6.0))
                        .py(px(4.0))
                        .rounded(px(6.0))
                        .cursor_pointer()
                        .hover(|s| s.bg(theme::hover()))
                        .on_click(cx.listener(|this, _, _, cx| {
                            this.parked_open = !this.parked_open;
                            cx.notify();
                        }))
                        .child(
                            icon(
                                if open {
                                    Icon::ChevronDown
                                } else {
                                    Icon::ChevronRight
                                },
                                px(11.0),
                            )
                            .text_color(theme::text_muted()),
                        )
                        .child(heading(t_args(
                            "focus.parked",
                            &[("n", &parked.len().to_string())],
                        ))),
                )
                .when(open, |s| {
                    s.child(
                        div()
                            .id("parked-list")
                            .max_h(px(PARKED_MAX_H))
                            .overflow_y_scroll()
                            .children(ideas),
                    )
                })
            })
    }
}
