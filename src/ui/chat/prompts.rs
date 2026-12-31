use std::collections::BTreeSet;

use gpui::{
    AnyElement, Context, Div, Entity, FontWeight, IntoElement, Subscription, div, prelude::*, px,
};
use serde_json::{Map, Value, json};

use crate::backend::git::{DiffLine, LineKind};
use crate::i18n::{t, t_args};
use crate::platform::hooks::Decision;
use crate::ui::chat::ChatView;
use crate::ui::chat::timeline::ASK;
use crate::ui::chat::tools::{code_box, diff_view};
use crate::ui::components::button::{ButtonVariant, button};
use crate::ui::components::field::{Field, field_box};
use crate::ui::components::markdown::markdown;
use crate::ui::components::text_input::{TextInput, TextInputEvent};
use crate::ui::theme;

const PLAN_TOOL: &str = "ExitPlanMode";

#[derive(Debug, Clone, PartialEq)]
pub(crate) enum Prompt {
    Permission { question: String, detail: String },
    Other,
}

pub(crate) fn detect_prompt(screen: &str) -> Option<Prompt> {
    let lines: Vec<&str> = screen.lines().map(str::trim).collect();
    let strip = |l: &str| {
        l.trim_start_matches(['❯', '>', '│', '╭', '╰', ' '])
            .trim()
            .to_string()
    };
    let option_at = lines
        .iter()
        .position(|l| strip(l).starts_with("1. Yes"))?
        .min(lines.len());
    let question_at = lines[..option_at]
        .iter()
        .rposition(|l| l.contains("Do you want") || l.ends_with('?'));
    let Some(q) = question_at else {
        return Some(Prompt::Other);
    };
    if !lines[q].contains("Do you want") {
        return Some(Prompt::Other);
    }
    let detail = lines[..q]
        .iter()
        .rev()
        .map(|l| strip(l.trim_matches(|c: char| matches!(c, '─' | '│' | '╭' | '╮' | '╰' | '╯'))))
        .filter(|l| !l.is_empty() && !l.chars().all(|c| matches!(c, '─' | '-' | '═')))
        .take(6)
        .collect::<Vec<_>>()
        .into_iter()
        .rev()
        .collect::<Vec<_>>()
        .join("\n");
    Some(Prompt::Permission {
        question: strip(lines[q]),
        detail,
    })
}

/// Whether any dialog, numbered or not, is open: Claude Code's dialogs end in a key hint.
pub(crate) fn dialog_open(screen: &str) -> bool {
    screen
        .lines()
        .rev()
        .filter(|l| !l.trim().is_empty())
        .take(8)
        .any(|l| {
            let line = l.to_lowercase();
            ["esc to cancel", "esc to exit", "enter to confirm"]
                .iter()
                .any(|hint| line.contains(hint))
        })
}

pub(super) struct CardState {
    picked: Vec<BTreeSet<usize>>,
    other: Vec<Entity<TextInput>>,
    reason: Entity<TextInput>,
    _subs: Vec<Subscription>,
}

fn questions(input: &Value) -> &[Value] {
    input["questions"].as_array().map_or(&[], Vec::as_slice)
}

/// The `answers` object of `AskUserQuestion`: question text to labels, several joined with commas.
/// `None` until every question has an answer.
fn answers(input: &Value, picked: &[BTreeSet<usize>], other: &[String]) -> Option<Value> {
    let mut out = Map::new();
    for (i, q) in questions(input).iter().enumerate() {
        let mut labels: Vec<&str> = picked
            .get(i)
            .into_iter()
            .flatten()
            .filter_map(|&o| q["options"][o]["label"].as_str())
            .collect();
        let typed = other.get(i).map_or("", |t| t.trim());
        if !typed.is_empty() {
            if q["multiSelect"] != true {
                labels.clear();
            }
            labels.push(typed);
        }
        if labels.is_empty() {
            return None;
        }
        out.insert(
            q["question"].as_str()?.to_string(),
            json!(labels.join(", ")),
        );
    }
    (!out.is_empty()).then_some(Value::Object(out))
}

fn proposed_diff(tool: &str, input: &Value) -> Option<Vec<DiffLine>> {
    let mut out = Vec::new();
    let mut side = |kind, text: &Value| {
        out.extend(text.as_str().unwrap_or_default().lines().map(|l| DiffLine {
            kind,
            old: None,
            new: None,
            text: l.to_string(),
        }));
    };
    match tool {
        "Edit" => {
            side(LineKind::Del, &input["old_string"]);
            side(LineKind::Add, &input["new_string"]);
        }
        "MultiEdit" => {
            for edit in input["edits"].as_array().into_iter().flatten() {
                side(LineKind::Del, &edit["old_string"]);
                side(LineKind::Add, &edit["new_string"]);
            }
        }
        "Write" => side(LineKind::Add, &input["content"]),
        _ => return None,
    }
    Some(out)
}

fn describe_suggestions(suggestions: &[Value]) -> String {
    let strings = |v: &Value| -> Vec<String> {
        v.as_array()
            .into_iter()
            .flatten()
            .filter_map(|v| v.as_str().map(str::to_string))
            .collect()
    };
    suggestions
        .iter()
        .flat_map(|s| match s["type"].as_str() {
            Some("setMode") => s["mode"].as_str().map(str::to_string).into_iter().collect(),
            Some("addDirectories") => strings(&s["directories"]),
            _ => s["rules"]
                .as_array()
                .into_iter()
                .flatten()
                .filter_map(|r| {
                    let tool = r["toolName"].as_str()?;
                    Some(match r["ruleContent"].as_str() {
                        Some(content) => format!("{tool}({content})"),
                        None => tool.to_string(),
                    })
                })
                .collect::<Vec<_>>(),
        })
        .collect::<Vec<_>>()
        .join(", ")
}

fn card(title: String) -> Div {
    div()
        .flex()
        .flex_col()
        .gap(px(8.0))
        .max_w(px(680.0))
        .p(px(12.0))
        .rounded(px(10.0))
        .border_1()
        .border_color(theme::warning())
        .child(
            div()
                .text_size(theme::TEXT_MD)
                .font_weight(FontWeight::SEMIBOLD)
                .child(title),
        )
}

fn field(input: &Entity<TextInput>) -> Field<TextInput> {
    field_box(input)
        .px(px(8.0))
        .py(px(4.0))
        .text_size(theme::TEXT_SM)
}

impl ChatView {
    pub(super) fn sync_cards(&mut self, cx: &mut Context<Self>) {
        let open: Vec<(u64, usize)> = self
            .live
            .read(cx)
            .requests
            .iter()
            .map(|r| (r.id, questions(&r.input).len()))
            .collect();
        self.cards
            .retain(|id, _| open.iter().any(|(open, _)| open == id));
        for (id, count) in open {
            if self.cards.contains_key(&id) {
                continue;
            }
            let reason = cx.new(|cx| TextInput::new(t("chat.approval.reason"), cx));
            let other: Vec<_> = (0..count)
                .map(|_| cx.new(|cx| TextInput::new(t("chat.question.other"), cx)))
                .collect();
            let mut subs = vec![cx.subscribe(&reason, move |this, _, ev, cx| {
                if matches!(ev, TextInputEvent::Submit) {
                    this.reject(id, cx);
                }
            })];
            subs.extend(other.iter().map(|input| {
                cx.subscribe(input, move |this, _, ev, cx| match ev {
                    TextInputEvent::Submit => this.submit_answers(id, cx),
                    _ => cx.notify(),
                })
            }));
            self.cards.insert(
                id,
                CardState {
                    picked: vec![BTreeSet::new(); count],
                    other,
                    reason,
                    _subs: subs,
                },
            );
        }
    }

    fn answer(&mut self, request: u64, decision: Decision, cx: &mut Context<Self>) {
        let session = self.session_id.clone();
        self.stores.sessions.update(cx, |s, cx| {
            s.answer_request(&session, request, decision, cx)
        });
        cx.notify();
    }

    fn request_input(&self, id: u64, cx: &gpui::App) -> Option<(String, Value, Vec<Value>)> {
        self.live
            .read(cx)
            .requests
            .iter()
            .find(|r| r.id == id)
            .map(|r| (r.tool.clone(), r.input.clone(), r.suggestions.clone()))
    }

    fn reject(&mut self, id: u64, cx: &mut Context<Self>) {
        let Some((tool, ..)) = self.request_input(id, cx) else {
            return;
        };
        let typed = self
            .cards
            .get(&id)
            .map(|c| c.reason.read(cx).value().trim().to_string())
            .unwrap_or_default();
        // These are read by Claude, not shown as UI text.
        let message = match (tool.as_str(), typed.is_empty()) {
            (_, false) => typed,
            (PLAN_TOOL, true) => {
                "The user wants to keep planning. Do not start implementing yet.".into()
            }
            (ASK, true) => "The user declined to answer.".into(),
            (_, true) => "The user denied this.".into(),
        };
        self.answer(id, Decision::Deny { message }, cx);
    }

    fn pick(
        &mut self,
        id: u64,
        question: usize,
        option: usize,
        multi: bool,
        cx: &mut Context<Self>,
    ) {
        let Some(picked) = self
            .cards
            .get_mut(&id)
            .and_then(|c| c.picked.get_mut(question))
        else {
            return;
        };
        if !picked.remove(&option) {
            if !multi {
                picked.clear();
            }
            picked.insert(option);
        }
        cx.notify();
    }

    fn filled_answers(&self, id: u64, input: &Value, cx: &gpui::App) -> Option<Value> {
        let state = self.cards.get(&id)?;
        let other: Vec<String> = state
            .other
            .iter()
            .map(|i| i.read(cx).value().to_string())
            .collect();
        answers(input, &state.picked, &other)
    }

    fn submit_answers(&mut self, id: u64, cx: &mut Context<Self>) {
        let Some((_, mut input, _)) = self.request_input(id, cx) else {
            return;
        };
        let Some(answers) = self.filled_answers(id, &input, cx) else {
            return;
        };
        input["answers"] = answers;
        let decision = Decision::Allow {
            input: Some(input),
            permissions: Vec::new(),
        };
        self.answer(id, decision, cx);
    }

    pub(super) fn request_card(&self, id: u64, cx: &mut Context<Self>) -> AnyElement {
        let Some((tool, input, suggestions)) = self.request_input(id, cx) else {
            return div().into_any_element();
        };
        let Some(state) = self.cards.get(&id) else {
            return div().into_any_element();
        };
        let reason = state.reason.clone();
        match tool.as_str() {
            ASK => self.question_card(id, &input, cx),
            PLAN_TOOL => {
                let plan = input["plan"].as_str().unwrap_or_default();
                card(t("chat.plan.title"))
                    .child(markdown(plan))
                    .child(field(&reason))
                    .child(
                        div()
                            .flex()
                            .gap(px(8.0))
                            .child(button(
                                ("plan-approve", id),
                                t("chat.plan.approve"),
                                ButtonVariant::Classic,
                                cx.listener(move |this, _, _, cx| {
                                    let decision = Decision::Allow {
                                        input: Some(input.clone()),
                                        permissions: Vec::new(),
                                    };
                                    this.answer(id, decision, cx);
                                }),
                            ))
                            .child(button(
                                ("plan-keep", id),
                                t("chat.plan.keep"),
                                ButtonVariant::Secondary,
                                cx.listener(move |this, _, _, cx| this.reject(id, cx)),
                            )),
                    )
                    .into_any_element()
            }
            _ => {
                let preview = match proposed_diff(&tool, &input) {
                    Some(lines) => diff_view(lines.iter()),
                    None => {
                        let text = input["command"].as_str().map_or_else(
                            || serde_json::to_string_pretty(&input).unwrap_or_default(),
                            str::to_string,
                        );
                        code_box(&text, theme::text())
                    }
                };
                let what = ["description", "file_path"]
                    .iter()
                    .find_map(|k| input[*k].as_str())
                    .map(str::to_string);
                let always = describe_suggestions(&suggestions);
                card(t_args("chat.approval.tool", &[("tool", &tool)]))
                    .children(what.map(|w| {
                        div()
                            .text_size(theme::TEXT_SM)
                            .text_color(theme::text_secondary())
                            .child(w)
                    }))
                    .child(preview)
                    .child(
                        div()
                            .flex()
                            .flex_wrap()
                            .gap(px(8.0))
                            .child(button(
                                ("allow", id),
                                t("chat.approval.allow"),
                                ButtonVariant::Classic,
                                cx.listener(move |this, _, _, cx| {
                                    this.answer(id, Decision::allow(), cx)
                                }),
                            ))
                            .when(!suggestions.is_empty(), |d| {
                                d.child(button(
                                    ("always", id),
                                    t("chat.approval.always"),
                                    ButtonVariant::Secondary,
                                    cx.listener(move |this, _, _, cx| {
                                        let decision = Decision::Allow {
                                            input: None,
                                            permissions: suggestions.clone(),
                                        };
                                        this.answer(id, decision, cx);
                                    }),
                                ))
                            })
                            .child(button(
                                ("deny", id),
                                t("chat.approval.deny"),
                                ButtonVariant::Secondary,
                                cx.listener(move |this, _, _, cx| this.reject(id, cx)),
                            )),
                    )
                    .when(!always.is_empty(), |c| {
                        c.child(
                            div()
                                .text_size(theme::TEXT_XS)
                                .text_color(theme::text_muted())
                                .child(t_args("chat.approval.always_adds", &[("rules", &always)])),
                        )
                    })
                    .child(field(&reason))
                    .into_any_element()
            }
        }
    }

    fn question_card(&self, id: u64, input: &Value, cx: &mut Context<Self>) -> AnyElement {
        let Some(state) = self.cards.get(&id) else {
            return div().into_any_element();
        };
        let mut body = card(t("chat.question.title"));
        for (qi, q) in questions(input).iter().enumerate() {
            let multi = q["multiSelect"] == true;
            body = body.child(
                div()
                    .text_size(theme::TEXT_MD)
                    .child(q["question"].as_str().unwrap_or_default().to_string()),
            );
            for (oi, option) in q["options"].as_array().into_iter().flatten().enumerate() {
                let on = state.picked.get(qi).is_some_and(|p| p.contains(&oi));
                body = body.child(
                    option_row(option)
                        .id(gpui::SharedString::from(format!("option-{id}-{qi}-{oi}")))
                        .cursor_pointer()
                        .when(on, |d| {
                            d.bg(theme::accent_soft()).border_color(theme::accent())
                        })
                        .when(!on, |d| d.hover(|s| s.bg(theme::hover_soft())))
                        .on_click(
                            cx.listener(move |this, _, _, cx| this.pick(id, qi, oi, multi, cx)),
                        ),
                );
            }
            body = body.children(state.other.get(qi).map(field));
        }
        let ready = self.filled_answers(id, input, cx).is_some();
        body.child(
            div()
                .flex()
                .gap(px(8.0))
                .child(
                    button(
                        ("answer", id),
                        t("chat.question.submit"),
                        ButtonVariant::Classic,
                        cx.listener(move |this, _, _, cx| this.submit_answers(id, cx)),
                    )
                    .when(!ready, |b| b.opacity(0.5)),
                )
                .child(button(
                    ("skip", id),
                    t("chat.question.skip"),
                    ButtonVariant::Secondary,
                    cx.listener(move |this, _, _, cx| this.reject(id, cx)),
                )),
        )
        .into_any_element()
    }

    /// A question known only from the transcript: shown here, answered in the terminal.
    pub(super) fn unhooked_question(&self, input: &Value, cx: &mut Context<Self>) -> AnyElement {
        let mut body = card(t("chat.question.title"));
        for q in questions(input) {
            body = body.child(
                div()
                    .text_size(theme::TEXT_MD)
                    .child(q["question"].as_str().unwrap_or_default().to_string()),
            );
            body = body.children(
                q["options"]
                    .as_array()
                    .into_iter()
                    .flatten()
                    .map(option_row),
            );
        }
        body.child(div().flex().child(button(
            "chat-answer-in-terminal",
            t("chat.dialog.show_terminal"),
            ButtonVariant::Classic,
            cx.listener(|this, _, window, cx| this.show_drawer(window, cx)),
        )))
        .into_any_element()
    }

    pub(super) fn screen_card(&self, prompt: &Prompt, cx: &mut Context<Self>) -> AnyElement {
        match prompt {
            Prompt::Permission { question, detail } => card(t("chat.approval.title"))
                .when(!detail.is_empty(), |c| {
                    c.child(code_box(detail, theme::text_secondary()))
                })
                .child(div().text_size(theme::TEXT_MD).child(question.clone()))
                .child(
                    div()
                        .flex()
                        .gap(px(8.0))
                        .child(button(
                            "chat-allow",
                            t("chat.approval.allow"),
                            ButtonVariant::Classic,
                            cx.listener(|this, _, _, cx| this.type_into_terminal(b"1", cx)),
                        ))
                        .child(button(
                            "chat-deny",
                            t("chat.approval.deny"),
                            ButtonVariant::Secondary,
                            cx.listener(|this, _, _, cx| this.type_into_terminal(b"\x1b", cx)),
                        )),
                )
                .into_any_element(),
            Prompt::Other => card(t("chat.dialog.title"))
                .child(div().flex().child(button(
                    "chat-open-terminal",
                    t("chat.dialog.show_terminal"),
                    ButtonVariant::Classic,
                    cx.listener(|this, _, window, cx| this.show_drawer(window, cx)),
                )))
                .into_any_element(),
        }
    }
}

fn option_row(option: &Value) -> Div {
    let text = |key: &str| option[key].as_str().unwrap_or_default().to_string();
    div()
        .flex()
        .flex_col()
        .px(px(10.0))
        .py(px(6.0))
        .rounded(px(6.0))
        .border_1()
        .border_color(theme::border_subtle())
        .text_size(theme::TEXT_SM)
        .child(div().font_weight(FontWeight::SEMIBOLD).child(text("label")))
        .child(
            div()
                .text_color(theme::text_muted())
                .child(text("description")),
        )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn finds_a_permission_prompt() {
        let screen = "╭──────────╮\n│ Bash command │\n│   cargo build │\n╰──────╯\n Do you want to proceed?\n ❯ 1. Yes\n   2. Yes, and don't ask again\n   3. No, and tell Claude what to do differently (esc)";
        match detect_prompt(screen) {
            Some(Prompt::Permission { question, detail }) => {
                assert_eq!(question, "Do you want to proceed?");
                assert!(detail.contains("cargo build"));
            }
            other => panic!("{other:?}"),
        }
    }

    #[test]
    fn other_dialogs_and_plain_screens() {
        assert_eq!(
            detect_prompt("Select a model?\n ❯ 1. Yes please\n 2. No"),
            Some(Prompt::Other)
        );
        assert_eq!(detect_prompt("> hello\n\nClaude is idle"), None);
    }

    #[test]
    fn dialogs_are_told_from_work_in_progress() {
        assert!(dialog_open(
            " ❯ 1. Red\n\n ↑/↓ to navigate · enter to select · esc to cancel\n"
        ));
        assert!(!dialog_open("❯ \n  ⏸ manual mode on · esc to interrupt"));
    }

    #[test]
    fn answers_need_every_question_and_join_choices() {
        let input = json!({ "questions": [
            { "question": "A?", "options": [{ "label": "x" }, { "label": "y" }], "multiSelect": true },
            { "question": "B?", "options": [{ "label": "z" }], "multiSelect": false },
        ]});
        let both = BTreeSet::from([0, 1]);
        let none = BTreeSet::new();
        assert_eq!(answers(&input, &[both.clone(), none.clone()], &[]), None);
        let typed = ["w".to_string(), " mine ".to_string()];
        assert_eq!(
            answers(&input, &[both, BTreeSet::from([0])], &typed),
            Some(json!({ "A?": "x, y, w", "B?": "mine" }))
        );
    }

    #[test]
    fn suggestions_read_as_rules_modes_and_folders() {
        let suggestions = [
            json!({ "type": "addRules", "rules": [{ "toolName": "Bash", "ruleContent": "ls" }] }),
            json!({ "type": "setMode", "mode": "acceptEdits" }),
            json!({ "type": "addDirectories", "directories": ["/tmp"] }),
        ];
        assert_eq!(
            describe_suggestions(&suggestions),
            "Bash(ls), acceptEdits, /tmp"
        );
    }
}
