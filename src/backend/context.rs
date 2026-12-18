use std::fs;
use std::path::{Path, PathBuf};

use serde_json::{Map, Value};

use crate::backend::spm::doctor::{estimate_tokens, parse_ms};
use crate::backend::transcripts;

const AGENTORY_MARKER: &str = "The Agentory app settings can be read and changed";
const DYNAMIC_BOUNDARY: &str = "__SYSTEM_PROMPT_DYNAMIC_BOUNDARY__";
const SKILL_BASE_DIR: &str = "Base directory for this skill: ";

const NOT_CONTEXT: [&str; 6] = [
    "already_read_file",
    "command_permissions",
    "credential_org",
    "deferred_tools_record",
    "hook_non_blocking_error",
    "queued_command",
];

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Group {
    Files,
    Agentory,
    Hooks,
    Mcp,
    Skills,
    Builtin,
    Other,
    Later,
}

impl Group {
    pub const ALL: [Group; 8] = [
        Group::Files,
        Group::Agentory,
        Group::Hooks,
        Group::Mcp,
        Group::Skills,
        Group::Builtin,
        Group::Other,
        Group::Later,
    ];

    pub fn label_key(self) -> &'static str {
        match self {
            Group::Files => "context.group.files",
            Group::Agentory => "context.group.agentory",
            Group::Hooks => "context.group.hooks",
            Group::Mcp => "context.group.mcp",
            Group::Skills => "context.group.skills",
            Group::Builtin => "context.group.builtin",
            Group::Other => "context.group.other",
            Group::Later => "context.group.later",
        }
    }
}

#[derive(Debug, Clone, PartialEq)]
pub enum Title {
    Key(&'static str),
    Name(String),
    InvokedSkill(String),
}

#[derive(Debug, Clone, PartialEq)]
pub struct Item {
    pub id: String,
    pub group: Group,
    pub title: Title,
    pub text: String,
    pub tokens: u32,
    pub time_ms: Option<i64>,
    pub path: Option<PathBuf>,
    pub outdated: bool,
    pub changed: bool,
}

#[derive(Debug, Default, Clone, PartialEq)]
pub struct Report {
    pub items: Vec<Item>,
    pub has_transcript: bool,
    pub has_system_prompt: bool,
}

#[derive(Debug, Clone)]
struct Version {
    text: String,
    time_ms: Option<i64>,
}

#[derive(Debug)]
struct Source {
    spec: Spec,
    initial: bool,
    removed: bool,
    versions: Vec<Version>,
}

#[derive(Default)]
struct Collector {
    sources: Vec<Source>,
    replied: bool,
    time_ms: Option<i64>,
    cwd: Option<PathBuf>,
    agents: Vec<(String, String)>,
    tools: Vec<(String, String)>,
    has_system_prompt: bool,
    cli_prefix: String,
}

#[derive(Debug)]
struct Spec {
    key: String,
    group: Group,
    title: Title,
    path: Option<PathBuf>,
    whole_file: bool,
}

impl Spec {
    fn new(key: impl Into<String>, group: Group, title: Title) -> Self {
        Self {
            key: key.into(),
            group,
            title,
            path: None,
            whole_file: false,
        }
    }

    fn builtin(key: &str, title: &'static str) -> Self {
        Self::new(key, Group::Builtin, Title::Key(title))
    }

    fn file(path: &str, whole_file: bool) -> Self {
        Self {
            path: Some(PathBuf::from(path)),
            whole_file,
            ..Self::new(
                format!("file:{path}"),
                Group::Files,
                Title::Name(path.to_string()),
            )
        }
    }
}

fn str_of<'a>(value: &'a Value, key: &str) -> &'a str {
    value.get(key).and_then(Value::as_str).unwrap_or_default()
}

fn strings(value: &Value, key: &str) -> Vec<String> {
    value
        .get(key)
        .and_then(Value::as_array)
        .map(|a| {
            a.iter()
                .filter_map(Value::as_str)
                .map(str::to_string)
                .collect()
        })
        .unwrap_or_default()
}

fn pretty(value: &Value) -> String {
    match value {
        Value::String(s) => s.clone(),
        other => serde_json::to_string_pretty(other).unwrap_or_default(),
    }
}

fn split_skills(content: &str, names: &[String]) -> Option<Vec<(String, String)>> {
    let mut starts = Vec::with_capacity(names.len());
    let mut from = 0;
    for name in names {
        let head = format!("- {name}");
        let at = content[from..]
            .match_indices(&head)
            .map(|(i, _)| from + i)
            .find(|&i| {
                (i == 0 || content[..i].ends_with('\n'))
                    && matches!(
                        content[i + head.len()..].chars().next(),
                        None | Some(':' | '\n' | '\r' | ' ')
                    )
            })?;
        starts.push(at);
        from = at + head.len();
    }
    if starts.first() != Some(&0) {
        return None;
    }
    let ends = starts.iter().skip(1).copied().chain([content.len()]);
    Some(
        names
            .iter()
            .zip(starts.iter().zip(ends))
            .map(|(name, (&a, b))| (name.clone(), content[a..b].trim_end().to_string()))
            .collect(),
    )
}

impl Collector {
    fn upsert(&mut self, spec: Spec, text: String) {
        if text.trim().is_empty() {
            return;
        }
        let version = Version {
            text,
            time_ms: self.time_ms,
        };
        let Some(source) = self.sources.iter_mut().find(|s| s.spec.key == spec.key) else {
            self.sources.push(Source {
                spec,
                initial: !self.replied,
                removed: false,
                versions: vec![version],
            });
            return;
        };
        source.removed = false;
        source.spec.whole_file = spec.whole_file;
        match source.versions.iter().position(|v| v.text == version.text) {
            Some(i) if i + 1 == source.versions.len() => {}
            Some(i) => {
                source.versions.remove(i);
                source.versions.push(version);
            }
            None => source.versions.push(version),
        }
    }

    fn retire(&mut self, key: &str) {
        if let Some(source) = self.sources.iter_mut().find(|s| s.spec.key == key) {
            source.removed = true;
        }
    }

    fn add_distinct(&mut self, mut spec: Spec, text: String) {
        spec.key = format!("{}:{text}", spec.key);
        self.upsert(spec, text);
    }

    fn line(&mut self, line: &str) {
        let Ok(entry) = serde_json::from_str::<Value>(line) else {
            return;
        };
        if entry.get("isSidechain").and_then(Value::as_bool) == Some(true) {
            return;
        }
        if self.cwd.is_none() {
            self.cwd = Some(str_of(&entry, "cwd"))
                .filter(|c| !c.is_empty())
                .map(PathBuf::from);
        }
        self.time_ms = parse_ms(str_of(&entry, "timestamp"));
        match str_of(&entry, "type") {
            "assistant" => self.replied = true,
            "user" => self.user(&entry),
            "attachment" => {
                if let Some(attachment) = entry.get("attachment") {
                    self.attachment(attachment);
                }
            }
            _ => {}
        }
    }

    fn user(&mut self, entry: &Value) {
        if entry.get("isMeta").and_then(Value::as_bool) != Some(true) {
            return;
        }
        let text = match entry.pointer("/message/content") {
            Some(Value::String(s)) => s.clone(),
            Some(Value::Array(blocks)) => blocks
                .iter()
                .filter_map(|b| b.get("text").and_then(Value::as_str))
                .collect::<Vec<_>>()
                .join("\n"),
            _ => return,
        };
        let Some(rest) = text.strip_prefix(SKILL_BASE_DIR) else {
            return;
        };
        let dir = PathBuf::from(rest.lines().next().unwrap_or_default().trim());
        let name = dir
            .file_name()
            .map(|n| n.to_string_lossy().into_owned())
            .unwrap_or_default();
        let mut spec = Spec::new(
            format!("invoked:{}", dir.display()),
            Group::Skills,
            Title::InvokedSkill(name),
        );
        spec.path = Some(dir.join("SKILL.md"));
        self.upsert(spec, text);
    }

    fn attachment(&mut self, a: &Value) {
        match str_of(a, "type") {
            "prompt_snapshot" => self.system_prompt(a),
            "instructions" => {
                for file in a
                    .get("files")
                    .and_then(Value::as_array)
                    .into_iter()
                    .flatten()
                {
                    self.upsert(
                        Spec::file(str_of(file, "path"), true),
                        str_of(file, "content").to_string(),
                    );
                }
            }
            "nested_memory" => {
                let content = a.pointer("/content/content").and_then(Value::as_str);
                self.upsert(
                    Spec::file(str_of(a, "path"), true),
                    content.unwrap_or_default().to_string(),
                );
            }
            "file" => {
                let Some(file) = a.pointer("/content/file") else {
                    return;
                };
                let whole = file.get("startLine").and_then(Value::as_u64) == Some(1)
                    && file.get("numLines") == file.get("totalLines");
                self.upsert(
                    Spec::file(str_of(a, "filename"), whole),
                    str_of(file, "content").to_string(),
                );
            }
            "directory" => self.upsert(
                Spec::file(str_of(a, "path"), false),
                str_of(a, "content").to_string(),
            ),
            "edited_text_file" => {
                let path = str_of(a, "filename");
                let mut spec = Spec::file(path, false);
                spec.key = format!("edited:{path}");
                self.upsert(spec, str_of(a, "snippet").to_string());
            }
            "hook_additional_context" => {
                self.hook(str_of(a, "hookName"), strings(a, "content").join("\n\n"));
            }
            "hook_success" => {
                if matches!(str_of(a, "hookEvent"), "SessionStart" | "UserPromptSubmit") {
                    self.hook(str_of(a, "hookName"), str_of(a, "content").to_string());
                }
            }
            "mcp_instructions_delta" => {
                for name in strings(a, "removedNames") {
                    self.retire(&format!("mcp:{name}"));
                }
                for (name, block) in strings(a, "addedNames")
                    .into_iter()
                    .zip(strings(a, "addedBlocks"))
                {
                    let spec = Spec::new(format!("mcp:{name}"), Group::Mcp, Title::Name(name));
                    self.upsert(spec, block);
                }
            }
            "skill_listing" => self.skills(a),
            "agent_listing_delta" => {
                let text = apply_delta(&mut self.agents, a, "addedTypes", "removedTypes");
                self.upsert(Spec::builtin("agents", "context.item.agents"), text);
            }
            "deferred_tools_delta" => {
                let text = apply_delta(&mut self.tools, a, "addedNames", "removedNames");
                self.upsert(Spec::builtin("tools", "context.item.deferred_tools"), text);
            }
            "session_context" => {
                let context = a.get("context").and_then(Value::as_object);
                for (name, value) in context.into_iter().flatten() {
                    let spec = Spec::new(
                        format!("session:{name}"),
                        Group::Builtin,
                        Title::Name(name.clone()),
                    );
                    self.upsert(spec, pretty(value));
                }
            }
            "environment" => {
                if let Some(snapshot) = a.get("snapshot") {
                    let spec = Spec::builtin("environment", "context.item.environment");
                    self.upsert(spec, pretty(snapshot));
                }
            }
            "model" => self.upsert(
                Spec::builtin("model", "context.item.model"),
                str_of(a, "text").to_string(),
            ),
            "date" => self.upsert(
                Spec::builtin("date", "context.item.date"),
                str_of(a, "date").to_string(),
            ),
            "silent_turn_reminder" => self.add_distinct(
                Spec::builtin("reminder", "context.item.reminder"),
                str_of(a, "text").to_string(),
            ),
            "task_reminder"
                if a.get("content")
                    .and_then(Value::as_array)
                    .is_some_and(Vec::is_empty) => {}
            kind if NOT_CONTEXT.contains(&kind) => {}
            kind => {
                let mut rest: Map<String, Value> = a.as_object().cloned().unwrap_or_default();
                rest.shift_remove("type");
                let spec = Spec::new(
                    format!("other:{kind}"),
                    Group::Other,
                    Title::Name(kind.to_string()),
                );
                self.add_distinct(spec, pretty(&Value::Object(rest)));
            }
        }
    }

    fn hook(&mut self, name: &str, text: String) {
        let spec = Spec::new(
            format!("hook:{name}"),
            Group::Hooks,
            Title::Name(name.to_string()),
        );
        self.add_distinct(spec, text);
    }

    fn system_prompt(&mut self, a: &Value) {
        let sections = strings(a, "systemPrompt");
        if sections.is_empty() {
            return;
        }
        self.has_system_prompt = true;
        let prefix = str_of(a, "cliPrefix");
        if !prefix.is_empty() {
            self.cli_prefix = prefix.to_string();
        }
        let mut claude: Vec<String> = Vec::new();
        let mut agentory = None;
        for section in sections {
            if section == DYNAMIC_BOUNDARY {
                continue;
            }
            match section.find(AGENTORY_MARKER) {
                Some(at) => {
                    agentory = Some(section[at..].to_string());
                    if !section[..at].trim().is_empty() {
                        claude.push(section[..at].trim_end().to_string());
                    }
                }
                None => claude.push(section),
            }
        }
        match agentory {
            Some(text) => self.upsert(
                Spec::new(
                    "agentory",
                    Group::Agentory,
                    Title::Key("context.item.agentory"),
                ),
                text,
            ),
            None => self.retire("agentory"),
        }
        self.upsert(
            Spec::builtin("system", "context.item.system_prompt"),
            claude.join("\n\n"),
        );
    }

    fn skills(&mut self, a: &Value) {
        let content = str_of(a, "content");
        let whole = || {
            Spec::new(
                "skills",
                Group::Skills,
                Title::Key("context.item.skill_list"),
            )
        };
        let Some(skills) = split_skills(content, &strings(a, "names")) else {
            self.upsert(whole(), content.to_string());
            return;
        };
        if a.get("isInitial").and_then(Value::as_bool) == Some(true) {
            for source in &mut self.sources {
                if let Some(name) = source.spec.key.strip_prefix("skill:") {
                    source.removed |= !skills.iter().any(|(n, _)| n == name);
                }
            }
        }
        for (name, text) in skills {
            let spec = Spec::new(format!("skill:{name}"), Group::Skills, Title::Name(name));
            self.upsert(spec, text);
        }
    }

    fn skill_file(&self, name: &str, claude_dir: Option<&Path>) -> Option<PathBuf> {
        if name.contains([':', '/', '\\']) {
            return None;
        }
        self.cwd
            .as_ref()
            .map(|c| c.join(".claude"))
            .into_iter()
            .chain(claude_dir.map(Path::to_path_buf))
            .map(|d| d.join("skills").join(name).join("SKILL.md"))
            .find(|p| p.is_file())
    }

    fn finish(self, claude_dir: Option<&Path>) -> Report {
        let mut items = Vec::new();
        for source in &self.sources {
            let spec = &source.spec;
            let path = spec
                .key
                .strip_prefix("skill:")
                .and_then(|name| self.skill_file(name, claude_dir))
                .or_else(|| spec.path.clone())
                .filter(|p| p.exists());
            for (i, version) in source.versions.iter().enumerate() {
                let text = if spec.key == "system" && !self.cli_prefix.is_empty() {
                    format!("{}\n\n{}", self.cli_prefix, version.text)
                } else {
                    version.text.clone()
                };
                let outdated = source.removed || i + 1 < source.versions.len();
                let group = if outdated || !source.initial {
                    Group::Later
                } else {
                    spec.group
                };
                let changed = !outdated
                    && spec.whole_file
                    && spec
                        .path
                        .as_deref()
                        .is_some_and(|p| differs(p, &version.text));
                items.push(Item {
                    id: format!("{}#{i}", spec.key),
                    group,
                    title: spec.title.clone(),
                    tokens: estimate_tokens(&text),
                    text,
                    time_ms: version.time_ms,
                    path: path.clone(),
                    outdated,
                    changed,
                });
            }
        }
        items.sort_by_key(|i| {
            let time = (i.group == Group::Later).then_some(i.time_ms);
            (i.group as u8, time)
        });
        Report {
            items,
            has_transcript: true,
            has_system_prompt: self.has_system_prompt,
        }
    }
}

fn apply_delta(list: &mut Vec<(String, String)>, a: &Value, added: &str, removed: &str) -> String {
    if a.get("isInitial").and_then(Value::as_bool) == Some(true) {
        list.clear();
    }
    let gone = strings(a, removed);
    list.retain(|(name, _)| !gone.contains(name));
    for (name, line) in strings(a, added).into_iter().zip(strings(a, "addedLines")) {
        match list.iter_mut().find(|(n, _)| *n == name) {
            Some(slot) => slot.1 = line,
            None => list.push((name, line)),
        }
    }
    list.iter()
        .map(|(_, line)| line.as_str())
        .collect::<Vec<_>>()
        .join("\n")
}

fn differs(path: &Path, received: &str) -> bool {
    let norm = |s: &str| s.replace("\r\n", "\n").trim().to_string();
    match fs::read(path) {
        Ok(bytes) => norm(&String::from_utf8_lossy(&bytes)) != norm(received),
        Err(_) => true,
    }
}

fn parse(transcript: &str, claude_dir: Option<&Path>) -> Report {
    let mut collector = Collector::default();
    for line in transcript.lines() {
        collector.line(line);
    }
    collector.finish(claude_dir)
}

pub fn load(id: &str) -> Report {
    match transcripts::find_file(id).and_then(|p| fs::read(p).ok()) {
        Some(bytes) => parse(
            &String::from_utf8_lossy(&bytes),
            transcripts::claude_dir().as_deref(),
        ),
        None => Report::default(),
    }
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    fn attachment(value: Value) -> String {
        json!({"type": "attachment", "timestamp": "2026-01-01T00:00:00Z", "attachment": value})
            .to_string()
    }

    fn instructions(content: &str) -> String {
        attachment(json!({"type": "instructions", "files": [
            {"path": "Z:/nowhere/CLAUDE.md", "type": "User", "content": content}
        ]}))
    }

    fn reply() -> String {
        json!({"type": "assistant"}).to_string()
    }

    fn run(lines: &[String]) -> Report {
        parse(&lines.join("\n"), None)
    }

    fn texts(report: &Report, group: Group) -> Vec<&str> {
        report
            .items
            .iter()
            .filter(|i| i.group == group)
            .map(|i| i.text.as_str())
            .collect()
    }

    #[test]
    fn latest_version_is_current_and_older_ones_move_to_later() {
        let report = run(&[
            instructions("one"),
            reply(),
            instructions("two"),
            instructions("two"),
        ]);
        assert_eq!(texts(&report, Group::Files), ["two"]);
        assert_eq!(texts(&report, Group::Later), ["one"]);
        assert!(report.items.iter().any(|i| i.outdated));
        assert!(report.items.iter().all(|i| i.changed != i.outdated));
    }

    #[test]
    fn what_arrives_after_the_first_reply_is_a_later_addition() {
        let hook = attachment(json!({"type": "hook_additional_context",
            "hookName": "PreToolUse:Read", "content": ["use the graph"]}));
        let report = run(&[reply(), hook.clone(), hook]);
        assert_eq!(texts(&report, Group::Later), ["use the graph"]);
        assert!(!report.items[0].outdated);
    }

    #[test]
    fn agentory_prompt_is_split_from_the_system_prompt() {
        assert!(crate::cli::AGENT_PROMPT.starts_with(AGENTORY_MARKER));
        let sections = json!(["first", DYNAMIC_BOUNDARY, crate::cli::AGENT_PROMPT]);
        let report = run(&[
            attachment(json!({"type": "prompt_snapshot", "systemPrompt": sections})),
            attachment(json!({"type": "prompt_snapshot", "systemPrompt": sections,
                "cliPrefix": "You are Claude Code."})),
        ]);
        assert!(report.has_system_prompt);
        assert_eq!(texts(&report, Group::Agentory), [crate::cli::AGENT_PROMPT]);
        assert_eq!(
            texts(&report, Group::Builtin),
            ["You are Claude Code.\n\nfirst"]
        );
        assert!(report.items.iter().all(|i| !i.outdated));
    }

    #[test]
    fn skill_list_is_split_per_skill_or_kept_whole() {
        let listing = |names: Value| {
            attachment(json!({"type": "skill_listing", "isInitial": true,
                "content": "- run: Launch.\n- run-all: Two\nlines.\n- bare", "names": names}))
        };
        let split = run(&[listing(json!(["run", "run-all", "bare"]))]);
        assert_eq!(
            texts(&split, Group::Skills),
            ["- run: Launch.", "- run-all: Two\nlines.", "- bare"]
        );
        let whole = run(&[listing(json!(["run", "missing"]))]);
        assert_eq!(whole.items.len(), 1);
        assert_eq!(whole.items[0].title, Title::Key("context.item.skill_list"));
    }

    #[test]
    fn deltas_accumulate_and_removed_servers_become_outdated() {
        let mcp = |added: Value, blocks: Value, removed: Value| {
            attachment(json!({"type": "mcp_instructions_delta",
                "addedNames": added, "addedBlocks": blocks, "removedNames": removed}))
        };
        let report = run(&[
            mcp(json!(["docs"]), json!(["how to"]), json!([])),
            mcp(json!([]), json!([]), json!(["docs"])),
        ]);
        assert_eq!(texts(&report, Group::Later), ["how to"]);
        assert!(report.items[0].outdated);
    }

    #[test]
    fn unknown_attachments_are_shown_and_bookkeeping_is_not() {
        let report = run(&[
            attachment(json!({"type": "brand_new", "note": "hi"})),
            attachment(json!({"type": "credential_org", "organizationUuid": "x"})),
        ]);
        assert_eq!(report.items.len(), 1);
        assert_eq!(report.items[0].group, Group::Other);
        assert!(report.items[0].text.contains("\"note\": \"hi\""));
        assert!(!report.has_system_prompt);
    }

    #[test]
    fn invoked_skill_body_is_listed_and_sidechains_are_not() {
        let meta = |side: bool| {
            json!({"type": "user", "isMeta": true, "isSidechain": side,
                "message": {"content": [{"type": "text",
                    "text": "Base directory for this skill: Z:/skills/ship\n\nDo it."}]}})
            .to_string()
        };
        assert!(run(&[meta(true)]).items.is_empty());
        let report = run(&[meta(false)]);
        assert_eq!(report.items[0].title, Title::InvokedSkill("ship".into()));
        assert_eq!(report.items[0].group, Group::Skills);
    }

    #[test]
    fn file_comparison_ignores_line_endings() {
        let path = std::env::temp_dir().join(format!("agentory-context-{}", std::process::id()));
        fs::write(&path, "a\r\nb\r\n").unwrap();
        assert!(!differs(&path, "a\nb"));
        assert!(differs(&path, "a\nc"));
        fs::remove_file(&path).unwrap();
    }

    #[test]
    #[ignore = "reads a transcript of this machine, named by AGENTORY_CONTEXT_ID"]
    fn real_transcript() {
        let id = std::env::var("AGENTORY_CONTEXT_ID").expect("AGENTORY_CONTEXT_ID");
        let report = load(&id);
        println!(
            "transcript={} system_prompt={}",
            report.has_transcript, report.has_system_prompt
        );
        for i in &report.items {
            println!(
                "{:?} {:?} tok={} changed={} outdated={} path={:?}",
                i.group, i.title, i.tokens, i.changed, i.outdated, i.path
            );
        }
    }
}
