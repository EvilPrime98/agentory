use std::time::Duration;

use gpui::{
    Animation, AnimationExt as _, AnyElement, BoxShadow, Context, Div, InteractiveElement,
    IntoElement, ParentElement, Render, Rgba, StatefulInteractiveElement, Styled, Window, div,
    point, px, relative,
};

use crate::i18n::{t, t_args};
use crate::shortcuts;
use crate::speech::controller::{ORCHESTRATOR, Phase};
use crate::state::Stores;
use crate::state::orchestrator::{EntryKind, OrchestratorStore};
use crate::state::sessions;
use crate::ui::components::button::{ButtonVariant, button};
use crate::ui::components::scrollbar::Scrollbar;
use crate::ui::components::spinner::spinner;
use crate::ui::components::tooltip::tooltip;
use crate::ui::icons::{Icon, icon};
use crate::ui::pages::settings::pretty_combo;
use crate::ui::theme;

const PANEL_W: f32 = 360.0;
const TERMINAL_W: f32 = 640.0;
const INSET: f32 = 12.0;
const ORB: f32 = 52.0;
const HALO: f32 = 6.0;
const MAX_NOTICES: usize = 3;
const ENTER: Duration = Duration::from_millis(180);
const PULSE: Duration = Duration::from_millis(1100);

pub struct OrchestratorPanel {
    stores: Stores,
    scrollbar: Scrollbar,
    seen: u64,
}

fn tint(color: Rgba, alpha: f32) -> Rgba {
    Rgba { alpha, ..color }
}

fn glass(surface: Div) -> Div {
    let shadow = |color: Rgba, y: f32, blur: f32, inset: bool| BoxShadow {
        color: gpui::rgb_to_hsla(color),
        offset: point(px(0.0), px(y)),
        blur_radius: px(blur),
        spread_radius: px(0.0),
        inset,
    };
    surface
        .occlude()
        .backdrop_blur(theme::glass_blur())
        .bg(theme::glass())
        .border_1()
        .border_color(theme::glass_edge())
        .shadow(vec![
            shadow(theme::glass_shadow(), 16.0, 48.0, false),
            shadow(theme::glass_highlight(), 1.0, 0.0, true),
        ])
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
        .size(px(28.0))
        .rounded(px(8.0))
        .cursor_pointer()
        .hover(|s| s.bg(theme::hover()))
        .active(|s| s.bg(theme::pressed()))
        .on_click(move |_, _, cx| store.update(cx, |s, cx| on_click(s, cx)))
        .tooltip(tooltip(label))
        .child(icon(glyph, px(15.0)).text_color(if active {
            theme::accent()
        } else {
            theme::text_muted()
        }))
        .into_any_element()
}

fn orb(
    id: &'static str,
    label: String,
    live: bool,
    speaking: bool,
    lit: bool,
    on_click: impl Fn(&mut OrchestratorStore, &mut Context<OrchestratorStore>) + 'static,
    stores: &Stores,
) -> Div {
    let store = stores.orchestrator.clone();
    let halo = live.then(|| {
        let ring = div()
            .absolute()
            .top(px(-HALO))
            .left(px(-HALO))
            .size(px(ORB + 2.0 * HALO))
            .rounded_full()
            .bg(theme::accent_soft());
        if speaking {
            ring.with_animation(
                "orch-halo",
                Animation::new(PULSE)
                    .repeat()
                    .with_easing(gpui::pulsating_between(0.3, 1.0)),
                |ring, alpha| ring.opacity(alpha),
            )
            .into_any_element()
        } else {
            ring.into_any_element()
        }
    });
    div()
        .relative()
        .flex_none()
        .size(px(ORB))
        .children(halo)
        .child(
            div()
                .id(id)
                .flex()
                .items_center()
                .justify_center()
                .size(px(ORB))
                .rounded_full()
                .border_1()
                .border_color(if live || lit {
                    theme::accent()
                } else {
                    theme::glass_edge()
                })
                .bg(if live {
                    theme::accent()
                } else {
                    theme::accent_wash()
                })
                .cursor_pointer()
                .hover(|s| s.border_color(theme::accent()))
                .active(|s| s.opacity(0.8))
                .on_click(move |_, _, cx| store.update(cx, |s, cx| on_click(s, cx)))
                .tooltip(tooltip(label))
                .child(icon(Icon::Mic, px(20.0)).text_color(if live {
                    theme::on_accent()
                } else {
                    theme::accent()
                })),
        )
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

    fn phase(&self, cx: &gpui::App) -> Phase {
        let speech = self.stores.speech.read(cx);
        if speech.session() == Some(ORCHESTRATOR) {
            speech.phase()
        } else {
            Phase::Idle
        }
    }

    fn hotkey(&self, cx: &gpui::App) -> String {
        let prefs = &self.stores.prefs.read(cx).prefs;
        shortcuts::action("shortcut-orchestrator")
            .map_or_else(String::new, |a| pretty_combo(&prefs.effective_shortcut(a)))
    }

    fn header(&self, cx: &gpui::App) -> impl IntoElement {
        let expanded = self.stores.orchestrator.read(cx).expanded;
        div()
            .flex()
            .flex_none()
            .items_center()
            .gap(px(2.0))
            .pl(px(16.0))
            .pr(px(8.0))
            .py(px(8.0))
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .text_size(px(13.0))
                    .font_weight(gpui::FontWeight::SEMIBOLD)
                    .child(t("orchestrator.title")),
            )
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

    fn dock(&self, listening: bool, cx: &gpui::App) -> impl IntoElement {
        let phase = self.phase(cx);
        let working = self.stores.orchestrator.read(cx).working();
        let status = t(match phase {
            Phase::Loading => "speech.loading",
            Phase::Listening => "speech.listening",
            Phase::Speaking => "speech.speaking",
            Phase::Transcribing => "speech.transcribing",
            Phase::Sending => "speech.sending",
            Phase::Idle if working => "orchestrator.working",
            Phase::Idle => "orchestrator.idle",
        });
        let busy = match phase {
            Phase::Loading | Phase::Transcribing | Phase::Sending => true,
            Phase::Idle => working,
            Phase::Listening | Phase::Speaking => false,
        };
        div()
            .flex()
            .flex_none()
            .items_center()
            .gap(px(16.0))
            .px(px(16.0))
            .py(px(14.0))
            .border_t_1()
            .border_color(theme::border_subtle())
            .child(orb(
                "orch-mic",
                format!("{} ({})", t("orchestrator.mic"), self.hotkey(cx)),
                listening,
                phase == Phase::Speaking,
                false,
                |s, cx| s.toggle_mic(cx),
                &self.stores,
            ))
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap(px(8.0))
                            .text_size(px(12.5))
                            .child(status)
                            .children(busy.then(|| spinner("orch-busy"))),
                    )
                    .child(
                        div()
                            .text_size(px(11.0))
                            .text_color(theme::text_muted())
                            .child(self.hotkey(cx)),
                    ),
            )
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
                    .flex()
                    .flex_none()
                    .items_center()
                    .gap(px(8.0))
                    .mx(px(8.0))
                    .mb(px(4.0))
                    .px(px(10.0))
                    .py(px(7.0))
                    .rounded(px(10.0))
                    .bg(tint(theme::warning(), 0.10))
                    .text_size(px(12.0))
                    .text_color(theme::warning())
                    .cursor_pointer()
                    .hover(|s| s.bg(tint(theme::warning(), 0.18)))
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
                    .child(div().flex_1().min_w_0().child(text))
                    .child(icon(Icon::ChevronRight, px(12.0)).text_color(theme::warning()))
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
                let row = div()
                    .flex_none()
                    .min_w_0()
                    .text_size(px(12.5))
                    .line_height(relative(1.5));
                match e.kind {
                    EntryKind::Heard => row
                        .ml(px(40.0))
                        .px(px(12.0))
                        .py(px(8.0))
                        .rounded(px(14.0))
                        .rounded_br(px(4.0))
                        .bg(theme::accent_wash()),
                    EntryKind::Reply => row.mr(px(16.0)),
                    EntryKind::Action => row
                        .pl(px(10.0))
                        .border_l_2()
                        .border_color(theme::accent_soft())
                        .text_size(px(11.5))
                        .text_color(theme::text_muted()),
                    EntryKind::Problem => row
                        .px(px(12.0))
                        .py(px(8.0))
                        .rounded(px(10.0))
                        .bg(tint(theme::warning(), 0.10))
                        .text_color(theme::warning()),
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
                .mx(px(8.0))
                .mb(px(8.0))
                .p(px(12.0))
                .rounded(px(12.0))
                .border_1()
                .border_color(tint(theme::warning(), 0.55))
                .bg(tint(theme::warning(), 0.08))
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

        // Both states float over the page, so opening the panel never reflows it.
        if !open {
            let attention = !store.notices.is_empty();
            return glass(div())
                .absolute()
                .right(px(INSET + 4.0))
                .bottom(px(INSET + 4.0))
                .p(px(HALO))
                .rounded_full()
                .child(orb(
                    "orch-open",
                    format!("{} ({})", t("orchestrator.title"), self.hotkey(cx)),
                    listening,
                    self.phase(cx) == Phase::Speaking,
                    attention,
                    |s, cx| s.open_panel(cx),
                    &self.stores,
                ))
                .into_any_element();
        }

        if self.seen != revision {
            self.seen = revision;
            self.scrollbar.handle().scroll_to_bottom();
        }
        let body = match terminal.filter(|_| expanded) {
            // The terminal stays opaque: small text over a blur is hard to read.
            Some(terminal) => div()
                .flex_1()
                .min_h_0()
                .flex()
                .flex_col()
                .mx(px(8.0))
                .mb(px(8.0))
                .p(px(6.0))
                .rounded(px(12.0))
                .bg(theme::bg_terminal())
                .child(div().flex_1().min_h_0().child(terminal))
                .into_any_element(),
            None if store.log.is_empty() => div()
                .flex_1()
                .min_h_0()
                .flex()
                .items_center()
                .justify_center()
                .px(px(40.0))
                .text_center()
                .text_size(px(12.5))
                .line_height(relative(1.6))
                .text_color(theme::text_muted())
                .child(div().w_full().child(t("orchestrator.empty")))
                .into_any_element(),
            None => self
                .scrollbar
                .overlay(
                    div()
                        .id("orch-log")
                        .overflow_y_scroll()
                        .flex()
                        .flex_col()
                        .gap(px(12.0))
                        .px(px(16.0))
                        .py(px(8.0))
                        .children(self.entries(cx)),
                )
                .into_any_element(),
        };
        glass(div())
            .absolute()
            .top(px(INSET))
            .bottom(px(INSET))
            .right(px(INSET))
            .w(px(if expanded { TERMINAL_W } else { PANEL_W }))
            .max_w(relative(0.94))
            .flex()
            .flex_col()
            .rounded(px(18.0))
            .child(self.header(cx))
            .children(self.notices(cx))
            .child(div().flex().flex_col().flex_1().min_h_0().child(body))
            .children(self.pending(cx))
            .child(self.dock(listening, cx))
            .with_animation(
                "orch-enter",
                Animation::new(ENTER).with_easing(gpui::ease_out_quint()),
                |panel, t| panel.right(px(INSET - 16.0 * (1.0 - t))).opacity(t),
            )
            .into_any_element()
    }
}
