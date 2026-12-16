use gpui::{
    AnyElement, Context, InteractiveElement, IntoElement, ParentElement, Render,
    StatefulInteractiveElement, Styled, Window, div, px,
};

use crate::i18n::{t, t_args};
use crate::speech::controller::{ORCHESTRATOR, Phase};
use crate::state::Stores;
use crate::state::orchestrator::{EntryKind, OrchestratorStore};
use crate::state::sessions;
use crate::ui::components::button::{ButtonVariant, button};
use crate::ui::components::scrollbar::Scrollbar;
use crate::ui::components::tooltip::tooltip;
use crate::ui::icons::{Icon, icon};
use crate::ui::theme;

const STRIP_W: f32 = 36.0;
const PANEL_W: f32 = 340.0;
const TERMINAL_W: f32 = 640.0;
const MAX_NOTICES: usize = 3;

pub struct OrchestratorPanel {
    stores: Stores,
    scrollbar: Scrollbar,
    seen: u64,
}

fn icon_button(
    id: &'static str,
    glyph: Icon,
    label: String,
    active: bool,
    on_click: impl Fn(&mut OrchestratorStore, &mut Context<OrchestratorStore>) + 'static,
    stores: &Stores,
) -> AnyElement {
    let store = stores.orchestrator.clone();
    div()
        .id(id)
        .flex()
        .flex_none()
        .items_center()
        .justify_center()
        .size(px(26.0))
        .rounded(px(4.0))
        .cursor_pointer()
        .hover(|s| s.bg(theme::hover()))
        .on_click(move |_, _, cx| store.update(cx, |s, cx| on_click(s, cx)))
        .tooltip(tooltip(label))
        .child(icon(glyph, px(15.0)).text_color(if active {
            theme::accent()
        } else {
            theme::text_secondary()
        }))
        .into_any_element()
}

impl OrchestratorPanel {
    pub fn new(stores: Stores, cx: &mut Context<Self>) -> Self {
        cx.observe(&stores.orchestrator, |_, _, cx| cx.notify())
            .detach();
        cx.observe(&stores.speech, |_, _, cx| cx.notify()).detach();
        Self {
            stores,
            scrollbar: Scrollbar::new(),
            seen: 0,
        }
    }

    fn status(&self, cx: &gpui::App) -> String {
        let speech = self.stores.speech.read(cx);
        let phase = if speech.session() == Some(ORCHESTRATOR) {
            speech.phase()
        } else {
            Phase::Idle
        };
        t(match phase {
            Phase::Loading => "speech.loading",
            Phase::Listening => "speech.listening",
            Phase::Speaking => "speech.speaking",
            Phase::Transcribing => "speech.transcribing",
            Phase::Sending => "speech.sending",
            Phase::Idle if self.stores.orchestrator.read(cx).working() => "orchestrator.working",
            Phase::Idle => "orchestrator.idle",
        })
    }

    fn header(&self, listening: bool, cx: &gpui::App) -> impl IntoElement {
        let expanded = self.stores.orchestrator.read(cx).expanded;
        div()
            .flex()
            .flex_none()
            .items_center()
            .gap(px(4.0))
            .px(px(10.0))
            .py(px(8.0))
            .border_b_1()
            .border_color(theme::border_subtle())
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .child(
                        div()
                            .text_size(px(13.0))
                            .font_weight(gpui::FontWeight::SEMIBOLD)
                            .child(t("orchestrator.title")),
                    )
                    .child(
                        div()
                            .text_size(px(11.0))
                            .text_color(theme::text_muted())
                            .child(self.status(cx)),
                    ),
            )
            .child(icon_button(
                "orch-mic",
                Icon::Mic,
                t("orchestrator.mic"),
                listening,
                |s, cx| s.toggle_mic(cx),
                &self.stores,
            ))
            .child(icon_button(
                "orch-terminal",
                Icon::Terminal,
                t("orchestrator.terminal"),
                expanded,
                |s, cx| s.toggle_terminal(cx),
                &self.stores,
            ))
            .child(icon_button(
                "orch-fresh",
                Icon::Refresh,
                t("orchestrator.fresh"),
                false,
                |s, cx| s.start_fresh(cx),
                &self.stores,
            ))
            .child(icon_button(
                "orch-collapse",
                Icon::Minus,
                t("orchestrator.collapse"),
                false,
                |s, cx| s.collapse(cx),
                &self.stores,
            ))
    }

    fn notices(&self, cx: &gpui::App) -> Vec<AnyElement> {
        let store = self.stores.orchestrator.read(cx);
        let projects = self.stores.projects.read(cx);
        store
            .notices
            .iter()
            .take(MAX_NOTICES)
            .enumerate()
            .map(|(ix, n)| {
                let project = projects.get(&n.project_id).map_or("", |p| p.display_name());
                let text = t_args(
                    "orchestrator.notice",
                    &[
                        ("session", &n.session_name),
                        ("state", &t(n.kind.label_key())),
                        ("project", project),
                    ],
                );
                let (claude_id, cwd, project_id) =
                    (n.claude_id.clone(), n.cwd.clone(), n.project_id.clone());
                let store = self.stores.orchestrator.clone();
                div()
                    .id(("orch-notice", ix))
                    .flex_none()
                    .px(px(10.0))
                    .py(px(5.0))
                    .border_b_1()
                    .border_color(theme::border_subtle())
                    .text_size(px(12.0))
                    .text_color(theme::warning())
                    .cursor_pointer()
                    .hover(|s| s.bg(theme::hover()))
                    .on_click(move |_, window, cx| {
                        let cwd = cwd.clone();
                        if sessions::open_conversation(&claude_id, cwd, &project_id, cx) {
                            store.update(cx, |s, cx| {
                                s.dismiss(&claude_id);
                                cx.emit(crate::state::orchestrator::Show(
                                    crate::route::Route::Sessions,
                                ));
                                cx.notify();
                            });
                        }
                        window.refresh();
                    })
                    .child(text)
                    .into_any_element()
            })
            .collect()
    }

    fn entries(&self, cx: &gpui::App) -> Vec<AnyElement> {
        self.stores
            .orchestrator
            .read(cx)
            .log
            .iter()
            .map(|e| {
                let row = div().flex_none().min_w_0().text_size(px(12.5));
                match e.kind {
                    EntryKind::Heard => row
                        .ml(px(32.0))
                        .px(px(8.0))
                        .py(px(5.0))
                        .rounded(px(6.0))
                        .bg(theme::hover_soft()),
                    EntryKind::Reply => row,
                    EntryKind::Action => {
                        row.text_size(px(11.5)).text_color(theme::text_secondary())
                    }
                    EntryKind::Problem => row.text_color(theme::warning()),
                }
                .child(e.text.clone())
                .into_any_element()
            })
            .collect()
    }

    fn pending(&self, cx: &gpui::App) -> Option<AnyElement> {
        let pending = self.stores.orchestrator.read(cx).pending.as_ref()?;
        let (yes, no) = (
            self.stores.orchestrator.clone(),
            self.stores.orchestrator.clone(),
        );
        Some(
            div()
                .flex()
                .flex_col()
                .flex_none()
                .gap(px(8.0))
                .m(px(8.0))
                .p(px(10.0))
                .rounded(px(8.0))
                .border_1()
                .border_color(theme::warning())
                .child(
                    div()
                        .text_size(px(13.0))
                        .font_weight(gpui::FontWeight::SEMIBOLD)
                        .child(pending.title.clone()),
                )
                .child(
                    div()
                        .id("orch-pending-detail")
                        .max_h(px(180.0))
                        .overflow_y_scroll()
                        .text_size(px(11.5))
                        .text_color(theme::text_secondary())
                        .child(pending.detail.clone()),
                )
                .child(
                    div()
                        .flex()
                        .gap(px(8.0))
                        .child(button(
                            "orch-yes",
                            t("common.confirm"),
                            ButtonVariant::Classic,
                            move |_, _, cx| yes.update(cx, |s, cx| s.answer(true, cx)),
                        ))
                        .child(button(
                            "orch-no",
                            t("common.cancel"),
                            ButtonVariant::Secondary,
                            move |_, _, cx| no.update(cx, |s, cx| s.answer(false, cx)),
                        )),
                )
                .child(
                    div()
                        .text_size(px(11.0))
                        .text_color(theme::text_muted())
                        .child(t("orchestrator.say")),
                )
                .into_any_element(),
        )
    }
}

impl Render for OrchestratorPanel {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let store = self.stores.orchestrator.read(cx);
        let (open, expanded, revision) = (store.open, store.expanded, store.revision);
        let terminal = store.terminal();
        let listening = self.stores.speech.read(cx).is_listening_on(ORCHESTRATOR);
        let frame = div()
            .flex()
            .flex_col()
            .flex_none()
            .min_h_0()
            .border_l_1()
            .border_color(theme::border_subtle())
            .bg(theme::bg_sidebar());

        if !open {
            let attention = !store.notices.is_empty();
            return frame
                .w(px(STRIP_W))
                .items_center()
                .pt(px(8.0))
                .child(icon_button(
                    "orch-open",
                    Icon::Mic,
                    t("orchestrator.title"),
                    listening || attention,
                    |s, cx| s.open_panel(cx),
                    &self.stores,
                ));
        }

        if self.seen != revision {
            self.seen = revision;
            self.scrollbar.handle().scroll_to_bottom();
        }
        let body = match terminal.filter(|_| expanded) {
            Some(terminal) => div().flex_1().min_h_0().child(terminal).into_any_element(),
            None => {
                let empty = store.log.is_empty().then(|| {
                    div()
                        .text_size(px(12.0))
                        .text_color(theme::text_muted())
                        .child(t("orchestrator.empty"))
                });
                self.scrollbar
                    .overlay(
                        div()
                            .id("orch-log")
                            .overflow_y_scroll()
                            .flex()
                            .flex_col()
                            .gap(px(8.0))
                            .p(px(10.0))
                            .children(empty)
                            .children(self.entries(cx)),
                    )
                    .into_any_element()
            }
        };
        frame
            .w(px(if expanded { TERMINAL_W } else { PANEL_W }))
            .child(self.header(listening, cx))
            .children(self.notices(cx))
            .child(div().flex().flex_col().flex_1().min_h_0().child(body))
            .children(self.pending(cx))
    }
}
