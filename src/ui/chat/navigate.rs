use gpui::{
    AnyElement, Context, Entity, FontWeight, IntoElement, ListOffset, Subscription, Window, div,
    prelude::*, px,
};

use crate::backend::transcripts::ToolExtra;
use crate::i18n::{t, t_args};
use crate::runtime;
use crate::state::sessions;
use crate::ui::chat::ChatView;
use crate::ui::chat::timeline::{Entry, Row};
use crate::ui::chat::tools::diff_view;
use crate::ui::components::button::small_button;
use crate::ui::components::text_input::{TextInput, TextInputEvent};
use crate::ui::theme;
use crate::ui::toast;

pub(super) struct Find {
    input: Entity<TextInput>,
    matches: Vec<usize>,
    at: usize,
    _sub: Subscription,
}

pub(super) struct Palette {
    input: Entity<TextInput>,
    _sub: Subscription,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Command {
    Find,
    PreviousPrompt,
    NextPrompt,
    Latest,
    History,
    Terminal,
    Changes,
    Copy,
    Export,
    Fork,
}

const COMMANDS: [(Command, &str, &str); 10] = [
    (Command::Find, "chat.palette.find", "Ctrl+F"),
    (Command::PreviousPrompt, "chat.palette.previous", "Alt+↑"),
    (Command::NextPrompt, "chat.palette.next", "Alt+↓"),
    (Command::Latest, "chat.latest", ""),
    (Command::History, "chat.palette.history", "Ctrl+R"),
    (Command::Terminal, "chat.palette.terminal", ""),
    (Command::Changes, "chat.changes.title", ""),
    (Command::Copy, "chat.palette.copy_answer", ""),
    (Command::Export, "chat.palette.export", ""),
    (Command::Fork, "chat.palette.fork", ""),
];

fn matching_commands(query: &str) -> impl Iterator<Item = (Command, String, &'static str)> {
    let query = query.to_lowercase();
    COMMANDS
        .into_iter()
        .map(|(command, key, keys)| (command, t(key), keys))
        .filter(move |(_, label, _)| label.to_lowercase().contains(&query))
}

impl ChatView {
    fn row_of(&self, entry: usize) -> Option<usize> {
        self.rows.iter().position(|row| match row {
            Row::Entry(i) => *i == entry,
            Row::Group(start, end) => (*start..*end).contains(&entry),
            _ => false,
        })
    }

    fn scroll_to_row(&mut self, row: usize, cx: &mut Context<Self>) {
        self.list.scroll_to(ListOffset {
            item_ix: row,
            offset_in_item: px(0.0),
        });
        cx.notify();
    }

    pub(super) fn jump_prompt(&mut self, forward: bool, cx: &mut Context<Self>) {
        let top = self.list.logical_scroll_top().item_ix;
        let prompt = |row: &Row| matches!(row, Row::Entry(i) if matches!(self.timeline.entries[*i], Entry::User(_)));
        let mut rows = self
            .rows
            .iter()
            .enumerate()
            .filter(|(_, row)| prompt(row))
            .map(|(ix, _)| ix);
        let target = if forward {
            rows.find(|ix| *ix > top)
        } else {
            rows.take_while(|ix| *ix < top).last()
        };
        match target {
            Some(row) => self.scroll_to_row(row, cx),
            None if forward => {
                self.follow_tail();
                cx.notify();
            }
            None => {}
        }
    }

    pub(super) fn open_find(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.find.is_none() {
            let input = cx.new(|cx| TextInput::new(t("chat.find.placeholder"), cx));
            let sub = cx.subscribe_in(&input, window, |this, _, ev, window, cx| match ev {
                TextInputEvent::Changed => this.search(cx),
                TextInputEvent::Submit => this.step_match(false, cx),
                TextInputEvent::Cancel => this.close_find(window, cx),
            });
            self.find = Some(Find {
                input,
                matches: Vec::new(),
                at: 0,
                _sub: sub,
            });
        }
        if let Some(find) = &self.find {
            let handle = gpui::Focusable::focus_handle(find.input.read(cx), cx);
            window.focus(&handle, cx);
        }
        cx.notify();
    }

    fn close_find(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.find = None;
        self.focus_composer(window, cx);
        cx.notify();
    }

    fn search(&mut self, cx: &mut Context<Self>) {
        let Some(find) = &self.find else {
            return;
        };
        let query = find.input.read(cx).value().to_lowercase();
        let matches: Vec<usize> = if query.is_empty() {
            Vec::new()
        } else {
            (0..self.timeline.entries.len())
                .filter(|&i| self.timeline.text_of(i).to_lowercase().contains(&query))
                .collect()
        };
        if let Some(find) = &mut self.find {
            find.at = matches.len().saturating_sub(1);
            find.matches = matches;
        }
        self.show_match(cx);
    }

    fn step_match(&mut self, forward: bool, cx: &mut Context<Self>) {
        if let Some(find) = &mut self.find {
            let n = find.matches.len().max(1);
            find.at = (find.at + if forward { 1 } else { n - 1 }) % n;
        }
        self.show_match(cx);
    }

    pub(super) fn found(&self) -> Option<usize> {
        let find = self.find.as_ref()?;
        find.matches.get(find.at).copied()
    }

    fn show_match(&mut self, cx: &mut Context<Self>) {
        if let Some(row) = self.found().and_then(|e| self.row_of(e)) {
            self.scroll_to_row(row, cx);
        }
        cx.notify();
    }

    pub(super) fn find_bar(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        let find = self.find.as_ref()?;
        let count = if find.matches.is_empty() {
            t("chat.find.none")
        } else {
            format!("{}/{}", find.at + 1, find.matches.len())
        };
        Some(
            div()
                .flex()
                .items_center()
                .gap(px(8.0))
                .px(px(12.0))
                .py(px(6.0))
                .border_b_1()
                .border_color(theme::border_subtle())
                .text_size(theme::TEXT_SM)
                .child(div().flex_1().min_w_0().child(find.input.clone()))
                .child(div().text_color(theme::text_muted()).child(count))
                .child(small_button(
                    "find-older",
                    "↑",
                    cx.listener(|this, _, _, cx| this.step_match(false, cx)),
                ))
                .child(small_button(
                    "find-newer",
                    "↓",
                    cx.listener(|this, _, _, cx| this.step_match(true, cx)),
                ))
                .child(small_button(
                    "find-close",
                    t("common.close"),
                    cx.listener(|this, _, window, cx| this.close_find(window, cx)),
                ))
                .into_any_element(),
        )
    }

    pub(super) fn open_palette(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let input = cx.new(|cx| TextInput::new(t("chat.palette.placeholder"), cx));
        let sub = cx.subscribe_in(&input, window, |this, input, ev, window, cx| match ev {
            TextInputEvent::Changed => cx.notify(),
            TextInputEvent::Submit => {
                let first = matching_commands(input.read(cx).value()).next();
                if let Some((command, ..)) = first {
                    this.run_command(command, window, cx);
                }
            }
            TextInputEvent::Cancel => this.close_palette(window, cx),
        });
        let handle = gpui::Focusable::focus_handle(input.read(cx), cx);
        window.focus(&handle, cx);
        self.palette = Some(Palette { input, _sub: sub });
        cx.notify();
    }

    fn close_palette(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.palette = None;
        self.focus_composer(window, cx);
        cx.notify();
    }

    fn run_command(&mut self, command: Command, window: &mut Window, cx: &mut Context<Self>) {
        self.close_palette(window, cx);
        match command {
            Command::Find => self.open_find(window, cx),
            Command::PreviousPrompt => self.jump_prompt(false, cx),
            Command::NextPrompt => self.jump_prompt(true, cx),
            Command::Latest => self.follow_tail(),
            Command::History => self.search_history(cx),
            Command::Terminal => self.toggle_drawer(window, cx),
            Command::Changes => self.toggle_changes(cx),
            Command::Copy => self.copy_answer(cx),
            Command::Export => self.export(cx),
            Command::Fork => sessions::fork(&self.session_id, cx),
        }
        cx.notify();
    }

    pub(super) fn palette_view(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        let palette = self.palette.as_ref()?;
        let query = palette.input.read(cx).value().to_string();
        Some(
            div()
                .absolute()
                .top(px(12.0))
                .right(px(16.0))
                .w(px(360.0))
                .max_w_full()
                .flex()
                .flex_col()
                .gap(px(4.0))
                .p(px(8.0))
                .rounded(px(8.0))
                .border_1()
                .border_color(theme::border_strong())
                .bg(theme::bg_modal())
                .shadow(theme::shadow_float())
                .occlude()
                .text_size(theme::TEXT_SM)
                .child(palette.input.clone())
                .children(matching_commands(&query).enumerate().map(
                    |(i, (command, label, keys))| {
                        div()
                            .id(("palette", i))
                            .flex()
                            .justify_between()
                            .px(px(8.0))
                            .py(px(5.0))
                            .rounded(px(4.0))
                            .cursor_pointer()
                            .hover(|s| s.bg(theme::hover_soft()))
                            .on_click(cx.listener(move |this, _, window, cx| {
                                this.run_command(command, window, cx)
                            }))
                            .child(label)
                            .child(div().text_color(theme::text_muted()).child(keys))
                    },
                ))
                .into_any_element(),
        )
    }

    fn copy_answer(&mut self, cx: &mut Context<Self>) {
        let answer = self.timeline.entries.iter().rev().find_map(|e| match e {
            Entry::Assistant(text) => Some(text.clone()),
            _ => None,
        });
        if let Some(text) = answer {
            cx.write_to_clipboard(gpui::ClipboardItem::new_string(text));
        }
    }

    fn export(&mut self, cx: &mut Context<Self>) {
        let markdown = self.timeline.to_markdown();
        cx.spawn(async move |_, cx| {
            let written = runtime::run(async move {
                let file = rfd::AsyncFileDialog::new()
                    .set_file_name("conversation.md")
                    .save_file()
                    .await?;
                Some(std::fs::write(file.path(), markdown).map(|()| file.file_name()))
            })
            .await;
            cx.update(|cx| match written {
                Some(Ok(name)) => {
                    toast::success(cx, t_args("chat.export.done", &[("file", &name)]))
                }
                Some(Err(e)) => toast::error(cx, e.to_string()),
                None => {}
            });
        })
        .detach();
    }

    pub(super) fn toggle_changes(&mut self, cx: &mut Context<Self>) {
        self.changes_open = !self.changes_open;
        cx.notify();
    }

    pub(super) fn changes_panel(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        if !self.changes_open {
            return None;
        }
        let edits: Vec<AnyElement> = self
            .timeline
            .turn_edits()
            .map(|tool| {
                let diff = match &tool.extra {
                    Some(ToolExtra::Patch(lines)) => Some(diff_view(lines.iter())),
                    _ => None,
                };
                div()
                    .flex()
                    .flex_col()
                    .gap(px(4.0))
                    .child(
                        div()
                            .font_weight(FontWeight::SEMIBOLD)
                            .child(tool.summary.clone()),
                    )
                    .children(diff)
                    .into_any_element()
            })
            .collect();
        Some(
            div()
                .flex()
                .flex_col()
                .flex_none()
                .border_t_1()
                .border_color(theme::border_subtle())
                .text_size(theme::TEXT_SM)
                .child(
                    div()
                        .flex()
                        .justify_between()
                        .items_center()
                        .px(px(12.0))
                        .py(px(6.0))
                        .child(t("chat.changes.title"))
                        .child(small_button(
                            "changes-close",
                            t("common.close"),
                            cx.listener(|this, _, _, cx| this.toggle_changes(cx)),
                        )),
                )
                .child(
                    // Grows with its content up to the limit, so it is not pinned.
                    div()
                        .id("chat-changes")
                        .max_h(px(280.0))
                        .overflow_y_scroll()
                        .flex()
                        .flex_col()
                        .gap(px(10.0))
                        .px(px(12.0))
                        .pb(px(10.0))
                        .when(edits.is_empty(), |d| d.child(t("chat.changes.none")))
                        .children(edits),
                )
                .into_any_element(),
        )
    }

    /// Rewinding is Claude Code's own menu, driven by hand in the drawer. The message is put back
    /// in the composer to be changed.
    pub(super) fn edit_from_here(
        &mut self,
        text: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.blocked(cx) {
            self.refused = true;
            cx.notify();
            return;
        }
        self.composer.update(cx, |c, cx| c.set_text(text, cx));
        self.save_draft(cx);
        let id = self.session_id.clone();
        self.stores
            .sessions
            .update(cx, |s, cx| s.submit(&id, "/rewind", cx));
        self.show_drawer(window, cx);
    }
}
