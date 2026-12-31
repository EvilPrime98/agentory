use std::path::{Path, PathBuf};
use std::time::Duration;

use gpui::{
    AnyElement, ClipboardEntry, ClipboardItem, Context, FontWeight, Image, ImageFormat,
    IntoElement, KeyDownEvent, Window, div, prelude::*, px,
};

use crate::backend::completions::{self, Trigger};
use crate::i18n::{t, t_args};
use crate::model::{MODEL_CHOICES, SessionStatus, new_id};
use crate::state::usage::SessionUsage;
use crate::ui::chat::ChatView;
use crate::ui::components::button::small_button;
use crate::ui::components::text_area::TextArea;
use crate::ui::icons::{Icon, icon};
use crate::ui::theme;

const MIN_ROWS: usize = 3;
const MAX_ROWS: usize = 12;
const ESC: &[u8] = b"\x1b";
const EFFORTS: [&str; 5] = ["low", "medium", "high", "xhigh", "max"];
const TAKE_BACK_DELAY: Duration = Duration::from_millis(400);
const HISTORY_RESULTS: usize = 8;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Picker {
    Model,
    Effort,
}

enum MenuKind {
    Completion(Trigger),
    History,
    Picker(Picker),
}

struct Menu {
    kind: MenuKind,
    items: Vec<(String, String)>,
}

/// The permission mode Claude Code shows under its input.
fn screen_mode(screen: &str) -> Option<&'static str> {
    let footer: String = screen
        .lines()
        .rev()
        .filter(|l| !l.trim().is_empty())
        .take(3)
        .collect::<Vec<_>>()
        .join("\n");
    [
        ("plan mode on", "plan"),
        ("accept edits on", "acceptEdits"),
        ("auto mode on", "auto"),
        ("bypass permissions on", "bypassPermissions"),
        ("don't ask on", "dontAsk"),
        ("manual mode on", "default"),
        ("? for shortcuts", "default"),
    ]
    .into_iter()
    .find(|(hint, _)| footer.contains(hint))
    .map(|(_, mode)| mode)
}

fn mode_label(mode: &str) -> String {
    match mode {
        "plan" => t("chat.mode.plan"),
        "acceptEdits" => t("chat.mode.accept_edits"),
        "auto" => t("chat.mode.auto"),
        "bypassPermissions" => t("chat.mode.bypass"),
        "dontAsk" => t("chat.mode.dont_ask"),
        _ => t("chat.mode.default"),
    }
}

fn short_count(n: u64) -> String {
    if n < 1000 {
        n.to_string()
    } else {
        format!("{}k", n / 1000)
    }
}

fn mention(path: &Path) -> String {
    let path = path.to_string_lossy();
    if path.contains(char::is_whitespace) {
        format!("\"{path}\" ")
    } else {
        format!("{path} ")
    }
}

fn save_image(image: &Image) -> std::io::Result<PathBuf> {
    let extension = match image.format {
        ImageFormat::Jpeg => "jpg",
        ImageFormat::Webp => "webp",
        ImageFormat::Gif => "gif",
        ImageFormat::Svg => "svg",
        ImageFormat::Bmp => "bmp",
        ImageFormat::Tiff => "tiff",
        _ => "png",
    };
    let dir = std::env::temp_dir().join("agentory-pasted");
    std::fs::create_dir_all(&dir)?;
    let path = dir.join(format!("{}.{extension}", new_id("img")));
    std::fs::write(&path, &image.bytes)?;
    Ok(path)
}

impl ChatView {
    pub(super) fn insert(&mut self, text: &str, cx: &mut Context<Self>) {
        self.composer
            .update(cx, |c, cx| c.replace_before_caret(0, text, cx));
    }

    pub(super) fn attach(
        &mut self,
        paths: &[PathBuf],
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        for path in paths {
            self.insert(&mention(path), cx);
        }
        self.focus_composer(window, cx);
    }

    pub(super) fn focus_composer(&self, window: &mut Window, cx: &mut Context<Self>) {
        let handle = gpui::Focusable::focus_handle(self.composer.read(cx), cx);
        window.focus(&handle, cx);
    }

    fn paste_attachment(&mut self, cx: &mut Context<Self>) -> bool {
        let Some(item) = cx.read_from_clipboard() else {
            return false;
        };
        if item.text().is_some_and(|t| !t.is_empty()) {
            return false;
        }
        let mut paths = Vec::new();
        for entry in item.entries() {
            match entry {
                ClipboardEntry::Image(image) => match save_image(image) {
                    Ok(path) => paths.push(path),
                    Err(e) => crate::ui::toast::error(cx, e.to_string()),
                },
                ClipboardEntry::ExternalPaths(external) => {
                    paths.extend(external.paths().iter().cloned());
                }
                ClipboardEntry::String(_) => {}
            }
        }
        for path in &paths {
            self.insert(&mention(path), cx);
        }
        !paths.is_empty()
    }

    fn menu(&self, cx: &gpui::App) -> Option<Menu> {
        if let Some(picker) = self.picker {
            let values: &[&str] = match picker {
                Picker::Model => &MODEL_CHOICES,
                Picker::Effort => &EFFORTS,
            };
            return Some(Menu {
                kind: MenuKind::Picker(picker),
                items: values
                    .iter()
                    .map(|v| (v.to_string(), String::new()))
                    .collect(),
            });
        }
        if self.history_search {
            let query = self.composer.read(cx).value().to_lowercase();
            let mut items: Vec<(String, String)> = Vec::new();
            for sent in self.timeline.sent() {
                if sent.to_lowercase().contains(&query) && !items.iter().any(|(s, _)| s == sent) {
                    items.push((sent.to_string(), String::new()));
                }
                if items.len() == HISTORY_RESULTS {
                    break;
                }
            }
            return Some(Menu {
                kind: MenuKind::History,
                items,
            });
        }
        let trigger = completions::trigger(&self.composer.read(cx).text_before_caret())?;
        if self.dismissed.as_ref() == Some(&trigger) {
            return None;
        }
        let index = self.index.as_ref()?;
        let found = match &trigger {
            Trigger::File(q) => index.files(q),
            Trigger::Command(q) => index.commands(q),
        };
        (!found.is_empty()).then(|| Menu {
            items: found
                .into_iter()
                .map(|c| (format!("{}{}", trigger.sigil(), c.value), c.detail))
                .collect(),
            kind: MenuKind::Completion(trigger),
        })
    }

    fn accept(&mut self, at: usize, cx: &mut Context<Self>) {
        let Some(menu) = self.menu(cx) else {
            return;
        };
        let Some((value, _)) = menu.items.get(at.min(menu.items.len().saturating_sub(1))) else {
            return;
        };
        match menu.kind {
            MenuKind::Completion(trigger) => {
                let end = if value.ends_with('/') { "" } else { " " };
                let text = format!("{value}{end}");
                self.composer.update(cx, |c, cx| {
                    c.replace_before_caret(trigger.token_len(), &text, cx)
                });
            }
            MenuKind::History => {
                self.composer.update(cx, |c, cx| c.set_text(value, cx));
                self.history_search = false;
            }
            MenuKind::Picker(picker) => {
                let command = match picker {
                    Picker::Model => format!("/model {value}"),
                    Picker::Effort => format!("/effort {value}"),
                };
                self.picker = None;
                self.submit_text(&command, cx);
            }
        }
        cx.notify();
    }

    pub(super) fn toggle_picker(&mut self, picker: Picker, cx: &mut Context<Self>) {
        self.picker = (self.picker != Some(picker)).then_some(picker);
        self.menu_sel = 0;
        cx.notify();
    }

    pub(super) fn search_history(&mut self, cx: &mut Context<Self>) {
        self.history_search = !self.history_search;
        self.menu_sel = 0;
        cx.notify();
    }

    fn recall(&mut self, older: bool, cx: &mut Context<Self>) {
        let sent: Vec<&str> = self.timeline.sent().collect();
        let text = match (self.history, older) {
            (None, true) => sent.first().map(|t| (0, *t)),
            (Some(i), true) => sent.get(i + 1).map(|t| (i + 1, *t)),
            (Some(0), false) | (None, false) => None,
            (Some(i), false) => sent.get(i - 1).map(|t| (i - 1, *t)),
        };
        let (pos, text) = match text {
            Some((i, t)) => (Some(i), t.to_string()),
            None if !older => (None, String::new()),
            None => return,
        };
        self.composer.update(cx, |c, cx| c.set_text(&text, cx));
        self.history = pos;
    }

    fn on_composer_key(&mut self, key: &str, shift: bool, cx: &mut Context<Self>) -> bool {
        if let Some(menu) = self.menu(cx) {
            let n = menu.items.len().max(1);
            match key {
                "down" => self.menu_sel = (self.menu_sel + 1) % n,
                "up" => self.menu_sel = (self.menu_sel + n - 1) % n,
                "tab" | "enter" if !shift && !menu.items.is_empty() => {
                    self.accept(self.menu_sel, cx)
                }
                "escape" => match menu.kind {
                    MenuKind::Completion(trigger) => self.dismissed = Some(trigger),
                    MenuKind::History => self.history_search = false,
                    MenuKind::Picker(_) => self.picker = None,
                },
                _ => return false,
            }
            cx.notify();
            return true;
        }
        let (empty, first, last) = {
            let c = self.composer.read(cx);
            (
                c.is_empty(),
                c.caret_on_first_line(),
                c.caret_on_last_line(),
            )
        };
        match key {
            "tab" if shift => self.cycle_mode(cx),
            "up" if first && (empty || self.history.is_some()) => self.recall(true, cx),
            "down" if last && self.history.is_some() => self.recall(false, cx),
            _ => return false,
        }
        true
    }

    fn cycle_mode(&mut self, cx: &mut Context<Self>) {
        self.terminal.update(cx, |t, _| t.send(b"\x1b[Z"));
    }

    pub(super) fn capture_key(&mut self, event: &KeyDownEvent, cx: &mut Context<Self>) {
        let ks = &event.keystroke;
        let chord = ks.modifiers.control || ks.modifiers.platform;
        if chord
            && ks.key == "c"
            && !self.composer.read(cx).has_selection()
            && let Some(text) = self.selection.text()
        {
            cx.write_to_clipboard(ClipboardItem::new_string(text));
            cx.stop_propagation();
            return;
        }
        if chord && !ks.modifiers.shift && ks.key == "v" && self.paste_attachment(cx) {
            cx.stop_propagation();
            return;
        }
        let plain = !ks.modifiers.control && !ks.modifiers.alt;
        if plain && self.on_composer_key(&ks.key, ks.modifiers.shift, cx) {
            cx.stop_propagation();
        }
    }

    /// Something in the terminal is waiting for keys, so typed text would answer it.
    pub(super) fn blocked(&self, cx: &gpui::App) -> bool {
        !self.live.read(cx).requests.is_empty()
            || self.prompt.is_some()
            || self.screen_dialog
            || (self.timeline.open_question().is_some()
                && self.status(cx) == SessionStatus::NeedsInput)
    }

    fn submit_text(&mut self, text: &str, cx: &mut Context<Self>) -> bool {
        if self.status(cx) == SessionStatus::Exited {
            return false;
        }
        if self.blocked(cx) {
            self.refused = true;
            self.follow_tail();
            cx.notify();
            return false;
        }
        let id = self.session_id.clone();
        self.stores
            .sessions
            .update(cx, |s, cx| s.submit(&id, text, cx));
        self.follow_tail();
        cx.notify();
        true
    }

    pub(super) fn send(&mut self, cx: &mut Context<Self>) {
        let text = self.composer.read(cx).value();
        let mut text = text.trim().to_string();
        if text
            .rsplit(char::is_whitespace)
            .next()
            .is_some_and(|w| w.starts_with('@'))
        {
            text.push(' ');
        }
        if text.trim().is_empty() || !self.submit_text(&text, cx) {
            return;
        }
        self.composer.update(cx, |c, cx| c.set_value("", cx));
        self.save_draft(cx);
        self.history = None;
    }

    pub(super) fn save_draft(&mut self, cx: &mut Context<Self>) {
        let draft = self.composer.read(cx).value();
        self.live.update(cx, |live, _| live.draft = draft);
    }

    pub(super) fn type_into_terminal(&mut self, bytes: &'static [u8], cx: &mut Context<Self>) {
        self.terminal.update(cx, |t, _| t.send(bytes));
        self.prompt = None;
        cx.notify();
    }

    pub(super) fn interrupt(&mut self, cx: &mut Context<Self>) {
        if self.status(cx) == SessionStatus::Working {
            self.type_into_terminal(ESC, cx);
        }
    }

    /// Up pulls every queued message back into Claude Code's input, which is then emptied and
    /// its text put in the composer.
    fn take_back(&mut self, cx: &mut Context<Self>) {
        let mut text = self.timeline.queued().join("\n");
        if text.is_empty() {
            return;
        }
        let draft = self.composer.read(cx).value();
        if !draft.trim().is_empty() {
            text = format!("{text}\n{draft}");
        }
        let lines = text.lines().count();
        self.terminal.update(cx, |t, _| {
            t.press("up");
        });
        self.composer.update(cx, |c, cx| c.set_text(&text, cx));
        self.save_draft(cx);
        let terminal = self.terminal.clone();
        cx.spawn(async move |_, cx| {
            cx.background_executor().timer(TAKE_BACK_DELAY).await;
            // Ctrl+E, then Ctrl+U once per line and once per line break.
            let mut clear = vec![0x05];
            clear.extend(std::iter::repeat_n(0x15, lines * 2 + 1));
            terminal.update(cx, |t, _| t.send(&clear));
        })
        .detach();
    }

    fn queued_chips(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        let queued = self.timeline.queued();
        if queued.is_empty() || self.status(cx) == SessionStatus::Exited {
            return None;
        }
        Some(
            div()
                .flex()
                .flex_wrap()
                .items_center()
                .gap(px(6.0))
                .text_size(theme::TEXT_SM)
                .child(
                    div()
                        .text_color(theme::text_muted())
                        .child(t("chat.queue.title")),
                )
                .children(queued.into_iter().map(|text| {
                    div()
                        .max_w(px(260.0))
                        .px(px(8.0))
                        .py(px(2.0))
                        .rounded_full()
                        .bg(theme::accent_soft())
                        .overflow_hidden()
                        .whitespace_nowrap()
                        .child(text.to_string())
                }))
                .child(small_button(
                    "queue-send",
                    t("chat.queue.send_now"),
                    cx.listener(|this, _, _, cx| this.interrupt(cx)),
                ))
                .child(small_button(
                    "queue-take-back",
                    t("chat.queue.take_back"),
                    cx.listener(|this, _, _, cx| this.take_back(cx)),
                ))
                .into_any_element(),
        )
    }

    fn status_bar(&self, cx: &mut Context<Self>) -> AnyElement {
        let mode = screen_mode(&self.terminal.read(cx).screen_text())
            .or(self.timeline.mode.as_deref())
            .unwrap_or("default")
            .to_string();
        let (model, effort) = match &self.timeline.model {
            Some((model, effort)) => (model.clone(), effort.clone()),
            None => (t("chat.bar.model"), None),
        };
        let used = self.timeline.context_tokens;
        let context = (used > 0).then(|| {
            // The timeline knows a resumed conversation before the usage store does.
            let usage = SessionUsage {
                context_tokens: used,
                model: self.timeline.model.as_ref().map(|(model, _)| model.clone()),
                reported_window: self.live.read(cx).context_window,
                compact_window: self
                    .stores
                    .usage
                    .read(cx)
                    .sessions
                    .get(&self.session_id)
                    .and_then(|u| u.compact_window),
                ..Default::default()
            };
            t_args(
                "chat.bar.context",
                &[
                    ("tokens", &short_count(used)),
                    ("limit", &short_count(usage.compacts_at())),
                    ("percent", &format!("{:.0}", usage.context_percent())),
                ],
            )
        });
        let turn_edits = self.timeline.turn_edits().count();
        div()
            .flex()
            .flex_wrap()
            .items_center()
            .gap(px(6.0))
            .text_size(theme::TEXT_XS)
            .text_color(theme::text_secondary())
            .child(small_button(
                "bar-mode",
                mode_label(&mode),
                cx.listener(|this, _, _, cx| this.cycle_mode(cx)),
            ))
            .child(small_button(
                "bar-model",
                model,
                cx.listener(|this, _, _, cx| this.toggle_picker(Picker::Model, cx)),
            ))
            .child(small_button(
                "bar-effort",
                effort.unwrap_or_else(|| t("chat.bar.effort")),
                cx.listener(|this, _, _, cx| this.toggle_picker(Picker::Effort, cx)),
            ))
            .children(context)
            .child(div().flex_1())
            .when(turn_edits > 0, |d| {
                d.child(small_button(
                    "bar-changes",
                    t("chat.changes.title"),
                    cx.listener(|this, _, _, cx| this.toggle_changes(cx)),
                ))
            })
            .child(small_button(
                "bar-terminal",
                t("chat.bar.terminal"),
                cx.listener(|this, _, window, cx| this.toggle_drawer(window, cx)),
            ))
            .child(small_button(
                "bar-commands",
                t("chat.palette.title"),
                cx.listener(|this, _, window, cx| this.open_palette(window, cx)),
            ))
            .into_any_element()
    }

    fn menu_view(&self, menu: Menu, bottom: f32, cx: &mut Context<Self>) -> AnyElement {
        let sel = self.menu_sel.min(menu.items.len().saturating_sub(1));
        let empty = menu.items.is_empty();
        div()
            .absolute()
            .left(px(12.0))
            .bottom(px(bottom))
            .w(px(520.0))
            .max_w_full()
            .flex()
            .flex_col()
            .p(px(4.0))
            .rounded(px(8.0))
            .border_1()
            .border_color(theme::border_strong())
            .bg(theme::bg_modal())
            .shadow(theme::shadow_float())
            .occlude()
            .when(empty, |d| {
                d.child(
                    div()
                        .px(px(8.0))
                        .py(px(5.0))
                        .text_size(theme::TEXT_SM)
                        .text_color(theme::text_muted())
                        .child(t("chat.history.none")),
                )
            })
            .children(
                menu.items
                    .into_iter()
                    .enumerate()
                    .map(|(i, (label, detail))| {
                        let row = div()
                            .id(("candidate", i))
                            .flex()
                            .items_center()
                            .gap(px(10.0))
                            .px(px(8.0))
                            .py(px(5.0))
                            .rounded(px(4.0))
                            .text_size(theme::TEXT_SM)
                            .cursor_pointer()
                            .on_click(cx.listener(move |this, _, window, cx| {
                                this.accept(i, cx);
                                this.focus_composer(window, cx);
                            }))
                            .child(
                                div()
                                    .min_w_0()
                                    .overflow_hidden()
                                    .whitespace_nowrap()
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .child(label.lines().next().unwrap_or_default().to_string()),
                            )
                            .child(
                                div()
                                    .flex_1()
                                    .min_w_0()
                                    .overflow_hidden()
                                    .whitespace_nowrap()
                                    .text_color(theme::text_muted())
                                    .child(detail),
                            );
                        if i == sel {
                            row.bg(theme::accent_soft())
                        } else {
                            row.hover(|s| s.bg(theme::hover_soft()))
                        }
                    }),
            )
            .into_any_element()
    }

    fn round_button(
        &self,
        id: &'static str,
        glyph: Icon,
        primary: bool,
        on_click: impl Fn(&mut Self, &mut Context<Self>) + 'static,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        div()
            .id(id)
            .size(px(28.0))
            .flex()
            .items_center()
            .justify_center()
            .rounded_full()
            .cursor_pointer()
            .bg(if primary {
                theme::accent()
            } else {
                theme::hover_soft()
            })
            .hover(|s| s.opacity(0.85))
            .on_click(cx.listener(move |this, _, _, cx| on_click(this, cx)))
            .child(icon(glyph, px(16.0)).text_color(if primary {
                theme::on_accent()
            } else {
                theme::text()
            }))
            .into_any_element()
    }

    pub(super) fn composer_area(&self, cx: &mut Context<Self>) -> AnyElement {
        let working = self.status(cx) == SessionStatus::Working;
        let (empty, rows, shell) = {
            let c = self.composer.read(cx);
            (c.is_empty(), c.rows(), c.value().starts_with('!'))
        };
        let height = TextArea::height_for_rows(rows.clamp(MIN_ROWS, MAX_ROWS)) + 2.0;
        let placeholder = empty.then(|| {
            div()
                .absolute()
                .top(px(10.0))
                .left(px(10.0))
                .text_size(theme::TEXT_MD)
                .text_color(theme::text_faint())
                .child(if self.history_search {
                    t("chat.history.placeholder")
                } else {
                    t("chat.placeholder")
                })
        });
        let note = if self.refused {
            Some((t("chat.blocked"), theme::warning()))
        } else if shell {
            Some((t("chat.shell_mode"), theme::warning()))
        } else {
            None
        };
        let buttons = div()
            .absolute()
            .right(px(8.0))
            .bottom(px(8.0))
            .flex()
            .gap(px(6.0))
            .when(working, |d| {
                d.child(self.round_button("chat-stop", Icon::Close, false, Self::interrupt, cx))
            })
            .child(self.round_button("chat-send", Icon::ArrowUp, true, Self::send, cx));
        let menu = self
            .menu(cx)
            .map(|menu| self.menu_view(menu, height + 56.0, cx));

        div()
            .relative()
            .flex()
            .flex_col()
            .gap(px(6.0))
            .p(px(12.0))
            .border_t_1()
            .border_color(theme::border_subtle())
            .children(self.queued_chips(cx))
            .children(note.map(|(text, color)| {
                div()
                    .text_size(theme::TEXT_SM)
                    .text_color(color)
                    .child(text)
            }))
            .child(
                div()
                    .relative()
                    .h(px(height))
                    .rounded(px(8.0))
                    .border_1()
                    .border_color(if shell {
                        theme::warning()
                    } else {
                        theme::border_strong()
                    })
                    .bg(theme::bg_panel())
                    .shadow(theme::shadow_raised())
                    .overflow_hidden()
                    .capture_key_down(
                        cx.listener(|this, e: &KeyDownEvent, _, cx| this.capture_key(e, cx)),
                    )
                    .on_key_down(cx.listener(|this, e: &KeyDownEvent, _, cx| {
                        if e.keystroke.key == "escape" {
                            this.interrupt(cx);
                        }
                    }))
                    .child(div().size_full().pr(px(76.0)).child(self.composer.clone()))
                    .children(placeholder)
                    .child(buttons),
            )
            .child(self.status_bar(cx))
            .children(menu)
            .into_any_element()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_mode_is_read_from_the_footer() {
        assert_eq!(
            screen_mode("x\n  ⏵⏵ accept edits on (shift+tab to cycle)"),
            Some("acceptEdits")
        );
        assert_eq!(screen_mode("  ? for shortcuts"), Some("default"));
        assert_eq!(screen_mode("plan mode on\n\na\nb\nc"), None);
    }

    #[test]
    fn paths_with_spaces_are_quoted() {
        assert_eq!(mention(Path::new("a b.png")), "\"a b.png\" ");
        assert_eq!(mention(Path::new("a.png")), "a.png ");
        assert_eq!(short_count(12_345), "12k");
    }
}
