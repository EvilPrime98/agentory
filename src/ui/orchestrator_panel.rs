use std::time::Duration;

use gpui::prelude::FluentBuilder as _;
use gpui::{
    Animation, AnimationExt as _, AnyElement, App, BoxShadow, ClickEvent, Context, Div, FontWeight,
    InteractiveElement, IntoElement, ParentElement, Render, ScrollHandle,
    StatefulInteractiveElement, Styled, Transformation, Window, div, percentage, point, px,
    relative,
};

use crate::i18n::{t, t_args};
use crate::shortcuts;
use crate::speech::controller::{ORCHESTRATOR, Phase};
use crate::state::Stores;
use crate::state::orchestrator::{Entry, EntryKind, OrchestratorStore, View, latest_exchange};
use crate::state::sessions;
use crate::ui::components::button::{ButtonVariant, button};
use crate::ui::components::scrollbar::Scrollbar;
use crate::ui::components::tooltip::tooltip;
use crate::ui::icons::{Icon, icon};
use crate::ui::pages::settings::pretty_combo;
use crate::ui::theme;

const CARD_W: f32 = 380.0;
const TERMINAL_W: f32 = 640.0;
const COMPACT_H: f32 = 520.0;
const HISTORY_H: f32 = 640.0;
const TERMINAL_H: f32 = 720.0;
const INSET: f32 = 12.0;
/// Mic size, the area its rings fill, and whether it draws its own border (the closed button's
/// circular card already does).
const MIC: (f32, f32, bool) = (60.0, 88.0, true);
const CLOSED_MIC: (f32, f32, bool) = (52.0, 66.0, false);
const MAX_NOTICES: usize = 3;
const TEXT_SM: f32 = 12.0;
const TEXT_MD: f32 = 13.0;
const TEXT_LG: f32 = 15.0;
const ENTER: Duration = Duration::from_millis(180);
const RIPPLE: Duration = Duration::from_millis(1600);
const TURN: Duration = Duration::from_millis(900);

pub struct OrchestratorPanel {
    stores: Stores,
    scrollbar: Scrollbar,
    exchange: ScrollHandle,
    seen: (u64, View),
    /// "Start fresh" clears the conversation, so its first click only arms it.
    fresh_armed: bool,
}

fn tint(color: gpui::Rgba, alpha: f32) -> gpui::Rgba {
    gpui::Rgba {
        alpha: color.alpha * alpha,
        ..color
    }
}

fn shadow(color: gpui::Rgba, y: f32, blur: f32) -> BoxShadow {
    BoxShadow {
        color: gpui::rgb_to_hsla(color),
        offset: point(px(0.0), px(y)),
        blur_radius: px(blur),
        spread_radius: px(0.0),
        inset: false,
    }
}

/// Shared card chrome: a hairline border and two layered shadows, a tight contact one under a
/// soft ambient one. While the mic is live the border takes the accent; the mic itself carries
/// the rest of the signal, so the card adds no glow.
fn surface(base: Div, live: bool) -> Div {
    let shadows = vec![
        shadow(tint(theme::float_shadow(), 0.7), 12.0, 36.0),
        shadow(tint(theme::float_shadow(), 0.5), 1.0, 3.0),
    ];
    base.occlude()
        .bg(theme::bg_chrome())
        .border_1()
        .border_color(if live {
            tint(theme::accent(), 0.45)
        } else {
            theme::border_subtle()
        })
        .shadow(shadows)
}

fn hairline() -> Div {
    div()
        .flex_none()
        .mx(px(16.0))
        .h(px(1.0))
        .bg(theme::border_subtle())
}

#[derive(Clone, Copy, PartialEq)]
enum Tone {
    Idle,
    Active,
    Warn,
}

fn icon_button(
    id: &'static str,
    glyph: Icon,
    label: String,
    tone: Tone,
    on_click: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static,
) -> AnyElement {
    let color = match tone {
        Tone::Idle => theme::text_muted(),
        Tone::Active => theme::accent(),
        Tone::Warn => theme::warning(),
    };
    div()
        .id(id)
        .flex()
        .flex_none()
        .items_center()
        .justify_center()
        .size(px(32.0))
        .rounded(px(8.0))
        .border_1()
        .border_color(gpui::transparent_black())
        .cursor_pointer()
        .focusable()
        .tab_stop(true)
        .when(tone == Tone::Active, |s| s.bg(tint(theme::accent(), 0.14)))
        .when(tone == Tone::Warn, |s| s.bg(tint(theme::warning(), 0.14)))
        .hover(|s| s.bg(theme::hover()))
        .active(|s| s.bg(theme::pressed()))
        .focus_visible(|s| s.border_color(theme::text()))
        .on_click(on_click)
        .tooltip(tooltip(label))
        .child(icon(glyph, px(15.0)).text_color(color))
        .into_any_element()
}

fn store_button(
    id: &'static str,
    glyph: Icon,
    label: String,
    tone: Tone,
    on_click: impl Fn(&mut OrchestratorStore, &mut Context<OrchestratorStore>) + 'static,
    stores: &Stores,
) -> AnyElement {
    let store = stores.orchestrator.clone();
    icon_button(id, glyph, label, tone, move |_, _, cx| {
        store.update(cx, |s, cx| on_click(s, cx));
    })
}

fn circle(area: f32, size: f32) -> Div {
    let offset = px((area - size) / 2.0);
    div()
        .absolute()
        .top(offset)
        .left(offset)
        .size(px(size))
        .rounded_full()
}

fn ring(area: f32, size: f32) -> Div {
    circle(area, size).border_1().border_color(theme::accent())
}

/// Idle: one still ring. Speaking: three fixed rings whose opacity pulses outward in turn, so
/// the ripple never changes a size or a position and costs no layout.
fn rings(mic: f32, area: f32, speaking: bool) -> Vec<AnyElement> {
    let inner = mic + 8.0;
    if !speaking {
        return vec![ring(area, inner).opacity(0.5).into_any_element()];
    }
    let steps = [
        ("orch-ring-a", 0.0),
        ("orch-ring-b", 1.0),
        ("orch-ring-c", 2.0),
    ];
    steps
        .into_iter()
        .map(|(id, step)| {
            let size = inner + (area - inner) * step / 2.0;
            ring(area, size)
                .opacity(0.0)
                .with_animation(id, Animation::new(RIPPLE).repeat(), move |ring, t| {
                    let phase = (t - step / 3.0).rem_euclid(1.0);
                    ring.opacity(0.8 * (1.0 - phase).powi(2))
                })
                .into_any_element()
        })
        .collect()
}

fn warning_icon() -> Div {
    // As tall as one line of text, so the icon sits level with the first one.
    div()
        .flex()
        .flex_none()
        .items_center()
        .h(px(18.0))
        .child(icon(Icon::Warning, px(13.0)).text_color(theme::warning()))
}

fn empty_state() -> AnyElement {
    div()
        .flex_none()
        .px(px(32.0))
        .py(px(12.0))
        .text_center()
        .text_size(px(TEXT_MD))
        .line_height(relative(1.6))
        .text_color(theme::text_muted())
        .child(t("orchestrator.empty"))
        .into_any_element()
}

fn entry_row(entry: &Entry) -> Div {
    let row = div()
        .flex()
        .flex_none()
        .gap(px(8.0))
        .min_w_0()
        .text_size(px(TEXT_SM))
        .line_height(relative(1.5));
    let text = div().flex_1().min_w_0().child(entry.text.clone());
    match entry.kind {
        // What the user said is what they must check against what was heard.
        EntryKind::Heard => row
            .text_size(px(TEXT_MD))
            .text_color(theme::text_secondary())
            .child(text),
        EntryKind::Action => row
            .text_color(theme::text_muted())
            .child(
                div()
                    .flex()
                    .flex_none()
                    .items_center()
                    .h(px(18.0))
                    .child(icon(Icon::ChevronRight, px(12.0)).text_color(theme::text_muted())),
            )
            .child(text),
        EntryKind::Reply => row
            .py(px(4.0))
            .text_size(px(TEXT_LG))
            .line_height(relative(1.45))
            .text_color(theme::text())
            .child(text),
        EntryKind::Problem => row
            .px(px(8.0))
            .py(px(4.0))
            .rounded(px(8.0))
            .bg(tint(theme::warning(), 0.12))
            .text_color(theme::warning())
            .child(warning_icon())
            .child(text),
    }
}

impl OrchestratorPanel {
    pub fn new(stores: Stores, cx: &mut Context<Self>) -> Self {
        cx.observe(&stores.orchestrator, |_, _, cx| cx.notify())
            .detach();
        cx.observe(&stores.speech, |_, _, cx| cx.notify()).detach();
        Self {
            stores,
            scrollbar: Scrollbar::new(),
            exchange: ScrollHandle::new(),
            seen: (0, View::Latest),
            fresh_armed: false,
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

    fn header(&self, cx: &mut Context<Self>) -> Div {
        let store = self.stores.orchestrator.read(cx);
        let view = store.view;
        let confirming = store.pending.is_some();
        let tone = |on| if on { Tone::Active } else { Tone::Idle };
        // A confirmation takes the body over, so there is no other view to switch to.
        let views = (!confirming).then(|| {
            [
                store_button(
                    "orch-history",
                    Icon::History,
                    t("orchestrator.history"),
                    tone(view == View::History),
                    |s, cx| s.toggle_view(View::History, cx),
                    &self.stores,
                ),
                store_button(
                    "orch-terminal",
                    Icon::Terminal,
                    t("orchestrator.terminal"),
                    tone(view == View::Terminal),
                    |s, cx| s.toggle_view(View::Terminal, cx),
                    &self.stores,
                ),
            ]
        });
        let armed = self.fresh_armed;
        // A new id when armed, so a tooltip already on screen is rebuilt with the new text.
        let fresh = icon_button(
            if armed {
                "orch-fresh-armed"
            } else {
                "orch-fresh"
            },
            Icon::Refresh,
            t(if armed {
                "orchestrator.fresh_confirm"
            } else {
                "orchestrator.fresh"
            }),
            if armed { Tone::Warn } else { Tone::Idle },
            cx.listener(|this, _, _, cx| {
                if std::mem::take(&mut this.fresh_armed) {
                    this.stores
                        .orchestrator
                        .update(cx, |s, cx| s.start_fresh(cx));
                } else {
                    this.fresh_armed = true;
                }
                cx.notify();
            }),
        );
        div()
            .flex()
            .flex_none()
            .items_center()
            .gap(px(4.0))
            .pl(px(16.0))
            .pr(px(8.0))
            .py(px(4.0))
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .text_size(px(TEXT_SM))
                    .font_weight(FontWeight::MEDIUM)
                    .text_color(theme::text_muted())
                    .child(t("orchestrator.title")),
            )
            .children(views.into_iter().flatten())
            .child(fresh)
            .child(store_button(
                "orch-collapse",
                Icon::Minus,
                t("orchestrator.collapse"),
                Tone::Idle,
                |s, cx| s.collapse(cx),
                &self.stores,
            ))
    }

    fn mic_button(
        &self,
        id: &'static str,
        label: String,
        (mic, area, framed): (f32, f32, bool),
        live: bool,
        on_click: impl Fn(&mut OrchestratorStore, &mut Context<OrchestratorStore>) + 'static,
        cx: &gpui::App,
    ) -> Div {
        let phase = self.phase(cx);
        let busy = match phase {
            Phase::Loading | Phase::Transcribing | Phase::Sending => true,
            Phase::Idle => self.stores.orchestrator.read(cx).working(),
            Phase::Listening | Phase::Speaking => false,
        };
        let store = self.stores.orchestrator.clone();
        let arc = busy.then(|| {
            let size = mic + 10.0;
            circle(area, size).child(
                icon(Icon::Arc, px(size))
                    .text_color(theme::accent())
                    .with_animation("orch-arc", Animation::new(TURN).repeat(), |svg, t| {
                        svg.with_transformation(Transformation::rotate(percentage(t)))
                    }),
            )
        });
        div()
            .relative()
            .flex_none()
            .size(px(area))
            .children(
                live.then(|| rings(mic, area, phase == Phase::Speaking))
                    .into_iter()
                    .flatten(),
            )
            .children(arc)
            .child(
                circle(area, mic)
                    .id(id)
                    .flex()
                    .items_center()
                    .justify_center()
                    .border_1()
                    .border_color(if live {
                        theme::accent()
                    } else if framed {
                        theme::border_subtle()
                    } else {
                        tint(theme::border_subtle(), 0.0)
                    })
                    .bg(if live {
                        theme::accent()
                    } else {
                        theme::bg_app()
                    })
                    .shadow(if framed && !live {
                        vec![shadow(tint(theme::float_shadow(), 0.5), 2.0, 6.0)]
                    } else {
                        Vec::new()
                    })
                    .cursor_pointer()
                    .focusable()
                    .tab_stop(true)
                    .hover(|s| s.border_color(theme::accent()))
                    .focus_visible(|s| s.border_color(theme::text()))
                    .active(|s| s.opacity(0.8))
                    .on_click(move |_, _, cx| store.update(cx, |s, cx| on_click(s, cx)))
                    .tooltip(tooltip(label))
                    .child(icon(Icon::Mic, px(mic * 0.4)).text_color(if live {
                        theme::on_accent()
                    } else {
                        theme::accent()
                    })),
            )
    }

    fn dock(&self, listening: bool, cx: &gpui::App) -> impl IntoElement {
        let phase = self.phase(cx);
        let working = self.stores.orchestrator.read(cx).working();
        let hotkey = self.hotkey(cx);
        let status = t(match phase {
            Phase::Loading => "speech.loading",
            Phase::Listening => "speech.listening",
            Phase::Speaking => "speech.speaking",
            Phase::Transcribing => "speech.transcribing",
            Phase::Sending => "speech.sending",
            Phase::Idle if working => "orchestrator.working",
            Phase::Idle => "orchestrator.idle",
        });
        div()
            .flex()
            .flex_col()
            .flex_none()
            .items_center()
            .child(hairline())
            .pt(px(8.0))
            .pb(px(12.0))
            .child(self.mic_button(
                "orch-mic",
                t("orchestrator.mic"),
                MIC,
                listening,
                |s, cx| s.toggle_mic(cx),
                cx,
            ))
            .child(
                div()
                    .text_size(px(TEXT_MD))
                    .font_weight(FontWeight::MEDIUM)
                    .text_color(if matches!(phase, Phase::Listening | Phase::Speaking) {
                        theme::accent()
                    } else {
                        theme::text_secondary()
                    })
                    .child(status),
            )
            .children((!hotkey.is_empty()).then(|| {
                div()
                    .text_size(px(TEXT_SM))
                    .text_color(theme::text_faint())
                    .child(hotkey)
            }))
    }

    fn notices(&self, cx: &gpui::App) -> Vec<AnyElement> {
        let store = self.stores.orchestrator.read(cx);
        let projects = self.stores.projects.read(cx);
        let hidden = store.notices.len().saturating_sub(MAX_NOTICES);
        let mut rows: Vec<AnyElement> =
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
                        .gap(px(8.0))
                        .mx(px(8.0))
                        .px(px(8.0))
                        .py(px(4.0))
                        .rounded(px(8.0))
                        .border_1()
                        .border_color(theme::border_subtle())
                        .text_size(px(TEXT_SM))
                        .line_height(relative(1.5))
                        .text_color(theme::text_secondary())
                        .cursor_pointer()
                        .focusable()
                        .tab_stop(true)
                        .hover(|s| s.bg(theme::hover()))
                        .focus_visible(|s| s.border_color(theme::text()))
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
                        .child(warning_icon())
                        .child(div().flex_1().min_w_0().child(text))
                        .child(div().flex().flex_none().items_center().h(px(18.0)).child(
                            icon(Icon::ChevronRight, px(12.0)).text_color(theme::text_muted()),
                        ))
                        .into_any_element()
                })
                .collect();
        // The badge counts every notice, so the card says how many it is not showing.
        if hidden > 0 {
            rows.push(
                div()
                    .flex_none()
                    .mx(px(8.0))
                    .px(px(8.0))
                    .text_size(px(TEXT_SM))
                    .text_color(theme::text_muted())
                    .child(t_args(
                        "orchestrator.more_notices",
                        &[("count", &hidden.to_string())],
                    ))
                    .into_any_element(),
            );
        }
        rows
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
                .min_h_0()
                .gap(px(8.0))
                .px(px(16.0))
                .py(px(8.0))
                .child(
                    div()
                        .flex_none()
                        .text_size(px(TEXT_LG))
                        .font_weight(FontWeight::SEMIBOLD)
                        .child(pending.title.clone()),
                )
                .child(
                    div()
                        .id("orch-pending-detail")
                        .min_h_0()
                        .max_h(px(180.0))
                        .overflow_y_scroll()
                        .text_size(px(TEXT_SM))
                        .line_height(relative(1.5))
                        .text_color(theme::text_secondary())
                        .child(pending.detail.clone()),
                )
                .child(
                    div()
                        .flex()
                        .flex_none()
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
                        .flex_none()
                        .text_size(px(TEXT_SM))
                        .text_color(theme::text_muted())
                        .child(t("orchestrator.say")),
                )
                .into_any_element(),
        )
    }

    fn latest(&self, cx: &gpui::App) -> AnyElement {
        let log = &self.stores.orchestrator.read(cx).log;
        if log.is_empty() {
            return empty_state();
        }
        // The card takes its height from this, so it cannot be pinned under a scrollbar.
        div()
            .id("orch-exchange")
            .track_scroll(&self.exchange)
            .min_h_0()
            .overflow_y_scroll()
            .flex()
            .flex_col()
            .gap(px(4.0))
            .px(px(16.0))
            .py(px(8.0))
            .children(latest_exchange(log).iter().map(entry_row))
            .into_any_element()
    }

    fn history(&self, cx: &gpui::App) -> AnyElement {
        let log = &self.stores.orchestrator.read(cx).log;
        if log.is_empty() {
            return empty_state();
        }
        self.scrollbar
            .overlay(
                div()
                    .id("orch-log")
                    .overflow_y_scroll()
                    .flex()
                    .flex_col()
                    .gap(px(4.0))
                    .px(px(16.0))
                    .py(px(8.0))
                    .children(log.iter().enumerate().map(|(ix, e)| {
                        let row = entry_row(e);
                        if e.opens_exchange && ix > 0 {
                            row.mt(px(16.0))
                        } else {
                            row
                        }
                    })),
            )
            .into_any_element()
    }

    fn closed(&self, listening: bool, cx: &gpui::App) -> AnyElement {
        let waiting = self.stores.orchestrator.read(cx).notices.len();
        let badge = (waiting > 0).then(|| {
            div()
                .absolute()
                .top(px(-4.0))
                .right(px(-4.0))
                .flex()
                .items_center()
                .justify_center()
                .h(px(18.0))
                .min_w(px(18.0))
                .px(px(4.0))
                .rounded_full()
                .bg(theme::warning())
                .text_size(px(TEXT_SM))
                .font_weight(FontWeight::SEMIBOLD)
                .text_color(theme::bg_app())
                .child(waiting.to_string())
        });
        let hotkey = self.hotkey(cx);
        let label = if hotkey.is_empty() {
            t("orchestrator.title")
        } else {
            format!("{} ({hotkey})", t("orchestrator.title"))
        };
        surface(div(), listening)
            .absolute()
            .right(px(INSET + 4.0))
            .bottom(px(INSET + 4.0))
            .rounded_full()
            .child(self.mic_button(
                "orch-open",
                label,
                CLOSED_MIC,
                listening,
                |s, cx| s.open_panel(cx),
                cx,
            ))
            .children(badge)
            .into_any_element()
    }
}

impl Render for OrchestratorPanel {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let store = self.stores.orchestrator.read(cx);
        let (open, revision) = (store.open, store.revision);
        // A confirmation is always read on the compact card.
        let view = if store.pending.is_some() {
            View::Latest
        } else {
            store.view
        };
        let terminal = store.terminal();
        let listening = self.stores.speech.read(cx).is_listening_on(ORCHESTRATOR);

        if !open || self.seen != (revision, view) {
            self.fresh_armed = false;
        }
        // Both states float over the page, so opening the card never reflows it.
        if !open {
            return self.closed(listening, cx);
        }

        if self.seen != (revision, view) {
            self.seen = (revision, view);
            self.scrollbar.handle().scroll_to_bottom();
            self.exchange.scroll_to_bottom();
        }
        // A terminal that could not start leaves the problem to read instead.
        let terminal = terminal.filter(|_| view == View::Terminal);
        let (width, height) = match view {
            View::Terminal if terminal.is_some() => (TERMINAL_W, Some(TERMINAL_H)),
            View::History => (CARD_W, Some(HISTORY_H)),
            _ => (CARD_W, None),
        };
        let body = match (terminal, view) {
            (Some(terminal), _) => div()
                .flex_1()
                .min_h_0()
                .flex()
                .flex_col()
                .mx(px(8.0))
                .p(px(8.0))
                .rounded(px(12.0))
                .bg(theme::bg_terminal())
                .child(div().flex_1().min_h_0().child(terminal))
                .into_any_element(),
            (None, View::History) => self.history(cx),
            (None, _) => self.pending(cx).unwrap_or_else(|| self.latest(cx)),
        };
        let card = surface(div(), listening)
            .w_full()
            .min_h_0()
            .flex()
            .flex_col()
            .rounded(px(18.0))
            // gpui does not move focus on Tab by itself.
            .on_key_down(|event, window, cx| {
                if event.keystroke.key == "tab" {
                    if event.keystroke.modifiers.shift {
                        window.focus_prev(cx);
                    } else {
                        window.focus_next(cx);
                    }
                    cx.stop_propagation();
                }
            })
            .child(self.header(cx))
            .children(self.notices(cx))
            .child(
                div()
                    .flex()
                    .flex_col()
                    .min_h_0()
                    .map(|s| if height.is_some() { s.flex_1() } else { s })
                    .child(body),
            )
            .child(self.dock(listening, cx));
        let card = match height {
            Some(height) => card.h(px(height)),
            None => card.max_h(px(COMPACT_H)),
        };
        // Spans the page's height so the card can shrink to a short window; it takes no clicks.
        div()
            .absolute()
            .top(px(INSET))
            .bottom(px(INSET))
            .right(px(INSET))
            .w(px(width))
            .max_w(relative(0.94))
            .flex()
            .flex_col()
            .justify_end()
            .child(card)
            .with_animation(
                "orch-enter",
                Animation::new(ENTER).with_easing(gpui::ease_out_quint()),
                |panel, t| panel.opacity(t),
            )
            .into_any_element()
    }
}
