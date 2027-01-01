//! Plain data types (serde where they cross a file boundary).

use std::collections::BTreeMap;
use std::path::PathBuf;

use serde::{Deserialize, Deserializer, Serialize};

use crate::state::prefs::BARE_EFFORTS;

pub const GLOBAL_ID: &str = "global";

/// Models a session can start on. The first means "not set": Claude Code's settings decide.
pub const MODEL_CHOICES: [&str; 5] = ["default", "fable", "opus", "sonnet", "haiku"];

fn chosen(
    saved: &BTreeMap<String, String>,
    key: &str,
    choices: &[&'static str],
) -> Option<&'static str> {
    let name = saved.get(key)?;
    choices[1..].iter().copied().find(|c| c == name)
}

fn skill_flag(
    saved: &BTreeMap<String, String>,
    skill: &str,
    declared: Option<&str>,
    choices: &[&'static str],
) -> Option<String> {
    // "default" is saved for either flag when the user overrides a declared value with none.
    if saved.get(skill).map(String::as_str) == Some(MODEL_CHOICES[0]) {
        return None;
    }
    chosen(saved, skill, choices)
        .or(declared)
        .map(str::to_string)
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct GitAuthor {
    pub name: String,
    pub email: String,
}

impl GitAuthor {
    /// `None` when the author is incomplete or git would not record it as typed.
    pub fn parse(name: &str, email: &str) -> Option<Self> {
        let (name, email) = (single_line(name), single_line(email));
        let named = name.chars().any(char::is_alphanumeric);
        let bracketed = [&name, &email].iter().any(|v| v.contains(['<', '>']));
        let addressed = !email.contains(char::is_whitespace)
            && email
                .split_once('@')
                .is_some_and(|(user, host)| !user.is_empty() && !host.is_empty());
        (named && !bracketed && addressed).then_some(Self { name, email })
    }
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct LaunchFlags {
    pub model: Option<String>,
    pub effort: Option<String>,
}

/// A folder the user added to the sidebar.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Project {
    pub id: String,
    pub name: String,
    #[serde(
        default,
        deserialize_with = "string_or_none",
        skip_serializing_if = "Option::is_none"
    )]
    pub custom_name: Option<String>,
    pub path: PathBuf,
    /// Remembered answer to "worktree or project folder?" (`None`: not decided yet).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub use_worktree: Option<bool>,
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub skill_args: BTreeMap<String, String>,
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub skill_models: BTreeMap<String, String>,
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub skill_efforts: BTreeMap<String, String>,
    /// Keyed by the doc's path relative to the project.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub doc_models: BTreeMap<String, String>,
    /// Keyed like `doc_models`.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub doc_efforts: BTreeMap<String, String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub default_shell: Option<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub commands: Vec<CustomCommand>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub hidden_detected: Vec<String>,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub extras_collapsed: bool,
    #[serde(
        default,
        deserialize_with = "string_or_none",
        skip_serializing_if = "Option::is_none"
    )]
    pub docs_dir: Option<String>,
    #[serde(
        default,
        deserialize_with = "string_or_none",
        skip_serializing_if = "Option::is_none"
    )]
    pub issues_dir: Option<String>,
    #[serde(
        default,
        deserialize_with = "string_or_none",
        skip_serializing_if = "Option::is_none"
    )]
    pub github_account: Option<String>,
    #[serde(
        default,
        deserialize_with = "author_or_none",
        skip_serializing_if = "Option::is_none"
    )]
    pub git_author: Option<GitAuthor>,
}

pub fn string_or_none<'de, D: Deserializer<'de>>(d: D) -> Result<Option<String>, D::Error> {
    Ok(serde_json::Value::deserialize(d)?
        .as_str()
        .map(str::to_string))
}

/// A wrong shape reads as unset, so one bad entry does not lose the project list.
fn author_or_none<'de, D: Deserializer<'de>>(d: D) -> Result<Option<GitAuthor>, D::Error> {
    Ok(serde_json::from_value(serde_json::Value::deserialize(d)?).ok())
}

pub fn single_line(raw: &str) -> String {
    raw.split(['\r', '\n'])
        .map(str::trim)
        .filter(|line| !line.is_empty())
        .collect::<Vec<_>>()
        .join(" ")
}

/// What to save when `picked` is chosen for a skill that declares `declared`. `None` removes the
/// entry, so the skill keeps following its file.
pub fn skill_entry<'a>(picked: Option<&'a str>, declared: Option<&str>) -> Option<&'a str> {
    (picked != declared).then(|| picked.unwrap_or(MODEL_CHOICES[0]))
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Folder {
    Docs,
    Issues,
}

impl Folder {
    pub const ALL: [Self; 2] = [Self::Docs, Self::Issues];

    pub fn builtin(self) -> &'static str {
        match self {
            Self::Docs => "docs",
            Self::Issues => "issues",
        }
    }

    pub fn resolve(self, project: Option<&str>, app: &str) -> String {
        project
            .and_then(normalize_folder)
            .or_else(|| normalize_folder(app))
            .unwrap_or_else(|| self.builtin().to_string())
    }
}

pub fn normalize_folder(raw: &str) -> Option<String> {
    let path = raw.trim().replace('\\', "/");
    if path.starts_with('/') {
        return None;
    }
    let mut parts = Vec::new();
    for part in path.split('/').filter(|p| !p.is_empty() && *p != ".") {
        if part.ends_with(['.', ' ']) || part.contains(':') {
            return None;
        }
        parts.push(part);
    }
    (!parts.is_empty()).then(|| parts.join("/"))
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CustomCommand {
    pub id: String,
    pub name: String,
    pub command: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub shell: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub model: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub effort: Option<String>,
}

impl CustomCommand {
    /// A first word with a second `/` is a path.
    pub fn agent_line(&self) -> Option<&str> {
        let line = self.command.trim();
        let name = line.split_whitespace().next()?.strip_prefix('/')?;
        (self.shell.is_none() && !name.is_empty() && !name.contains('/')).then_some(line)
    }

    pub fn launch_flags(&self) -> LaunchFlags {
        let offered = |saved: &Option<String>, choices: &[&str]| {
            saved.clone().filter(|v| choices[1..].contains(&v.as_str()))
        };
        LaunchFlags {
            model: offered(&self.model, &MODEL_CHOICES),
            effort: offered(&self.effort, &BARE_EFFORTS),
        }
    }

    pub fn drop_unused_flags(&mut self) {
        if self.agent_line().is_none() {
            self.model = None;
            self.effort = None;
        }
    }
}

impl Project {
    pub fn from_path(path: PathBuf) -> Self {
        let name = path
            .file_name()
            .map(|n| n.to_string_lossy().into_owned())
            .unwrap_or_else(|| path.display().to_string());
        Self {
            id: new_id("p"),
            name,
            custom_name: None,
            path,
            use_worktree: None,
            skill_args: BTreeMap::new(),
            skill_models: BTreeMap::new(),
            skill_efforts: BTreeMap::new(),
            doc_models: BTreeMap::new(),
            doc_efforts: BTreeMap::new(),
            default_shell: None,
            commands: Vec::new(),
            hidden_detected: Vec::new(),
            extras_collapsed: false,
            docs_dir: None,
            issues_dir: None,
            github_account: None,
            git_author: None,
        }
    }

    pub fn display_name(&self) -> &str {
        self.custom_name.as_deref().unwrap_or(&self.name)
    }

    pub fn set_custom_name(&mut self, raw: &str) -> bool {
        if self.is_global() {
            return false;
        }
        let name = single_line(raw);
        let next = (!name.is_empty() && name != self.name).then_some(name);
        if next == self.custom_name {
            return false;
        }
        self.custom_name = next;
        true
    }

    pub fn skill_model(&self, skill: &str, declared: Option<&str>) -> Option<String> {
        skill_flag(&self.skill_models, skill, declared, &MODEL_CHOICES)
    }

    pub fn skill_effort(&self, skill: &str, declared: Option<&str>) -> Option<String> {
        skill_flag(&self.skill_efforts, skill, declared, &BARE_EFFORTS)
    }

    pub fn doc_model(&self, path: &str) -> Option<&'static str> {
        chosen(&self.doc_models, path, &MODEL_CHOICES)
    }

    pub fn doc_effort(&self, path: &str) -> Option<&'static str> {
        chosen(&self.doc_efforts, path, &BARE_EFFORTS)
    }

    pub fn folder_override(&self, folder: Folder) -> Option<&str> {
        match folder {
            Folder::Docs => self.docs_dir.as_deref(),
            Folder::Issues => self.issues_dir.as_deref(),
        }
    }

    pub fn folder_override_mut(&mut self, folder: Folder) -> &mut Option<String> {
        match folder {
            Folder::Docs => &mut self.docs_dir,
            Folder::Issues => &mut self.issues_dir,
        }
    }

    pub fn global() -> Self {
        Self {
            id: GLOBAL_ID.to_string(),
            name: "Global".to_string(),
            custom_name: None,
            path: dirs::home_dir().unwrap_or_default(),
            use_worktree: None,
            skill_args: BTreeMap::new(),
            skill_models: BTreeMap::new(),
            skill_efforts: BTreeMap::new(),
            doc_models: BTreeMap::new(),
            doc_efforts: BTreeMap::new(),
            default_shell: None,
            commands: Vec::new(),
            hidden_detected: Vec::new(),
            extras_collapsed: false,
            docs_dir: None,
            issues_dir: None,
            github_account: None,
            git_author: None,
        }
    }

    pub fn is_global(&self) -> bool {
        self.id == GLOBAL_ID
    }

    pub fn is_git_repo(&self) -> bool {
        !self.is_global() && self.path.join(".git").exists()
    }
}

#[cfg(test)]
mod folder_tests {
    use super::*;

    #[test]
    fn folder_paths_stay_inside_the_project() {
        for (raw, expected) in [
            ("docs", "docs"),
            (" ./notes//specs/ ", "notes/specs"),
            (r"notes\specs", "notes/specs"),
            (".github/docs", ".github/docs"),
        ] {
            assert_eq!(normalize_folder(raw).as_deref(), Some(expected), "{raw}");
        }
        for raw in [
            "",
            ".",
            "./",
            "..",
            "../docs",
            "docs/../..",
            ".. /docs",
            "...",
            "/docs",
            r"\\server\share",
            r"C:\docs",
            "C:docs",
        ] {
            assert_eq!(normalize_folder(raw), None, "{raw}");
        }
    }

    #[test]
    fn override_beats_default_beats_builtin() {
        let docs = Folder::Docs;
        assert_eq!(docs.resolve(Some("a"), "b"), "a");
        assert_eq!(docs.resolve(None, "b"), "b");
        assert_eq!(docs.resolve(Some("../a"), "b"), "b");
        assert_eq!(docs.resolve(Some("."), "/b"), "docs");
        assert_eq!(Folder::Issues.resolve(None, ""), "issues");
    }

    #[test]
    fn custom_name_is_cleaned_and_reset_by_blank_or_the_folder_name() {
        let mut p = Project::from_path(PathBuf::from("api"));
        assert_eq!(p.display_name(), "api");
        assert!(p.set_custom_name("  My \r\n\n API  "));
        assert_eq!(p.display_name(), "My API");
        assert_eq!(p.name, "api");
        assert!(!p.set_custom_name("My API"));
        for reset in ["", " \n ", " api "] {
            p.set_custom_name("x");
            assert!(p.set_custom_name(reset), "{reset:?}");
            assert_eq!(p.custom_name, None, "{reset:?}");
        }
        let mut global = Project::global();
        assert!(!global.set_custom_name("Home"));
        assert_eq!(global.display_name(), "Global");
    }

    #[test]
    fn saved_flags_are_optional_and_survive_a_round_trip() {
        let mut p: Project = serde_json::from_str(r#"{"id":"p","name":"n","path":"/p"}"#).unwrap();
        assert!(p.skill_models.is_empty() && p.doc_models.is_empty());
        assert!(p.skill_efforts.is_empty() && p.doc_efforts.is_empty());
        p.skill_models.insert("com".into(), "haiku".into());
        p.doc_models.insert("docs/a.md".into(), "opus".into());
        p.skill_efforts.insert("com".into(), "low".into());
        p.doc_efforts.insert("docs/a.md".into(), "max".into());
        let json = serde_json::to_string(&p).unwrap();
        assert_eq!(serde_json::from_str::<Project>(&json).unwrap(), p);
    }

    #[test]
    fn collapsed_extras_are_saved_only_when_set() {
        let mut p: Project = serde_json::from_str(r#"{"id":"p","name":"n","path":"/p"}"#).unwrap();
        assert!(!p.extras_collapsed);
        assert!(
            !serde_json::to_string(&p)
                .unwrap()
                .contains("extrasCollapsed")
        );
        p.extras_collapsed = true;
        let json = serde_json::to_string(&p).unwrap();
        assert_eq!(serde_json::from_str::<Project>(&json).unwrap(), p);
    }

    #[test]
    fn only_a_known_alias_is_passed_on() {
        let mut p = Project::global();
        for (key, model) in [("a", "haiku"), ("b", "default"), ("c", "gpt")] {
            p.skill_models.insert(key.into(), model.into());
            p.doc_models.insert(key.into(), model.into());
        }
        assert_eq!(p.doc_model("a"), Some("haiku"));
        assert_eq!(p.skill_model("a", None).as_deref(), Some("haiku"));
        for key in ["b", "c", "missing"] {
            assert_eq!(p.doc_model(key), None);
            assert_eq!(p.skill_model(key, None), None);
        }

        for (key, effort) in [("a", "high"), ("b", ""), ("c", "huge")] {
            p.skill_efforts.insert(key.into(), effort.into());
            p.doc_efforts.insert(key.into(), effort.into());
        }
        assert_eq!(p.doc_effort("a"), Some("high"));
        assert_eq!(p.skill_effort("a", None).as_deref(), Some("high"));
        for key in ["b", "c", "missing"] {
            assert_eq!(p.doc_effort(key), None);
            assert_eq!(p.skill_effort(key, None), None);
        }
    }

    #[test]
    fn a_declared_flag_is_used_until_another_is_picked() {
        let mut p = Project::global();
        let declared = Some("claude-opus-5-5");
        assert_eq!(p.skill_model("s", declared).as_deref(), declared);
        for (picked, runs_on) in [(Some("haiku"), Some("haiku")), (None, None)] {
            let entry = skill_entry(picked, declared).unwrap();
            p.skill_models.insert("s".into(), entry.into());
            assert_eq!(p.skill_model("s", declared).as_deref(), runs_on);
        }
        assert_eq!(skill_entry(declared, declared), None);
        assert_eq!(skill_entry(None, None), None);

        let declared = Some("high");
        assert_eq!(p.skill_effort("s", declared).as_deref(), declared);
        for (picked, runs_on) in [(Some("low"), Some("low")), (None, None)] {
            let entry = skill_entry(picked, declared).unwrap();
            p.skill_efforts.insert("s".into(), entry.into());
            assert_eq!(p.skill_effort("s", declared).as_deref(), runs_on);
        }
        assert_eq!(skill_entry(declared, declared), None);
    }

    #[test]
    fn override_of_the_wrong_type_is_ignored() {
        let p: Project = serde_json::from_str(
            r#"{"id":"p","name":"n","path":"/p","docsDir":["x"],"issuesDir":"bugs"}"#,
        )
        .unwrap();
        assert_eq!(p.docs_dir, None);
        assert_eq!(p.issues_dir.as_deref(), Some("bugs"));
    }
}

/// Short unique id (`prefix` + unix millis + counter), good enough for local file names.
pub fn new_id(prefix: &str) -> String {
    use std::sync::atomic::{AtomicU32, Ordering};
    static N: AtomicU32 = AtomicU32::new(0);
    let ms = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_millis())
        .unwrap_or(0);
    format!("{prefix}{ms:x}{:x}", N.fetch_add(1, Ordering::Relaxed))
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SessionStatus {
    /// Spawned, no hook has reported yet.
    Starting,
    /// A prompt was submitted and Claude is working (`UserPromptSubmit`).
    Working,
    /// Claude is waiting for the user (`Notification`).
    NeedsInput,
    /// The turn is over (`Stop`, `StopFailure`).
    Idle,
    Exited,
}

/// The Claude Code hook events the app listens to.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum HookEvent {
    Notification,
    Stop,
    /// The turn died on an API error.
    StopFailure,
    UserPromptSubmit,
}

impl HookEvent {
    pub const ALL: [HookEvent; 4] = [
        Self::Notification,
        Self::Stop,
        Self::StopFailure,
        Self::UserPromptSubmit,
    ];

    pub fn name(self) -> &'static str {
        match self {
            Self::Notification => "Notification",
            Self::Stop => "Stop",
            Self::StopFailure => "StopFailure",
            Self::UserPromptSubmit => "UserPromptSubmit",
        }
    }

    pub fn parse(s: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|e| e.name() == s.trim())
    }

    pub fn status(self) -> SessionStatus {
        match self {
            Self::Notification => SessionStatus::NeedsInput,
            Self::Stop | Self::StopFailure => SessionStatus::Idle,
            Self::UserPromptSubmit => SessionStatus::Working,
        }
    }
}

pub use claude_spm::DoctorReport;

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn hook_events_map_to_status() {
        assert_eq!(HookEvent::parse("Stop\r\n"), Some(HookEvent::Stop));
        assert_eq!(HookEvent::Stop.status(), SessionStatus::Idle);
        assert_eq!(
            HookEvent::parse("StopFailure"),
            Some(HookEvent::StopFailure)
        );
        assert_eq!(HookEvent::Notification.status(), SessionStatus::NeedsInput);
        assert_eq!(HookEvent::parse("nope"), None);
    }

    #[test]
    fn only_slash_commands_without_a_shell_run_in_an_agent() {
        let custom = |command: &str, shell: Option<&str>| CustomCommand {
            id: "c".into(),
            name: "c".into(),
            command: command.into(),
            shell: shell.map(str::to_string),
            model: Some("opus".into()),
            effort: Some("huge".into()),
        };
        for (command, line) in [
            ("/skill", "/skill"),
            ("/skill --flag value", "/skill --flag value"),
            ("/plugin:skill", "/plugin:skill"),
            ("  /skill  ", "/skill"),
        ] {
            assert_eq!(
                custom(command, None).agent_line(),
                Some(line),
                "{command:?}"
            );
        }
        for command in [
            "/",
            "/ x",
            "/usr/bin/env",
            "//server/share",
            "npm run dev",
            "",
        ] {
            assert_eq!(custom(command, None).agent_line(), None, "{command:?}");
        }
        assert_eq!(custom("/skill", Some("pwsh")).agent_line(), None);

        let flags = custom("/skill", None).launch_flags();
        assert_eq!(flags.model.as_deref(), Some("opus"));
        assert_eq!(flags.effort, None);

        let mut terminal = custom("npm run dev", None);
        terminal.drop_unused_flags();
        assert_eq!((terminal.model, terminal.effort), (None, None));
    }
}

#[cfg(test)]
mod author_tests {
    use super::*;

    fn project(extra: &str) -> Project {
        let json = format!(r#"{{"id":"p1","name":"app","path":"/app"{extra}}}"#);
        serde_json::from_str(&json).unwrap()
    }

    #[test]
    fn a_missing_or_malformed_author_reads_as_unset() {
        for extra in [
            "",
            r#","gitAuthor":null"#,
            r#","gitAuthor":"Ada""#,
            r#","gitAuthor":{"name":"Ada"}"#,
            r#","gitAuthor":{"name":1,"email":"a@b"}"#,
        ] {
            assert_eq!(project(extra).git_author, None, "{extra}");
        }
    }

    #[test]
    fn only_a_complete_author_parses() {
        let parsed = GitAuthor::parse(" Zoë\r\nProject ", " zoe@example.com\n").unwrap();
        assert_eq!(parsed.name, "Zoë Project");
        assert_eq!(parsed.email, "zoe@example.com");
        for (name, email) in [
            ("", "a@b"),
            ("  ", "a@b"),
            ("...", "a@b"),
            ("Ada", ""),
            ("Ada <x>", "a@b"),
            ("Ada", "<a@b>"),
            ("Ada", "ada.example.com"),
            ("Ada", "@example.com"),
            ("Ada", "ada@"),
            ("Ada", "ada @example.com"),
        ] {
            assert_eq!(GitAuthor::parse(name, email), None, "{name:?} {email:?}");
        }
    }

    #[test]
    fn an_author_survives_a_round_trip() {
        let saved = project(r#","gitAuthor":{"name":"Ada","email":"ada@example.com"}"#);
        assert_eq!(saved.git_author.as_ref().unwrap().name, "Ada");
        let text = serde_json::to_string(&saved).unwrap();
        assert_eq!(serde_json::from_str::<Project>(&text).unwrap(), saved);
    }
}
