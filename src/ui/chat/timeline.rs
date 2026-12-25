use serde_json::Value;

use crate::backend::transcripts::{ChatItem, QueueOp, ToolExtra};

const EXPLORING: [&str; 4] = ["Read", "Grep", "Glob", "LS"];
const EDITING: [&str; 4] = ["Edit", "Write", "MultiEdit", "NotebookEdit"];
pub(super) const SUBAGENT: [&str; 2] = ["Agent", "Task"];
pub(super) const ASK: &str = "AskUserQuestion";

pub(super) struct Tool {
    pub id: String,
    pub name: String,
    pub summary: String,
    pub input: String,
    pub result: Option<(String, bool)>,
    pub extra: Option<ToolExtra>,
}

impl Tool {
    pub fn args(&self) -> Value {
        serde_json::from_str(&self.input).unwrap_or_default()
    }

    fn file(&self) -> Option<String> {
        let args = self.args();
        ["file_path", "notebook_path"]
            .iter()
            .find_map(|k| args[*k].as_str().map(str::to_string))
    }

    fn explored(&self) -> bool {
        EXPLORING.contains(&self.name.as_str()) && matches!(self.result, Some((_, false)))
    }
}

pub(super) enum Entry {
    User(String),
    Assistant(String),
    Tool(Tool),
    Command {
        name: String,
        args: String,
    },
    Output {
        text: String,
        is_error: bool,
    },
    Turn {
        duration_ms: u64,
        files: Vec<String>,
    },
    Compacted,
    PrLink {
        number: u64,
        url: String,
    },
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) enum Row {
    Entry(usize),
    Group(usize, usize),
    Stream,
    Request(u64),
    Question(usize),
    Screen,
    Working,
    Exited,
    Empty,
}

#[derive(Default)]
pub(super) struct Timeline {
    pub entries: Vec<Entry>,
    queue: Vec<String>,
    pub mode: Option<String>,
    pub model: Option<(String, Option<String>)>,
    pub context_tokens: u64,
}

impl Timeline {
    pub fn apply(&mut self, item: ChatItem) -> Option<usize> {
        match item {
            ChatItem::User(text) => self.entries.push(Entry::User(text)),
            ChatItem::Assistant(text) => self.entries.push(Entry::Assistant(text)),
            ChatItem::ToolCall {
                id,
                name,
                summary,
                input,
            } => self.entries.push(Entry::Tool(Tool {
                id,
                name,
                summary,
                input,
                result: None,
                extra: None,
            })),
            ChatItem::ToolResult {
                id,
                text,
                is_error,
                extra,
            } => {
                let at = self
                    .entries
                    .iter()
                    .rposition(|e| matches!(e, Entry::Tool(t) if t.id == id))?;
                if let Entry::Tool(tool) = &mut self.entries[at] {
                    tool.result = Some((text, is_error));
                    tool.extra = extra;
                }
                return Some(at);
            }
            ChatItem::Command { name, args } => {
                self.entries.push(Entry::Command { name, args });
            }
            ChatItem::CommandOutput { text, is_error } => {
                self.entries.push(Entry::Output { text, is_error });
            }
            ChatItem::Queue(op) => self.apply_queue(op),
            ChatItem::TurnDuration(duration_ms) => {
                let files = self.turn_files();
                self.entries.push(Entry::Turn { duration_ms, files });
            }
            ChatItem::Compacted => self.entries.push(Entry::Compacted),
            ChatItem::Mode(mode) => self.mode = Some(mode),
            ChatItem::Usage {
                model,
                effort,
                context_tokens,
            } => {
                self.model = Some((model, effort));
                self.context_tokens = context_tokens;
            }
            ChatItem::PrLink { number, url } => {
                // Claude Code records the link again on later turns.
                let known = self
                    .entries
                    .iter()
                    .any(|e| matches!(e, Entry::PrLink { url: u, .. } if *u == url));
                if !known {
                    self.entries.push(Entry::PrLink { number, url });
                }
            }
        }
        None
    }

    fn apply_queue(&mut self, op: QueueOp) {
        match op {
            QueueOp::Add(text) => self.queue.push(text),
            QueueOp::TakeFirst => {
                if !self.queue.is_empty() {
                    self.queue.remove(0);
                }
            }
            QueueOp::Remove(text) => {
                if let Some(at) = self.queue.iter().position(|q| *q == text) {
                    self.queue.remove(at);
                }
            }
            QueueOp::Clear => self.queue.clear(),
        }
    }

    /// The messages the user queued. Agent and task notices share the queue and are left out.
    pub fn queued(&self) -> Vec<&str> {
        self.queue
            .iter()
            .map(|q| q.trim())
            .filter(|q| !q.is_empty() && !q.starts_with('<'))
            .collect()
    }

    /// Where the latest turn that used a tool starts. A finished turn stays the latest one until
    /// the next begins.
    fn turn_start(&self) -> usize {
        let mut tools = false;
        for (ix, entry) in self.entries.iter().enumerate().rev() {
            match entry {
                Entry::Tool(_) => tools = true,
                Entry::User(_) => return ix,
                Entry::Turn { .. } if tools => return ix,
                _ => {}
            }
        }
        0
    }

    pub fn turn_edits(&self) -> impl Iterator<Item = &Tool> {
        self.entries[self.turn_start()..]
            .iter()
            .filter_map(|e| match e {
                Entry::Tool(t) if EDITING.contains(&t.name.as_str()) => Some(t),
                _ => None,
            })
            .filter(|t| matches!(t.result, Some((_, false))))
    }

    fn turn_files(&self) -> Vec<String> {
        let mut files: Vec<String> = Vec::new();
        for file in self.turn_edits().filter_map(Tool::file) {
            if !files.contains(&file) {
                files.push(file);
            }
        }
        files
    }

    pub fn entry_rows(&self) -> Vec<Row> {
        let mut rows = Vec::new();
        let explored = |i: usize| matches!(&self.entries[i], Entry::Tool(t) if t.explored());
        let mut at = 0;
        while at < self.entries.len() {
            let mut end = at;
            while end < self.entries.len() && explored(end) {
                end += 1;
            }
            if end - at > 1 {
                rows.push(Row::Group(at, end));
                at = end;
            } else {
                rows.push(Row::Entry(at));
                at += 1;
            }
        }
        rows
    }

    pub fn open_question(&self) -> Option<usize> {
        self.entries
            .iter()
            .rposition(|e| matches!(e, Entry::Tool(t) if t.name == ASK && t.result.is_none()))
    }

    pub fn sent(&self) -> impl Iterator<Item = &str> {
        self.entries.iter().rev().filter_map(|e| match e {
            Entry::User(text) => Some(text.as_str()),
            _ => None,
        })
    }

    pub fn text_of(&self, ix: usize) -> String {
        match &self.entries[ix] {
            Entry::User(text) | Entry::Assistant(text) | Entry::Output { text, .. } => text.clone(),
            Entry::Tool(t) => format!("{} {}", t.name, t.summary),
            Entry::Command { name, args } => format!("{name} {args}"),
            Entry::Turn { files, .. } => files.join(" "),
            Entry::Compacted => String::new(),
            Entry::PrLink { url, .. } => url.clone(),
        }
    }

    pub fn to_markdown(&self) -> String {
        let mut out = String::new();
        for entry in &self.entries {
            let block = match entry {
                Entry::User(text) => format!("## User\n\n{text}"),
                Entry::Assistant(text) => format!("## Claude\n\n{text}"),
                Entry::Tool(t) => format!("- **{}** `{}`", t.name, t.summary.replace('`', "'")),
                Entry::Command { name, args } => {
                    format!("`{}`", format!("{name} {args}").trim())
                }
                Entry::Output { text, .. } => format!("```\n{text}\n```"),
                Entry::PrLink { url, .. } => url.clone(),
                Entry::Turn { .. } | Entry::Compacted => continue,
            };
            out.push_str(&block);
            out.push_str("\n\n");
        }
        out
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn call(t: &mut Timeline, id: &str, name: &str, ok: bool) {
        t.apply(ChatItem::ToolCall {
            id: id.into(),
            name: name.into(),
            summary: String::new(),
            input: format!(r#"{{"file_path":"{id}.rs"}}"#),
        });
        t.apply(ChatItem::ToolResult {
            id: id.into(),
            text: String::new(),
            is_error: !ok,
            extra: None,
        });
    }

    #[test]
    fn consecutive_reads_share_a_row() {
        let mut t = Timeline::default();
        t.apply(ChatItem::User("go".into()));
        call(&mut t, "a", "Read", true);
        call(&mut t, "b", "Grep", true);
        call(&mut t, "c", "Bash", true);
        call(&mut t, "d", "Read", true);
        assert_eq!(
            t.entry_rows(),
            [
                Row::Entry(0),
                Row::Group(1, 3),
                Row::Entry(3),
                Row::Entry(4)
            ]
        );
    }

    #[test]
    fn a_turn_lists_each_edited_file_once() {
        let mut t = Timeline::default();
        t.apply(ChatItem::User("one".into()));
        call(&mut t, "old", "Edit", true);
        t.apply(ChatItem::User("two".into()));
        call(&mut t, "a", "Edit", true);
        call(&mut t, "a", "Write", true);
        call(&mut t, "failed", "Edit", false);
        t.apply(ChatItem::TurnDuration(5));
        let Some(Entry::Turn { files, .. }) = t.entries.last() else {
            panic!("no turn");
        };
        assert_eq!(files, &["a.rs"]);
        assert_eq!(t.turn_edits().count(), 2, "still there once the turn ended");
        t.apply(ChatItem::User("three".into()));
        assert_eq!(t.turn_edits().count(), 0);
    }

    #[test]
    fn the_queue_follows_its_operations() {
        let mut t = Timeline::default();
        for text in ["<task-notification>", "one", "two", "three"] {
            t.apply(ChatItem::Queue(QueueOp::Add(text.into())));
        }
        assert_eq!(t.queued(), ["one", "two", "three"]);
        t.apply(ChatItem::Queue(QueueOp::TakeFirst));
        t.apply(ChatItem::Queue(QueueOp::TakeFirst));
        t.apply(ChatItem::Queue(QueueOp::Remove("three".into())));
        assert_eq!(t.queued(), ["two"]);
        t.apply(ChatItem::Queue(QueueOp::Clear));
        assert!(t.queued().is_empty());
    }
}
