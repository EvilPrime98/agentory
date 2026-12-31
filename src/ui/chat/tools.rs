use gpui::{AnyElement, Context, FontWeight, IntoElement, Rgba, div, prelude::*, px};

use crate::backend::git::{DiffLine, LineKind};
use crate::backend::transcripts::ToolExtra;
use crate::i18n::{t, t_args};
use crate::ui::chat::ChatView;
use crate::ui::chat::timeline::{Entry, SUBAGENT, Tool};
use crate::ui::icons::{Icon, icon};
use crate::ui::theme;

const MAX_DIFF_LINES: usize = 200;

pub(super) fn diff_view<'a>(lines: impl ExactSizeIterator<Item = &'a DiffLine>) -> AnyElement {
    let tint = |mut c: Rgba| {
        c.alpha = 0.15;
        c
    };
    let hidden = lines.len().saturating_sub(MAX_DIFF_LINES);
    div()
        .flex()
        .flex_col()
        .rounded(px(6.0))
        .bg(theme::bg_terminal())
        .py(px(4.0))
        .font_family(theme::FONT)
        .text_size(theme::TEXT_XS)
        .children(lines.take(MAX_DIFF_LINES).map(|line| {
            let (bg, color, sign) = match line.kind {
                LineKind::Add => (Some(tint(theme::success())), theme::text(), "+"),
                LineKind::Del => (Some(tint(theme::error())), theme::text(), "-"),
                LineKind::Hunk => (Some(theme::accent_soft()), theme::accent(), ""),
                LineKind::Note => (None, theme::text_muted(), ""),
                LineKind::Context => (None, theme::text_secondary(), " "),
            };
            let number = line.new.or(line.old).map(|n| n.to_string());
            div()
                .flex()
                .gap(px(8.0))
                .px(px(8.0))
                .when_some(bg, |d, bg| d.bg(bg))
                .text_color(color)
                .child(
                    div()
                        .flex_none()
                        .w(px(34.0))
                        .text_color(theme::text_faint())
                        .children(number),
                )
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .child(format!("{sign}{}", line.text)),
                )
        }))
        .when(hidden > 0, |d| {
            d.child(
                div()
                    .px(px(8.0))
                    .text_color(theme::text_muted())
                    .child(t_args("chat.more_lines", &[("count", &hidden.to_string())])),
            )
        })
        .into_any_element()
}

pub(super) fn code_box(text: &str, color: Rgba) -> AnyElement {
    div()
        .p(px(8.0))
        .rounded(px(6.0))
        .bg(theme::bg_terminal())
        .font_family(theme::FONT)
        .text_size(theme::TEXT_XS)
        .text_color(color)
        .child(text.to_string())
        .into_any_element()
}

fn changes(lines: &[DiffLine]) -> (usize, usize) {
    let count = |kind| lines.iter().filter(|l| l.kind == kind).count();
    (count(LineKind::Add), count(LineKind::Del))
}

impl ChatView {
    pub(super) fn toggle(&mut self, key: &str, cx: &mut Context<Self>) {
        if !self.expanded.remove(key) {
            self.expanded.insert(key.to_string());
        }
        cx.notify();
    }

    fn card_header(
        &self,
        key: &str,
        name: String,
        summary: String,
        note: Vec<AnyElement>,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let open = self.expanded.contains(key);
        let toggle = key.to_string();
        div()
            .id(gpui::SharedString::from(format!("card-{key}")))
            .flex()
            .items_center()
            .gap(px(8.0))
            .px(px(10.0))
            .py(px(6.0))
            .cursor_pointer()
            .hover(|s| s.bg(theme::hover_soft()))
            .on_click(cx.listener(move |this, _, _, cx| this.toggle(&toggle, cx)))
            .child(
                icon(
                    if open {
                        Icon::ChevronDown
                    } else {
                        Icon::ChevronRight
                    },
                    px(12.0),
                )
                .text_color(theme::text_muted()),
            )
            .child(
                div()
                    .text_size(theme::TEXT_SM)
                    .font_weight(FontWeight::SEMIBOLD)
                    .child(name),
            )
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .overflow_hidden()
                    .whitespace_nowrap()
                    .text_size(theme::TEXT_SM)
                    .text_color(theme::text_secondary())
                    .child(summary),
            )
            .children(note)
            .into_any_element()
    }

    pub(super) fn tool_card(&self, tool: &Tool, cx: &mut Context<Self>) -> AnyElement {
        let mut note = Vec::new();
        let label = |text: String, color: Rgba| {
            div()
                .flex_none()
                .text_size(theme::TEXT_XS)
                .text_color(color)
                .child(text)
                .into_any_element()
        };
        if let Some(ToolExtra::Patch(lines)) = &tool.extra {
            let (added, removed) = changes(lines);
            note.push(label(format!("+{added}"), theme::success()));
            note.push(label(format!("−{removed}"), theme::error()));
        }
        match &tool.result {
            None => note.push(label(t("chat.tool.running"), theme::text_muted())),
            Some((_, true)) => note.push(label(t("chat.tool.error"), theme::error())),
            Some(_) => {}
        }
        let header = self.card_header(&tool.id, tool.name.clone(), tool.summary.clone(), note, cx);
        let mut card = div()
            .flex()
            .flex_col()
            .max_w(px(680.0))
            .rounded(px(8.0))
            .border_1()
            .border_color(theme::border_subtle())
            .child(header);
        if self.expanded.contains(&tool.id) {
            card = card.child(
                div()
                    .flex()
                    .flex_col()
                    .gap(px(8.0))
                    .p(px(10.0))
                    .border_t_1()
                    .border_color(theme::border_subtle())
                    .text_size(theme::TEXT_SM)
                    .children(self.tool_body(tool)),
            );
        }
        card.into_any_element()
    }

    fn tool_body(&self, tool: &Tool) -> Vec<AnyElement> {
        let result = tool.result.as_ref().map(|(text, is_error)| {
            let color = if *is_error {
                theme::error()
            } else {
                theme::text()
            };
            code_box(text, color)
        });
        let args = tool.args();
        match &tool.extra {
            Some(ToolExtra::Patch(lines)) => return vec![diff_view(lines.iter())],
            Some(ToolExtra::Shell {
                stdout,
                stderr,
                interrupted,
            }) => {
                let command = args["command"].as_str().unwrap_or(&tool.summary);
                let mut out = vec![code_box(command, theme::accent())];
                if !stdout.is_empty() {
                    out.push(code_box(stdout, theme::text()));
                }
                if !stderr.is_empty() {
                    out.push(code_box(stderr, theme::error()));
                }
                if *interrupted {
                    out.push(
                        div()
                            .text_color(theme::warning())
                            .child(t("chat.tool.interrupted"))
                            .into_any_element(),
                    );
                }
                return out;
            }
            None => {}
        }
        if SUBAGENT.contains(&tool.name.as_str()) {
            let prompt = args["prompt"].as_str().unwrap_or_default();
            let calls = self.subagents.get(&tool.id);
            let activity = calls.into_iter().flatten().map(|(name, summary)| {
                div()
                    .flex()
                    .gap(px(8.0))
                    .child(div().font_weight(FontWeight::SEMIBOLD).child(name.clone()))
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .overflow_hidden()
                            .whitespace_nowrap()
                            .text_color(theme::text_secondary())
                            .child(summary.clone()),
                    )
                    .into_any_element()
            });
            return std::iter::once(
                div()
                    .text_color(theme::text_secondary())
                    .child(prompt.to_string())
                    .into_any_element(),
            )
            .chain(activity)
            .chain(result)
            .collect();
        }
        std::iter::once(code_box(&tool.input, theme::text_secondary()))
            .chain(result)
            .collect()
    }

    pub(super) fn group_row(&self, start: usize, end: usize, cx: &mut Context<Self>) -> AnyElement {
        let tools: Vec<&Tool> = self.timeline.entries[start..end]
            .iter()
            .filter_map(|e| match e {
                Entry::Tool(t) => Some(t),
                _ => None,
            })
            .collect();
        let Some(first) = tools.first() else {
            return div().into_any_element();
        };
        let key = format!("group-{}", first.id);
        let reads = tools.iter().filter(|t| t.name == "Read").count();
        let searches = tools.len() - reads;
        let summary = [
            ("chat.group.reads", reads),
            ("chat.group.searches", searches),
        ]
        .into_iter()
        .filter(|(_, n)| *n > 0)
        .map(|(k, n)| t_args(k, &[("count", &n.to_string())]))
        .collect::<Vec<_>>()
        .join(", ");
        let header = self.card_header(&key, t("chat.group.explored"), summary, Vec::new(), cx);
        let mut group = div().flex().flex_col().gap(px(6.0)).child(
            div()
                .max_w(px(680.0))
                .rounded(px(8.0))
                .border_1()
                .border_color(theme::border_subtle())
                .child(header),
        );
        if self.expanded.contains(&key) {
            for tool in tools {
                group = group.child(div().pl(px(16.0)).child(self.tool_card(tool, cx)));
            }
        }
        group.into_any_element()
    }
}
