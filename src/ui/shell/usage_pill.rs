//! Header pill with the 5-hour plan usage, opening a popover with the plan limits and one row per
//! session (see `state::usage`).

use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use gpui::{
    AnyElement, Context, Div, FontWeight, InteractiveElement, IntoElement, ParentElement, Render,
    Rgba, SharedString, StatefulInteractiveElement, Styled, Subscription, Window, deferred, div,
    prelude::*, px, relative,
};

use crate::i18n::{t, t_args};
use crate::state::Stores;
use crate::state::usage::{Limit, SessionUsage};
use crate::ui::components::{popover::popover, scrollbar::Scrollbar, tooltip::tooltip};
use crate::ui::theme;

const WARN_PERCENT: f32 = 75.0;
const CRITICAL_PERCENT: f32 = 90.0;
/// A click that closes the popover through "click outside" must not reopen it via the pill.
const REOPEN_GUARD_MS: u128 = 250;
const PADDING: f32 = 16.0;
/// The plan limits outrank the sessions, so their bars are thicker.
const LIMIT_BAR_H: f32 = 6.0;
const SESSION_BAR_H: f32 = 4.0;

pub struct UsagePill {
    stores: Stores,
    open: bool,
    closed_at: Option<Instant>,
    scrollbar: Scrollbar,
    _subs: Vec<Subscription>,
}

fn bar_color(percent: f32) -> Rgba {
    if percent >= CRITICAL_PERCENT {
        theme::error()
    } else if percent >= WARN_PERCENT {
        theme::warning()
    } else {
        theme::accent()
    }
}

fn bar(percent: f32, height: f32, color: Rgba) -> impl IntoElement {
    div()
        .flex_none()
        .w_full()
        .h(px(height))
        .rounded(px(height / 2.0))
        .bg(theme::hover())
        .child(
            div()
                .h_full()
                .w(relative(percent.clamp(0.0, 100.0) / 100.0))
                .rounded(px(height / 2.0))
                .bg(color),
        )
}

fn tokens(n: u64) -> String {
    match n {
        0..1_000 => n.to_string(),
        1_000..1_000_000 => format!("{:.1}k", n as f64 / 1e3),
        _ => format!("{:.1}M", n as f64 / 1e6),
    }
}

fn resets_in(resets_at: u64) -> String {
    let now = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |d| d.as_secs());
    let mins = resets_at.saturating_sub(now) / 60;
    match mins {
        0 => t("usage.resets_now"),
        1..60 => t_args("usage.resets_in_m", &[("m", &mins.to_string())]),
        60..1440 => t_args(
            "usage.resets_in_hm",
            &[
                ("h", &(mins / 60).to_string()),
                ("m", &(mins % 60).to_string()),
            ],
        ),
        _ => t_args(
            "usage.resets_in_dh",
            &[
                ("d", &(mins / 1440).to_string()),
                ("h", &(mins % 1440 / 60).to_string()),
            ],
        ),
    }
}

fn updated_ago(age: Duration) -> String {
    let mins = age.as_secs() / 60;
    if mins < 60 {
        t_args("usage.updated_m", &[("m", &mins.to_string())])
    } else {
        t_args(
            "usage.updated_hm",
            &[
                ("h", &(mins / 60).to_string()),
                ("m", &(mins % 60).to_string()),
            ],
        )
    }
}

fn meter_row(
    label: String,
    value: String,
    current: bool,
    bar: Option<impl IntoElement>,
    detail: Option<String>,
) -> Div {
    div()
        .flex()
        .flex_col()
        .gap(px(4.0))
        .child(
            div()
                .flex()
                .justify_between()
                .gap(px(8.0))
                .child(
                    div()
                        .min_w_0()
                        .truncate()
                        .text_color(theme::text_secondary())
                        .child(label),
                )
                .child(
                    div()
                        .flex_none()
                        .map(|s| {
                            if current {
                                s.font_weight(FontWeight::SEMIBOLD)
                            } else {
                                s.text_color(theme::text_muted())
                            }
                        })
                        .child(value),
                ),
        )
        .children(bar)
        .children(detail.map(|detail| {
            div()
                .text_size(theme::TEXT_SM)
                .text_color(theme::text_muted())
                .child(detail)
        }))
}

fn limit_row(label: String, limit: Option<Limit>, stale: bool) -> impl IntoElement {
    let percent = limit.map_or(0.0, |l| l.percent);
    let color = if stale {
        theme::text_muted()
    } else {
        bar_color(percent)
    };
    meter_row(
        label,
        limit.map_or_else(|| t("usage.no_data"), |_| format!("{percent:.0}%")),
        limit.is_some() && !stale,
        Some(bar(percent, LIMIT_BAR_H, color)),
        limit.and_then(|l| l.resets_at).map(resets_in),
    )
}

fn session_row(id: &str, name: String, usage: Option<&SessionUsage>) -> impl IntoElement {
    let percent = usage.map(SessionUsage::context_percent);
    let row = meter_row(
        name,
        percent.map_or("—".to_string(), |p| format!("{p:.0}%")),
        percent.is_some(),
        percent.map(|p| bar(p, SESSION_BAR_H, bar_color(p))),
        usage.map(|u| {
            t_args(
                "usage.context_tokens",
                &[
                    ("tokens", &tokens(u.context_tokens)),
                    ("limit", &tokens(u.compacts_at())),
                ],
            )
        }),
    )
    .id(SharedString::from(format!("usage-session-{id}")));
    let Some(u) = usage else {
        return row;
    };
    row.tooltip(tooltip(t_args(
        "usage.token_breakdown",
        &[
            ("input", &tokens(u.input)),
            ("output", &tokens(u.output)),
            ("cache_read", &tokens(u.cache_read)),
            ("cache_write", &tokens(u.cache_write)),
        ],
    )))
}

fn caption(text: String) -> impl IntoElement {
    div()
        .text_size(theme::TEXT_XS)
        .font_weight(FontWeight::SEMIBOLD)
        .text_color(theme::text_muted())
        .child(text)
}

impl UsagePill {
    pub fn new(stores: Stores, cx: &mut Context<Self>) -> Self {
        let subs = vec![
            cx.observe(&stores.usage, |_, _, cx| cx.notify()),
            cx.observe(&stores.sessions, |_, _, cx| cx.notify()),
        ];
        Self {
            stores,
            open: false,
            closed_at: None,
            scrollbar: Scrollbar::new(),
            _subs: subs,
        }
    }

    fn close(&mut self, cx: &mut Context<Self>) {
        if self.open {
            self.open = false;
            self.closed_at = Some(Instant::now());
            cx.notify();
        }
    }

    fn toggle(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.open {
            self.close(cx);
        } else if self
            .closed_at
            .is_none_or(|t| t.elapsed().as_millis() > REOPEN_GUARD_MS)
        {
            self.open = true;
            self.stores.usage.update(cx, |u, cx| u.refresh_limits(cx));
            cx.notify();
            // The scrollbar needs the list's size, known only after its first layout.
            cx.on_next_frame(window, |_, _, cx| cx.notify());
        }
    }

    fn popover(&self, cx: &mut Context<Self>) -> AnyElement {
        let usage = self.stores.usage.read(cx);
        let stale = usage.is_stale();
        let age = usage.age();
        let plan = usage.current_plan();
        let rows: Vec<AnyElement> = self
            .stores
            .sessions
            .read(cx)
            .items
            .iter()
            .filter(|s| s.kind.is_agent())
            .map(|s| {
                session_row(&s.id, s.name.clone(), usage.sessions.get(&s.id)).into_any_element()
            })
            .collect();

        deferred(
            div()
                .id("usage-popover")
                .occlude()
                .absolute()
                .top(px(38.0))
                .right_0()
                .w(px(360.0))
                .flex()
                .flex_col()
                .gap(px(12.0))
                .map(popover)
                .p(px(PADDING))
                .text_size(theme::TEXT_MD)
                .on_mouse_down_out(cx.listener(|this, _, _, cx| this.close(cx)))
                .child(
                    div()
                        .flex()
                        .flex_col()
                        .gap(px(4.0))
                        .text_color(theme::text_muted())
                        .child(caption(t("usage.title")))
                        .children(age.filter(|_| stale).map(updated_ago)),
                )
                .child(limit_row(t("usage.limit_5h"), plan.five_hour, stale))
                .child(limit_row(t("usage.limit_weekly"), plan.weekly, stale))
                .child(div().h(px(1.0)).bg(theme::border_subtle()))
                .child(caption(t("usage.sessions_title")))
                .child(
                    // Reaches the popover's edge, so the scrollbar sits in the padding.
                    div()
                        .relative()
                        .mr(px(-PADDING))
                        .child(
                            div()
                                .id("usage-sessions")
                                .flex()
                                .flex_col()
                                .gap(px(12.0))
                                .max_h(px(300.0))
                                .pr(px(PADDING))
                                .overflow_y_scroll()
                                .track_scroll(self.scrollbar.handle())
                                .when(rows.is_empty(), |s| {
                                    s.child(
                                        div()
                                            .text_color(theme::text_muted())
                                            .child(t("usage.no_sessions")),
                                    )
                                })
                                .children(rows),
                        )
                        .children(self.scrollbar.bar()),
                ),
        )
        .with_priority(1)
        .into_any_element()
    }
}

impl Render for UsagePill {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let usage = self.stores.usage.read(cx);
        let five_hour = usage.current_plan().five_hour;
        let stale = usage.is_stale() || five_hour.is_none();
        let percent = five_hour.map_or(0.0, |l| l.percent);
        let color = if stale {
            theme::text_muted()
        } else {
            bar_color(percent)
        };
        let label = match five_hour {
            Some(_) => format!("{percent:.0}%"),
            None => "—".to_string(),
        };

        div()
            .relative()
            .flex_none()
            .mr(px(4.0))
            .child(
                div()
                    .id("usage-pill")
                    .flex()
                    .items_center()
                    .gap(px(8.0))
                    .h(px(30.0))
                    .px(px(10.0))
                    .rounded(px(8.0))
                    .cursor_pointer()
                    .text_size(theme::TEXT_MD)
                    .text_color(if stale {
                        theme::text_muted()
                    } else {
                        theme::text()
                    })
                    .hover(|s| s.bg(theme::hover()))
                    .when(self.open, |s| s.bg(theme::hover()))
                    .on_click(cx.listener(|this, _, window, cx| this.toggle(window, cx)))
                    .child("5h")
                    .child(
                        div()
                            .flex_none()
                            .w(px(40.0))
                            .child(bar(percent, 4.0, color)),
                    )
                    .child(label),
            )
            .when(self.open, |s| s.child(self.popover(cx)))
    }
}
