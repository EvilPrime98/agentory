//! Claude Code's own session transcripts (`~/.claude/projects/<project>/<uuid>.jsonl`), read-only,
//! plus the sidecar that holds the titles the user gave them in Agentory.
//!
//! Only the head and the tail of each file are parsed; the message count is a streaming newline
//! count. Results are cached by path and mtime so later visits skip unchanged files.

use std::collections::{HashMap, HashSet};
use std::fs::{self, File};
use std::io::{Read, Seek, SeekFrom};
use std::path::{Path, PathBuf};
use std::sync::{Mutex, OnceLock};

use serde_json::Value;

use crate::backend::git::{DiffLine, LineKind};

/// How much of each end of a transcript is parsed.
const WINDOW: u64 = 64 * 1024;
const MAX_TITLE_CHARS: usize = 80;

/// One session found on disk.
#[derive(Debug, Clone, PartialEq)]
pub struct SessionMeta {
    /// Claude's session id: the file stem, as `claude --resume` takes it.
    pub id: String,
    /// Where the session ran. `None` when the transcript never recorded it.
    pub cwd: Option<PathBuf>,
    pub title: String,
    /// The first real user prompt (searched together with the title).
    pub first_prompt: String,
    pub modified_ms: i64,
    pub messages: usize,
}

/// What the head and tail of a transcript say.
#[derive(Debug, Default, PartialEq)]
struct Parsed {
    /// Claude's custom title or summary; the newest one wins.
    title: Option<String>,
    first_prompt: Option<String>,
    cwd: Option<String>,
}

fn truncate(text: &str, max: usize) -> String {
    let one_line = text.split_whitespace().collect::<Vec<_>>().join(" ");
    let mut chars = one_line.chars();
    let head: String = chars.by_ref().take(max).collect();
    if chars.next().is_some() {
        format!("{}…", head.trim_end())
    } else {
        head
    }
}

/// The prompt text of a `user` entry, `None` for tool results, meta entries and the
/// `<command-…>` / `<local-command-…>` wrappers Claude writes around slash commands.
fn prompt_text(entry: &Value) -> Option<String> {
    if entry.get("isMeta").and_then(Value::as_bool) == Some(true) {
        return None;
    }
    let content = entry.pointer("/message/content")?;
    let text = match content {
        Value::String(s) => s.clone(),
        Value::Array(blocks) => blocks
            .iter()
            .filter(|b| b.get("type").and_then(Value::as_str) == Some("text"))
            .filter_map(|b| b.get("text").and_then(Value::as_str))
            .collect::<Vec<_>>()
            .join(" "),
        _ => return None,
    };
    let text = text.trim();
    (!text.is_empty() && !text.starts_with('<')).then(|| text.to_string())
}

/// Fold the JSON lines of `chunk` into `out`. Corrupt lines, and the partial line a window can
/// start in the middle of, are skipped.
fn parse_chunk(chunk: &str, out: &mut Parsed) {
    for line in chunk.lines() {
        let Ok(entry) = serde_json::from_str::<Value>(line) else {
            continue;
        };
        if out.cwd.is_none() {
            out.cwd = entry
                .get("cwd")
                .and_then(Value::as_str)
                .filter(|c| !c.is_empty())
                .map(str::to_string);
        }
        match entry.get("type").and_then(Value::as_str) {
            Some("custom-title") => {
                if let Some(t) = entry.get("customTitle").and_then(Value::as_str) {
                    out.title = Some(t.to_string());
                }
            }
            Some("summary") => {
                // A custom title outranks a summary, whatever the order in the file.
                if out.title.is_none() {
                    out.title = entry
                        .get("summary")
                        .and_then(Value::as_str)
                        .map(str::to_string);
                }
            }
            Some("user") if out.first_prompt.is_none() => out.first_prompt = prompt_text(&entry),
            _ => {}
        }
    }
}

/// Parse the head and the tail text of a transcript. The tail comes first-class for titles
/// because Claude appends summaries and renames at the end.
fn parse_ends(head: &str, tail: &str) -> Parsed {
    let mut out = Parsed::default();
    parse_chunk(head, &mut out);
    let mut tail_parsed = Parsed::default();
    // Drop the first line of a tail window: it usually starts mid-line.
    let tail = tail.split_once('\n').map_or("", |(_, rest)| rest);
    parse_chunk(tail, &mut tail_parsed);
    Parsed {
        title: tail_parsed.title.or(out.title),
        first_prompt: out.first_prompt.or(tail_parsed.first_prompt),
        cwd: out.cwd.or(tail_parsed.cwd),
    }
}

fn read_window(file: &mut File, from: u64, len: u64) -> String {
    let mut buf = Vec::new();
    if file.seek(SeekFrom::Start(from)).is_ok() {
        let _ = file.take(len).read_to_end(&mut buf);
    }
    String::from_utf8_lossy(&buf).into_owned()
}

/// Newlines in the file, streamed in blocks.
fn count_lines(file: &mut File) -> usize {
    let mut buf = vec![0u8; 256 * 1024];
    let mut lines = 0;
    let mut last = b'\n';
    if file.seek(SeekFrom::Start(0)).is_err() {
        return 0;
    }
    while let Ok(n) = file.read(&mut buf) {
        if n == 0 {
            break;
        }
        lines += buf[..n].iter().filter(|&&b| b == b'\n').count();
        last = buf[n - 1];
    }
    // A last line without a trailing newline still counts.
    lines + usize::from(last != b'\n')
}

fn mtime_ms(meta: &fs::Metadata) -> i64 {
    meta.modified()
        .ok()
        .and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok())
        .map_or(0, |d| d.as_millis() as i64)
}

fn read_meta(path: &Path, modified_ms: i64) -> Option<SessionMeta> {
    let id = path.file_stem()?.to_str()?.to_string();
    let mut file = File::open(path).ok()?;
    let size = file.metadata().ok()?.len();
    let head = read_window(&mut file, 0, WINDOW);
    let tail = if size > WINDOW {
        read_window(&mut file, size - WINDOW, WINDOW)
    } else {
        String::new()
    };
    let parsed = parse_ends(&head, &tail);
    let messages = count_lines(&mut file);
    let first_prompt = parsed.first_prompt.unwrap_or_default();
    let title = parsed
        .title
        .map(|t| truncate(&t, MAX_TITLE_CHARS))
        .filter(|t| !t.is_empty())
        .unwrap_or_else(|| truncate(&first_prompt, MAX_TITLE_CHARS));
    Some(SessionMeta {
        id,
        cwd: parsed.cwd.map(PathBuf::from),
        title,
        first_prompt: truncate(&first_prompt, 400),
        modified_ms,
        messages,
    })
}

/// Claude's data folder: `SPM_CLAUDE_DIR` (as the rest of the app honours it) or `~/.claude`.
pub(crate) fn claude_dir() -> Option<PathBuf> {
    std::env::var_os("SPM_CLAUDE_DIR")
        .map(PathBuf::from)
        .or_else(|| dirs::home_dir().map(|h| h.join(".claude")))
}

/// A transcript file with its mtime.
#[derive(Debug, Clone)]
pub struct Entry {
    path: PathBuf,
    modified_ms: i64,
}

/// Every `*.jsonl` of every project folder, newest first. Cheap: no file is opened.
pub fn list() -> Vec<Entry> {
    let Some(root) = claude_dir().map(|d| d.join("projects")) else {
        return Vec::new();
    };
    let mut out = Vec::new();
    for dir in fs::read_dir(root).into_iter().flatten().flatten() {
        for file in fs::read_dir(dir.path()).into_iter().flatten().flatten() {
            let path = file.path();
            if path.extension().is_none_or(|e| e != "jsonl") {
                continue;
            }
            if let Ok(meta) = file.metadata() {
                out.push(Entry {
                    path,
                    modified_ms: mtime_ms(&meta),
                });
            }
        }
    }
    out.sort_by_key(|e| std::cmp::Reverse(e.modified_ms));
    out
}

type Cache = Mutex<HashMap<PathBuf, (i64, Option<SessionMeta>)>>;

fn cache() -> &'static Cache {
    static C: OnceLock<Cache> = OnceLock::new();
    C.get_or_init(Default::default)
}

/// The metadata of `entries`, from the cache when the mtime is unchanged. Unreadable files and
/// empty transcripts (no message at all) are left out.
pub fn load(entries: &[Entry]) -> Vec<SessionMeta> {
    entries
        .iter()
        .filter_map(|e| {
            let cached = cache()
                .lock()
                .ok()
                .and_then(|c| c.get(&e.path).filter(|(m, _)| *m == e.modified_ms).cloned());
            let meta = match cached {
                Some((_, meta)) => meta,
                None => {
                    let meta = read_meta(&e.path, e.modified_ms);
                    if let Ok(mut c) = cache().lock() {
                        c.insert(e.path.clone(), (e.modified_ms, meta.clone()));
                    }
                    meta
                }
            };
            meta.filter(|m| m.messages > 0)
        })
        .collect()
}

/// Whether two paths name the same folder, ignoring case and separator style (Windows).
pub fn same_dir(a: &Path, b: &Path) -> bool {
    let norm = |p: &Path| {
        p.to_string_lossy()
            .replace('\\', "/")
            .trim_end_matches('/')
            .to_lowercase()
    };
    norm(a) == norm(b)
}

/// Relative age for a card: `(unit, n)` with unit one of `now`, `minute`, `hour`, `day`, `month`.
pub fn age(modified_ms: i64, now_ms: i64) -> (&'static str, i64) {
    let secs = ((now_ms - modified_ms) / 1000).max(0);
    match secs {
        0..=59 => ("now", 0),
        60..=3599 => ("minute", secs / 60),
        3600..=86_399 => ("hour", secs / 3600),
        86_400..=2_591_999 => ("day", secs / 86_400),
        _ => ("month", secs / 2_592_000),
    }
}

#[derive(Debug, Clone, PartialEq)]
pub enum ChatItem {
    User(String),
    Assistant(String),
    ToolCall {
        id: String,
        name: String,
        summary: String,
        input: String,
    },
    ToolResult {
        id: String,
        text: String,
        is_error: bool,
        extra: Option<ToolExtra>,
    },
    Command {
        name: String,
        args: String,
    },
    CommandOutput {
        text: String,
        is_error: bool,
    },
    Queue(QueueOp),
    TurnDuration(u64),
    Compacted,
    Mode(String),
    Usage {
        model: String,
        effort: Option<String>,
        context_tokens: u64,
    },
    PrLink {
        number: u64,
        url: String,
    },
}

#[derive(Debug, Clone, PartialEq)]
pub enum ToolExtra {
    Patch(Vec<DiffLine>),
    Shell {
        stdout: String,
        stderr: String,
        interrupted: bool,
    },
}

#[derive(Debug, Clone, PartialEq)]
pub enum QueueOp {
    Add(String),
    TakeFirst,
    Remove(String),
    Clear,
}

const MAX_TOOL_TEXT: usize = 20_000;
const MAX_PATCH_LINES: usize = 400;

fn tool_summary(input: &Value) -> String {
    const KEYS: [&str; 7] = [
        "command",
        "file_path",
        "path",
        "pattern",
        "description",
        "url",
        "query",
    ];
    let found = KEYS
        .iter()
        .find_map(|k| input.get(*k).and_then(Value::as_str))
        .or_else(|| input.as_object()?.values().find_map(Value::as_str));
    truncate(found.unwrap_or(""), 120)
}

fn clip(text: &str) -> String {
    if text.len() <= MAX_TOOL_TEXT {
        return text.to_string();
    }
    let mut end = MAX_TOOL_TEXT;
    while !text.is_char_boundary(end) {
        end -= 1;
    }
    format!("{}…", &text[..end])
}

fn result_text(content: Option<&Value>) -> String {
    match content {
        Some(Value::String(s)) => s.clone(),
        Some(Value::Array(blocks)) => blocks
            .iter()
            .filter_map(|b| b.get("text").and_then(Value::as_str))
            .collect::<Vec<_>>()
            .join("\n"),
        _ => String::new(),
    }
}

pub fn parse_chat_line(line: &str) -> Vec<ChatItem> {
    let Ok(entry) = serde_json::from_str::<Value>(line) else {
        return Vec::new();
    };
    if entry.get("isSidechain").and_then(Value::as_bool) == Some(true) {
        return Vec::new();
    }
    parse_entry(&entry)
}

fn str_at<'a>(value: &'a Value, pointer: &str) -> &'a str {
    value
        .pointer(pointer)
        .and_then(Value::as_str)
        .unwrap_or_default()
}

fn parse_entry(entry: &Value) -> Vec<ChatItem> {
    match str_at(entry, "/type") {
        "user" => user_items(entry),
        "assistant" => assistant_items(entry),
        "system" => match str_at(entry, "/subtype") {
            "turn_duration" => entry
                .get("durationMs")
                .and_then(Value::as_u64)
                .map(ChatItem::TurnDuration)
                .into_iter()
                .collect(),
            "compact_boundary" => vec![ChatItem::Compacted],
            "local_command" => command_items(str_at(entry, "/content")),
            _ => Vec::new(),
        },
        "queue-operation" => {
            let content = || str_at(entry, "/content").to_string();
            let op = match str_at(entry, "/operation") {
                "enqueue" => QueueOp::Add(content()),
                "dequeue" => QueueOp::TakeFirst,
                "remove" => QueueOp::Remove(content()),
                "popAll" => QueueOp::Clear,
                _ => return Vec::new(),
            };
            vec![ChatItem::Queue(op)]
        }
        "attachment" if str_at(entry, "/attachment/type") == "queued_command" => {
            let text = result_text(entry.pointer("/attachment/prompt"));
            let text = text.trim();
            let typed = str_at(entry, "/attachment/commandMode") == "prompt"
                && !text.is_empty()
                && !text.starts_with('<');
            typed
                .then(|| ChatItem::User(text.to_string()))
                .into_iter()
                .collect()
        }
        "permission-mode" => vec![ChatItem::Mode(str_at(entry, "/permissionMode").to_string())],
        "pr-link" => entry
            .get("prNumber")
            .and_then(Value::as_u64)
            .map(|number| ChatItem::PrLink {
                number,
                url: str_at(entry, "/prUrl").to_string(),
            })
            .into_iter()
            .collect(),
        _ => Vec::new(),
    }
}

fn tag<'a>(text: &'a str, name: &str) -> Option<&'a str> {
    let (_, rest) = text.split_once(&format!("<{name}>"))?;
    rest.split_once(&format!("</{name}>")).map(|(body, _)| body)
}

fn strip_ansi(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut chars = text.chars();
    while let Some(c) = chars.next() {
        if c != '\x1b' {
            out.push(c);
        } else if chars.next() == Some('[') {
            for c in chars.by_ref() {
                if ('@'..='~').contains(&c) {
                    break;
                }
            }
        }
    }
    out
}

/// The wrappers Claude writes around slash and shell-mode commands and their output.
fn command_items(text: &str) -> Vec<ChatItem> {
    let text = text.trim();
    if !text.starts_with('<') {
        return Vec::new();
    }
    if let Some(name) = tag(text, "command-name") {
        return vec![ChatItem::Command {
            name: name.trim().to_string(),
            args: tag(text, "command-args")
                .unwrap_or_default()
                .trim()
                .to_string(),
        }];
    }
    if let Some(command) = tag(text, "bash-input") {
        return vec![ChatItem::Command {
            name: "!".into(),
            args: command.trim().to_string(),
        }];
    }
    [
        ("local-command-stdout", false),
        ("local-command-stderr", true),
        ("bash-stdout", false),
        ("bash-stderr", true),
    ]
    .into_iter()
    .filter_map(|(name, is_error)| {
        let body = strip_ansi(tag(text, name)?);
        let body = body.trim();
        (!body.is_empty()).then(|| ChatItem::CommandOutput {
            text: clip(body),
            is_error,
        })
    })
    .collect()
}

fn patch_lines(result: &Value) -> Vec<DiffLine> {
    let line = |kind, old, new, text: &str| DiffLine {
        kind,
        old,
        new,
        text: text.to_string(),
    };
    let mut out = Vec::new();
    for hunk in result["structuredPatch"].as_array().into_iter().flatten() {
        let at = |key: &str| hunk[key].as_u64().unwrap_or_default() as u32;
        let (mut old, mut new) = (at("oldStart"), at("newStart"));
        let header = format!("@@ -{old},{} +{new},{} @@", at("oldLines"), at("newLines"));
        out.push(line(LineKind::Hunk, None, None, &header));
        for raw in hunk["lines"].as_array().into_iter().flatten() {
            let raw = raw.as_str().unwrap_or_default();
            let body = raw.get(1..).unwrap_or_default();
            match raw.chars().next() {
                Some('+') => {
                    out.push(line(LineKind::Add, None, Some(new), body));
                    new += 1;
                }
                Some('-') => {
                    out.push(line(LineKind::Del, Some(old), None, body));
                    old += 1;
                }
                Some('\\') => out.push(line(LineKind::Note, None, None, raw)),
                _ => {
                    out.push(line(LineKind::Context, Some(old), Some(new), body));
                    old += 1;
                    new += 1;
                }
            }
        }
    }
    if out.is_empty() && result["type"] == "create" {
        let content = result["content"].as_str().unwrap_or_default();
        out.extend(
            content
                .lines()
                .zip(1..)
                .map(|(text, n)| line(LineKind::Add, None, Some(n), text)),
        );
    }
    out.truncate(MAX_PATCH_LINES);
    out
}

fn tool_extra(result: &Value) -> Option<ToolExtra> {
    if result.get("structuredPatch").is_some() {
        let lines = patch_lines(result);
        return (!lines.is_empty()).then_some(ToolExtra::Patch(lines));
    }
    let stdout = result.get("stdout")?.as_str()?;
    Some(ToolExtra::Shell {
        stdout: clip(&strip_ansi(stdout)),
        stderr: clip(&strip_ansi(str_at(result, "/stderr"))),
        interrupted: result["interrupted"] == true,
    })
}

fn user_items(entry: &Value) -> Vec<ChatItem> {
    let mut out = Vec::new();
    let content = entry.pointer("/message/content");
    if let Some(blocks) = content.and_then(Value::as_array) {
        for b in blocks {
            if str_at(b, "/type") == "tool_result" {
                out.push(ChatItem::ToolResult {
                    id: str_at(b, "/tool_use_id").to_string(),
                    text: clip(&result_text(b.get("content"))),
                    is_error: b.get("is_error").and_then(Value::as_bool) == Some(true),
                    extra: entry.get("toolUseResult").and_then(tool_extra),
                });
            }
        }
    }
    if entry["isMeta"] == true || entry["isCompactSummary"] == true {
        return out;
    }
    if let Some(text) = prompt_text(entry) {
        out.push(ChatItem::User(text));
    } else if let Some(text) = content.and_then(Value::as_str) {
        out.extend(command_items(text));
    }
    out
}

fn assistant_items(entry: &Value) -> Vec<ChatItem> {
    let Some(blocks) = entry.pointer("/message/content").and_then(Value::as_array) else {
        return Vec::new();
    };
    let mut out: Vec<ChatItem> = blocks
        .iter()
        .filter_map(|b| match b.get("type").and_then(Value::as_str)? {
            "text" => {
                let text = b.get("text").and_then(Value::as_str)?.trim();
                (!text.is_empty()).then(|| ChatItem::Assistant(text.to_string()))
            }
            "tool_use" => {
                let input = b.get("input").cloned().unwrap_or(Value::Null);
                Some(ChatItem::ToolCall {
                    id: b.get("id").and_then(Value::as_str)?.to_string(),
                    name: b.get("name").and_then(Value::as_str)?.to_string(),
                    summary: tool_summary(&input),
                    input: clip(&serde_json::to_string_pretty(&input).unwrap_or_default()),
                })
            }
            _ => None,
        })
        .collect();
    let model = str_at(entry, "/message/model");
    if let Some(usage) = entry.pointer("/message/usage")
        && model != "<synthetic>"
    {
        let tokens = [
            "input_tokens",
            "cache_creation_input_tokens",
            "cache_read_input_tokens",
            "output_tokens",
        ]
        .iter()
        .filter_map(|k| usage[*k].as_u64())
        .sum();
        out.push(ChatItem::Usage {
            model: model.to_string(),
            effort: entry["effort"].as_str().map(str::to_string),
            context_tokens: tokens,
        });
    }
    out
}

pub fn read_json(path: &Path) -> Value {
    fs::read(path)
        .ok()
        .and_then(|b| serde_json::from_slice(&b).ok())
        .unwrap_or_default()
}

pub fn subagent_calls(id: &str, tool_use_id: &str) -> Vec<(String, String)> {
    let Some(dir) = find_file(id).map(|p| p.with_extension("").join("subagents")) else {
        return Vec::new();
    };
    let meta = fs::read_dir(&dir)
        .into_iter()
        .flatten()
        .flatten()
        .find(|f| {
            f.path().to_string_lossy().ends_with(".meta.json")
                && read_json(&f.path())["toolUseId"] == tool_use_id
        });
    let Some(log) = meta.and_then(|m| {
        let path = m.path().to_string_lossy().replace(".meta.json", ".jsonl");
        fs::read_to_string(path).ok()
    }) else {
        return Vec::new();
    };
    log.lines()
        .filter_map(|l| serde_json::from_str::<Value>(l).ok())
        .flat_map(|e| parse_entry(&e))
        .filter_map(|item| match item {
            ChatItem::ToolCall { name, summary, .. } => Some((name, summary)),
            _ => None,
        })
        .collect()
}

const RECAP_TAIL: u64 = 4 * WINDOW;
const MAX_RECAP_CHARS: usize = 200;
const MAX_EXCERPT_MESSAGE: usize = 1500;
const MAX_EXCERPT: usize = 8000;

#[derive(Debug, Default, PartialEq)]
pub struct Recap {
    pub goal: String,
    pub result: String,
    pub question: Option<String>,
    pub excerpt: String,
}

pub fn recap(id: &str) -> Option<Recap> {
    recap_at(&find_file(id)?)
}

fn last_chars(text: &str, max: usize) -> &str {
    match text.char_indices().rev().nth(max.saturating_sub(1)) {
        Some((at, _)) => &text[at..],
        None => text,
    }
}

fn closing_question(message: &str) -> Option<String> {
    let line = message.lines().rev().find(|l| !l.trim().is_empty())?;
    let line = line.trim().trim_end_matches(['*', '_', ' ']);
    let body = line.strip_suffix('?')?;
    let start = body.rfind(". ").map_or(0, |at| at + 2);
    Some(truncate(&line[start..], MAX_RECAP_CHARS))
}

fn recap_at(path: &Path) -> Option<Recap> {
    let mut file = File::open(path).ok()?;
    let size = file.metadata().ok()?.len();
    let head = read_window(&mut file, 0, WINDOW);
    let from = size.saturating_sub(RECAP_TAIL);
    let tail = read_window(&mut file, from, RECAP_TAIL);
    let mut parsed = Parsed::default();
    parse_chunk(&head, &mut parsed);
    let mut latest = Parsed::default();
    parse_chunk(&tail, &mut latest);
    let goal = latest
        .title
        .or(parsed.title)
        .or(parsed.first_prompt)
        .unwrap_or_default();

    let mut last = None;
    let mut messages = Vec::new();
    for item in tail.lines().flat_map(parse_chat_line) {
        let (who, text) = match item {
            ChatItem::User(text) => ("User", text),
            ChatItem::Assistant(text) => {
                last = Some(text.clone());
                ("Claude", text)
            }
            _ => continue,
        };
        messages.push(format!("{who}: {}", last_chars(&text, MAX_EXCERPT_MESSAGE)));
    }
    let excerpt = messages.join("\n\n");
    Some(Recap {
        goal: truncate(&goal, MAX_RECAP_CHARS),
        result: last
            .as_deref()
            .map(|t| truncate(t, MAX_RECAP_CHARS))
            .unwrap_or_default(),
        question: last.as_deref().and_then(closing_question),
        excerpt: last_chars(&excerpt, MAX_EXCERPT).to_string(),
    })
}

pub fn find_file(id: &str) -> Option<PathBuf> {
    let root = claude_dir()?.join("projects");
    let name = format!("{id}.jsonl");
    fs::read_dir(root)
        .ok()?
        .flatten()
        .map(|d| d.path().join(&name))
        .find(|p| p.is_file())
}

pub struct Tail {
    id: String,
    path: Option<PathBuf>,
    offset: u64,
    partial: Vec<u8>,
    reset: bool,
}

impl Tail {
    pub fn new(id: impl Into<String>) -> Self {
        Self {
            id: id.into(),
            path: None,
            offset: 0,
            partial: Vec::new(),
            reset: false,
        }
    }

    pub fn take_reset(&mut self) -> bool {
        std::mem::take(&mut self.reset)
    }

    pub fn poll(&mut self) -> Vec<ChatItem> {
        if self.path.is_none() {
            self.path = find_file(&self.id);
        }
        let Some(path) = &self.path else {
            return Vec::new();
        };
        let Ok(mut file) = File::open(path) else {
            return Vec::new();
        };
        let len = file.metadata().map_or(0, |m| m.len());
        if len < self.offset {
            self.offset = 0;
            self.partial.clear();
            self.reset = true;
        }
        if len == self.offset || file.seek(SeekFrom::Start(self.offset)).is_err() {
            return Vec::new();
        }
        let mut buf = Vec::new();
        let _ = file.take(len - self.offset).read_to_end(&mut buf);
        self.offset += buf.len() as u64;
        self.partial.extend_from_slice(&buf);
        let Some(end) = self.partial.iter().rposition(|&b| b == b'\n') else {
            return Vec::new();
        };
        let rest = self.partial.split_off(end + 1);
        let done = std::mem::replace(&mut self.partial, rest);
        String::from_utf8_lossy(&done)
            .lines()
            .flat_map(parse_chat_line)
            .collect()
    }
}

// ---------------------------------------------------------------------------------------------
// Bare-session markers
// ---------------------------------------------------------------------------------------------

fn bare_dir() -> Option<PathBuf> {
    Some(dirs::data_dir()?.join("Agentory").join("bare_sessions"))
}

fn is_session_id(id: &str) -> bool {
    !id.is_empty() && id.chars().all(|c| c.is_ascii_alphanumeric() || c == '-')
}

pub fn mark_bare(id: &str) -> std::io::Result<()> {
    let dir = bare_dir().ok_or_else(|| std::io::Error::other("no data directory"))?;
    if !is_session_id(id) {
        return Err(std::io::Error::other(format!("not a session id: {id}")));
    }
    fs::create_dir_all(&dir)?;
    fs::write(dir.join(id), [])
}

pub fn is_bare(id: &str) -> bool {
    is_session_id(id) && bare_dir().is_some_and(|d| d.join(id).is_file())
}

pub fn bare_ids() -> HashSet<String> {
    bare_dir()
        .and_then(|d| fs::read_dir(d).ok())
        .into_iter()
        .flatten()
        .flatten()
        .filter_map(|e| e.file_name().into_string().ok())
        .collect()
}

// ---------------------------------------------------------------------------------------------
// Rename sidecar
// ---------------------------------------------------------------------------------------------

fn titles_file() -> Option<PathBuf> {
    Some(
        dirs::data_dir()?
            .join("Agentory")
            .join("session_titles.json"),
    )
}

/// Session id → the title given in Agentory.
pub fn read_titles() -> HashMap<String, String> {
    titles_file()
        .and_then(|p| fs::read(p).ok())
        .and_then(|b| serde_json::from_slice(&b).ok())
        .unwrap_or_default()
}

/// Store (or, with a blank `title`, clear) the title of a session.
pub fn write_title(id: &str, title: &str) -> std::io::Result<()> {
    let Some(path) = titles_file() else {
        return Ok(());
    };
    let mut titles = read_titles();
    let title = title.trim();
    if title.is_empty() {
        titles.remove(id);
    } else {
        titles.insert(id.to_string(), truncate(title, MAX_TITLE_CHARS));
    }
    if let Some(dir) = path.parent() {
        fs::create_dir_all(dir)?;
    }
    fs::write(path, serde_json::to_vec_pretty(&titles)?)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn user(text: &str) -> String {
        format!(
            r#"{{"type":"user","cwd":"C:\\p","message":{{"role":"user","content":{}}}}}"#,
            serde_json::to_string(text).unwrap()
        )
    }

    #[test]
    fn first_prompt_skips_meta_and_command_wrappers() {
        let text = [
            r#"{"type":"user","isMeta":true,"message":{"content":"caveat"}}"#.to_string(),
            user("<command-name>/clear</command-name>"),
            user("fix the login bug"),
            user("second"),
        ]
        .join("\n");
        let p = parse_ends(&text, "");
        assert_eq!(p.first_prompt.as_deref(), Some("fix the login bug"));
        assert_eq!(p.cwd.as_deref(), Some(r"C:\p"));
    }

    #[test]
    fn block_content_and_tool_results() {
        let blocks = r#"{"type":"user","message":{"content":[{"type":"text","text":"hello"},{"type":"text","text":"there"}]}}"#;
        let tool =
            r#"{"type":"user","message":{"content":[{"type":"tool_result","content":"x"}]}}"#;
        let p = parse_ends(&format!("{tool}\n{blocks}"), "");
        assert_eq!(p.first_prompt.as_deref(), Some("hello there"));
    }

    #[test]
    fn title_prefers_custom_over_summary_and_tail_over_head() {
        let head = format!(
            "{}\n{}",
            r#"{"type":"summary","summary":"old summary"}"#,
            user("prompt")
        );
        let tail = format!(
            "partial line\n{}\n{}",
            r#"{"type":"summary","summary":"new summary"}"#,
            r#"{"type":"custom-title","customTitle":"Mine"}"#
        );
        assert_eq!(parse_ends(&head, &tail).title.as_deref(), Some("Mine"));
        let only_summaries = format!(
            "partial\n{}",
            r#"{"type":"summary","summary":"new summary"}"#
        );
        assert_eq!(
            parse_ends(&head, &only_summaries).title.as_deref(),
            Some("new summary")
        );
        assert_eq!(parse_ends(&head, "").title.as_deref(), Some("old summary"));
    }

    #[test]
    fn missing_fields_and_corrupt_lines() {
        let p = parse_ends("not json\n{\"type\":\"assistant\"}\n{broken", "");
        assert_eq!(p, Parsed::default());
    }

    #[test]
    fn truncation_flattens_whitespace() {
        assert_eq!(truncate("a\n  b\tc", 10), "a b c");
        let long = truncate(&"word ".repeat(50), 20);
        assert!(long.ends_with('…'));
        assert!(long.chars().count() <= 21);
    }

    #[test]
    fn read_meta_falls_back_to_the_first_prompt() {
        let dir = std::env::temp_dir().join(format!("agentory-tr-{}", std::process::id()));
        fs::create_dir_all(&dir).unwrap();
        let path = dir.join("abc-123.jsonl");
        fs::write(
            &path,
            format!("{}\n{}\n", user("do the thing"), user("more")),
        )
        .unwrap();
        let meta = read_meta(&path, 5).unwrap();
        assert_eq!(meta.id, "abc-123");
        assert_eq!(meta.title, "do the thing");
        assert_eq!(meta.messages, 2);
        assert_eq!(meta.cwd, Some(PathBuf::from(r"C:\p")));
        fs::remove_dir_all(&dir).ok();
    }

    #[test]
    fn line_count_includes_an_unterminated_last_line() {
        let path = std::env::temp_dir().join(format!("agentory-lines-{}", std::process::id()));
        fs::write(&path, "a\nb\nc").unwrap();
        assert_eq!(count_lines(&mut File::open(&path).unwrap()), 3);
        fs::remove_file(&path).ok();
    }

    #[test]
    fn same_dir_ignores_case_and_separators() {
        assert!(same_dir(
            Path::new(r"C:\Users\A\p"),
            Path::new("c:/users/a/p/")
        ));
        assert!(!same_dir(Path::new("C:/a"), Path::new("C:/b")));
    }

    #[test]
    fn chat_lines() {
        assert_eq!(
            parse_chat_line(&user("hi")),
            vec![ChatItem::User("hi".into())]
        );
        let a = r#"{"type":"assistant","message":{"content":[{"type":"thinking","thinking":"x"},{"type":"text","text":"ok"},{"type":"tool_use","id":"t1","name":"Bash","input":{"command":"ls"}}]}}"#;
        let items = parse_chat_line(a);
        assert_eq!(items.len(), 2);
        assert_eq!(items[0], ChatItem::Assistant("ok".into()));
        assert!(matches!(&items[1], ChatItem::ToolCall { summary, .. } if summary == "ls"));
        let r = r#"{"type":"user","message":{"content":[{"type":"tool_result","tool_use_id":"t1","content":[{"type":"text","text":"out"}],"is_error":true}]}}"#;
        assert_eq!(
            parse_chat_line(r),
            vec![ChatItem::ToolResult {
                id: "t1".into(),
                text: "out".into(),
                is_error: true,
                extra: None,
            }]
        );
        let side = r#"{"type":"user","isSidechain":true,"message":{"content":"x"}}"#;
        assert!(parse_chat_line(side).is_empty());
    }

    #[test]
    fn queued_messages() {
        let add = r#"{"type":"queue-operation","operation":"enqueue","content":"and apples"}"#;
        assert_eq!(
            parse_chat_line(add),
            vec![ChatItem::Queue(QueueOp::Add("and apples".into()))]
        );
        let pop = r#"{"type":"queue-operation","operation":"popAll","content":"x"}"#;
        assert_eq!(parse_chat_line(pop), vec![ChatItem::Queue(QueueOp::Clear)]);
        let absorbed = r#"{"type":"attachment","attachment":{"type":"queued_command","prompt":"and apples","commandMode":"prompt"}}"#;
        assert_eq!(
            parse_chat_line(absorbed),
            vec![ChatItem::User("and apples".into())]
        );
        let task = r#"{"type":"attachment","attachment":{"type":"queued_command","prompt":"<task-notification>x","commandMode":"task-notification"}}"#;
        assert!(parse_chat_line(task).is_empty());
    }

    #[test]
    fn commands_and_their_output() {
        let slash = user(
            "<command-message>model</command-message>\n<command-name>/model</command-name>\n<command-args>opus</command-args>",
        );
        assert_eq!(
            parse_chat_line(&slash),
            vec![ChatItem::Command {
                name: "/model".into(),
                args: "opus".into()
            }]
        );
        let out = r#"{"type":"system","subtype":"local_command","content":"<local-command-stdout>Set to \u001b[1mOpus\u001b[22m</local-command-stdout>"}"#;
        assert_eq!(
            parse_chat_line(out),
            vec![ChatItem::CommandOutput {
                text: "Set to Opus".into(),
                is_error: false
            }]
        );
        assert_eq!(
            parse_chat_line(&user("<bash-input>ls</bash-input>")),
            vec![ChatItem::Command {
                name: "!".into(),
                args: "ls".into()
            }]
        );
        assert!(parse_chat_line(&user("<task-notification>x</task-notification>")).is_empty());
    }

    #[test]
    fn turn_mode_usage_and_pull_request() {
        let turn = r#"{"type":"system","subtype":"turn_duration","durationMs":1500}"#;
        assert_eq!(parse_chat_line(turn), vec![ChatItem::TurnDuration(1500)]);
        let mode = r#"{"type":"permission-mode","permissionMode":"plan"}"#;
        assert_eq!(parse_chat_line(mode), vec![ChatItem::Mode("plan".into())]);
        let usage = r#"{"type":"assistant","effort":"high","message":{"model":"m","usage":{"input_tokens":2,"cache_read_input_tokens":10,"output_tokens":3},"content":[]}}"#;
        assert_eq!(
            parse_chat_line(usage),
            vec![ChatItem::Usage {
                model: "m".into(),
                effort: Some("high".into()),
                context_tokens: 15
            }]
        );
        let pr = r#"{"type":"pr-link","prNumber":7,"prUrl":"https://x/pull/7"}"#;
        assert_eq!(
            parse_chat_line(pr),
            vec![ChatItem::PrLink {
                number: 7,
                url: "https://x/pull/7".into()
            }]
        );
    }

    #[test]
    fn structured_results() {
        let edit = r#"{"type":"user","message":{"content":[{"type":"tool_result","tool_use_id":"e","content":"ok"}]},"toolUseResult":{"structuredPatch":[{"oldStart":3,"oldLines":2,"newStart":3,"newLines":2,"lines":[" a","-b","+c"]}]}}"#;
        let [
            ChatItem::ToolResult {
                extra: Some(ToolExtra::Patch(lines)),
                ..
            },
        ] = &parse_chat_line(edit)[..]
        else {
            panic!("no patch");
        };
        let shape: Vec<_> = lines.iter().map(|l| (l.kind, l.old, l.new)).collect();
        assert_eq!(
            shape,
            [
                (LineKind::Hunk, None, None),
                (LineKind::Context, Some(3), Some(3)),
                (LineKind::Del, Some(4), None),
                (LineKind::Add, None, Some(4)),
            ]
        );
        let bash = r#"{"type":"user","message":{"content":[{"type":"tool_result","tool_use_id":"b","content":"x"}]},"toolUseResult":{"stdout":"out","stderr":"","interrupted":false}}"#;
        assert!(matches!(
            &parse_chat_line(bash)[..],
            [ChatItem::ToolResult { extra: Some(ToolExtra::Shell { stdout, .. }), .. }] if stdout == "out"
        ));
    }

    #[test]
    fn tail_waits_for_complete_lines() {
        let dir = std::env::temp_dir().join(format!("agentory-tail-{}", std::process::id()));
        fs::create_dir_all(&dir).unwrap();
        let path = dir.join("t.jsonl");
        let mut tail = Tail::new("t");
        tail.path = Some(path.clone());
        let line = user("hello");
        fs::write(&path, &line.as_bytes()[..10]).unwrap();
        assert!(tail.poll().is_empty());
        fs::write(&path, format!("{line}\n")).unwrap();
        assert_eq!(tail.poll(), vec![ChatItem::User("hello".into())]);
        assert!(tail.poll().is_empty());
        fs::remove_dir_all(&dir).ok();
    }

    #[test]
    fn tail_flags_reset_when_file_shrinks() {
        let dir = std::env::temp_dir().join(format!("agentory-tail-reset-{}", std::process::id()));
        fs::create_dir_all(&dir).unwrap();
        let path = dir.join("t.jsonl");
        let mut tail = Tail::new("t");
        tail.path = Some(path.clone());
        fs::write(&path, format!("{}\n{}\n", user("one"), user("two"))).unwrap();
        assert_eq!(tail.poll().len(), 2);
        assert!(!tail.take_reset());
        fs::write(&path, format!("{}\n", user("a"))).unwrap();
        assert_eq!(tail.poll(), vec![ChatItem::User("a".into())]);
        assert!(tail.take_reset());
        assert!(!tail.take_reset());
        fs::remove_dir_all(&dir).ok();
    }

    #[test]
    fn recap_takes_the_goal_the_last_message_and_its_question() {
        let path = std::env::temp_dir().join(format!("agentory-recap-{}", std::process::id()));
        let said = |text: &str| {
            serde_json::json!({
                "type": "assistant",
                "message": { "content": [{ "type": "text", "text": text }] }
            })
            .to_string()
        };
        fs::write(
            &path,
            [
                user("fix the login redirect"),
                said("looking"),
                user("go on"),
                said("Patched, 2 tests fail.\n\nThat is expected. Update the tests?"),
            ]
            .join("\n"),
        )
        .unwrap();
        let recap = recap_at(&path).unwrap();
        assert_eq!(recap.goal, "fix the login redirect");
        assert!(recap.result.starts_with("Patched, 2 tests fail."));
        assert_eq!(recap.question.as_deref(), Some("Update the tests?"));
        assert!(recap.excerpt.starts_with("User: fix the login redirect"));
        assert!(recap.excerpt.contains("Claude: looking"));
        fs::remove_file(&path).ok();
    }

    #[test]
    fn a_statement_is_not_a_question() {
        assert_eq!(closing_question("Done?\nAll tests pass."), None);
        assert_eq!(last_chars("abc\u{e9}", 2), "c\u{e9}");
        assert_eq!(last_chars("ab", 5), "ab");
    }

    #[test]
    fn ages() {
        assert_eq!(age(0, 30_000), ("now", 0));
        assert_eq!(age(0, 5 * 60_000), ("minute", 5));
        assert_eq!(age(0, 3 * 3_600_000), ("hour", 3));
        assert_eq!(age(0, 2 * 86_400_000), ("day", 2));
        assert_eq!(age(0, 70 * 86_400_000), ("month", 2));
    }
}
