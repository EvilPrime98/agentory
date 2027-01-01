//! User preferences. Client-only, persisted in `<config dir>/Agentory/prefs.json`.

use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

use crate::i18n::LanguagePref;
use crate::model::{Folder, string_or_none};
use crate::ui::theme::ThemePref;

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum SessionView {
    #[default]
    Terminal,
    Chat,
}

impl SessionView {
    pub const ALL: [Self; 2] = [Self::Terminal, Self::Chat];

    pub fn label_key(self) -> &'static str {
        match self {
            Self::Terminal => "sessions.view.terminal",
            Self::Chat => "sessions.view.chat",
        }
    }
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum SpeechLanguage {
    #[default]
    App,
    Auto,
    English,
    Spanish,
}

impl SpeechLanguage {
    pub const ALL: [Self; 4] = [Self::App, Self::Auto, Self::English, Self::Spanish];

    pub fn label_key(self) -> &'static str {
        match self {
            Self::App => "settings.speech.lang_app",
            Self::Auto => "settings.speech.lang_auto",
            Self::English => "settings.language.english",
            Self::Spanish => "settings.language.spanish",
        }
    }
}

pub const MIN_VAD_SILENCE_MS: u32 = 300;
pub const MAX_VAD_SILENCE_MS: u32 = 3000;
pub const VAD_SILENCE_STEP_MS: u32 = 100;
pub const MIN_WORKERS: u32 = 1;
pub const MAX_WORKERS: u32 = 16;
pub const DEFAULT_WORKERS: u32 = 4;
pub const MIN_AUTO_ENTER_MS: u32 = 300;
pub const MAX_AUTO_ENTER_MS: u32 = 5000;
pub const AUTO_ENTER_STEP_MS: u32 = 100;

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct Prefs {
    pub default_view: SessionView,
    /// Program started in each session. Empty means `claude` from PATH.
    pub claude_command: String,
    pub bare_system_prompt: String,
    pub bare_model: String,
    pub bare_effort: String,
    pub workflow_allowed_tools: String,
    /// Offer a git worktree when starting a session in a git project.
    pub ask_worktree: bool,
    pub show_stashes: bool,
    /// Submit the prompt (not just type it) when running a doc from the Docs page.
    pub send_doc_prompt: bool,
    pub doc_prompt: String,
    #[serde(deserialize_with = "string_or_empty")]
    pub docs_dir: String,
    #[serde(deserialize_with = "string_or_empty")]
    pub issues_dir: String,
    pub send_issue_prompt: bool,
    pub issue_prompt: String,
    /// Toast (in-app and Windows) when a session needs input or finishes.
    pub notifications: bool,
    /// Sounds for a finished turn, a session that needs input and a turn that failed.
    pub chimes: bool,
    pub ai_summaries: bool,
    /// Launch agent sessions in Claude Code's fullscreen renderer so the prompt sits at the bottom.
    pub fullscreen_agents: bool,
    /// Self-build was enabled: the source is cloned and the first build finished.
    pub self_build_enabled: bool,
    pub terminal_font_size: f32,
    pub sidebar_collapsed: bool,
    pub hidden_sidebar_pages: Vec<String>,
    /// Id of the shell last opened as a project terminal.
    pub last_shell: String,
    /// Interface language. System follows the OS locale.
    pub language: LanguagePref,
    /// Light or dark palette. System follows the OS appearance.
    pub theme: ThemePref,
    pub speech_enabled: bool,
    pub speech_language: SpeechLanguage,
    pub mic_device: String,
    pub vad_silence_ms: u32,
    pub speech_auto_enter: bool,
    pub speech_auto_enter_ms: u32,
    pub voice_orchestrator: bool,
    pub orchestrator_model: String,
    /// Most task-board workers running at once; further open tasks wait on the board.
    pub max_workers: u32,
    pub shortcut_toggle_fullscreen: String,
    pub shortcut_toggle_sidebar: String,
    pub shortcut_open_skills: String,
    pub shortcut_open_terminal: String,
    pub shortcut_toggle_microphone: String,
    pub shortcut_new_session: String,
    pub shortcut_next_session: String,
    pub shortcut_prev_session: String,
    pub shortcut_capture_idea: String,
    pub shortcut_orchestrator: String,
}

impl Prefs {
    pub fn speech_language_code(&self) -> Option<&'static str> {
        match self.speech_language {
            SpeechLanguage::Auto => None,
            SpeechLanguage::English => Some("en"),
            SpeechLanguage::Spanish => Some("es"),
            SpeechLanguage::App => Some(match self.language.resolve() {
                crate::i18n::Lang::Es => "es",
                crate::i18n::Lang::En => "en",
            }),
        }
    }

    pub fn folder(&self, folder: Folder) -> &str {
        match folder {
            Folder::Docs => &self.docs_dir,
            Folder::Issues => &self.issues_dir,
        }
    }

    pub fn folder_mut(&mut self, folder: Folder) -> &mut String {
        match folder {
            Folder::Docs => &mut self.docs_dir,
            Folder::Issues => &mut self.issues_dir,
        }
    }

    pub fn doc_prompt_for(&self, root_relative_path: &str) -> String {
        let t = self.doc_prompt.trim();
        let t = if t.is_empty() { DEFAULT_DOC_PROMPT } else { t };
        without_docs_prefix(t).replace("{doc}", root_relative_path)
    }

    pub fn issue_prompt_for(&self, path: &str, number: u64, title: &str) -> String {
        let t = self.issue_prompt.trim();
        let t = if t.is_empty() {
            DEFAULT_ISSUE_PROMPT
        } else {
            t
        };
        t.replace("{issue}", path)
            .replace("{number}", &number.to_string())
            .replace("{title}", title)
    }
}

impl Default for Prefs {
    fn default() -> Self {
        Self {
            default_view: SessionView::Terminal,
            claude_command: String::new(),
            bare_system_prompt: String::new(),
            bare_model: String::new(),
            bare_effort: String::new(),
            workflow_allowed_tools: DEFAULT_WORKFLOW_TOOLS.into(),
            ask_worktree: true,
            show_stashes: true,
            send_doc_prompt: false,
            doc_prompt: DEFAULT_DOC_PROMPT.into(),
            docs_dir: Folder::Docs.builtin().into(),
            issues_dir: Folder::Issues.builtin().into(),
            send_issue_prompt: false,
            issue_prompt: DEFAULT_ISSUE_PROMPT.into(),
            notifications: true,
            chimes: true,
            ai_summaries: false,
            fullscreen_agents: true,
            self_build_enabled: false,
            terminal_font_size: 13.0,
            sidebar_collapsed: false,
            hidden_sidebar_pages: Vec::new(),
            last_shell: String::new(),
            language: LanguagePref::System,
            theme: ThemePref::System,
            speech_enabled: false,
            speech_language: SpeechLanguage::App,
            mic_device: String::new(),
            vad_silence_ms: 800,
            speech_auto_enter: false,
            speech_auto_enter_ms: 1000,
            voice_orchestrator: false,
            orchestrator_model: "sonnet".into(),
            max_workers: DEFAULT_WORKERS,
            shortcut_toggle_fullscreen: "f11".into(),
            shortcut_toggle_sidebar: "ctrl-alt-b".into(),
            shortcut_open_skills: "ctrl-alt-s".into(),
            shortcut_open_terminal: "ctrl-alt-t".into(),
            shortcut_toggle_microphone: "ctrl-alt-m".into(),
            shortcut_new_session: "ctrl-alt-n".into(),
            shortcut_next_session: "ctrl-tab".into(),
            shortcut_prev_session: "ctrl-shift-tab".into(),
            shortcut_capture_idea: "ctrl-alt-i".into(),
            shortcut_orchestrator: "ctrl-alt-o".into(),
        }
    }
}

pub const DEFAULT_WORKFLOW_TOOLS: &str = "Bash(cargo:*) Bash(git:*) Bash(graphify:*)";

pub const BARE_EFFORTS: [&str; 6] = ["", "low", "medium", "high", "xhigh", "max"];

pub const DEFAULT_DOC_PROMPT: &str = "@{doc} -> implement";

fn string_or_empty<'de, D: serde::Deserializer<'de>>(d: D) -> Result<String, D::Error> {
    Ok(string_or_none(d)?.unwrap_or_default())
}

fn without_docs_prefix(template: &str) -> String {
    const OLD: &str = "docs/{doc}";
    let mut parts = template.split(OLD);
    let mut out = parts.next().unwrap_or_default().to_string();
    for part in parts {
        let in_name = out.ends_with(|c: char| c.is_alphanumeric() || c == '-' || c == '_');
        out.push_str(if in_name { OLD } else { "{doc}" });
        out.push_str(part);
    }
    out
}

pub const DEFAULT_ISSUE_PROMPT: &str = "Investigate this @{issue}";

pub const MIN_FONT: f32 = 9.0;
pub const MAX_FONT: f32 = 28.0;

pub const CONFIG_DIR_ENV: &str = "AGENTORY_CONFIG_DIR";

pub type Map = serde_json::Map<String, serde_json::Value>;

pub fn config_dir() -> Option<PathBuf> {
    match std::env::var_os(CONFIG_DIR_ENV) {
        Some(dir) if !dir.is_empty() => Some(PathBuf::from(dir)),
        _ => Some(dirs::config_dir()?.join("Agentory")),
    }
}

pub const FILE_NAME: &str = "prefs.json";

fn path() -> Option<PathBuf> {
    Some(config_dir()?.join(FILE_NAME))
}

pub fn read_map() -> std::io::Result<Map> {
    let p = path().ok_or_else(|| std::io::Error::other("no config directory"))?;
    read_map_at(&p)
}

pub(crate) fn read_map_at(p: &Path) -> std::io::Result<Map> {
    match std::fs::read_to_string(p) {
        Ok(s) => match serde_json::from_str(&s) {
            Ok(serde_json::Value::Object(m)) => Ok(m),
            _ => Err(std::io::Error::new(
                std::io::ErrorKind::InvalidData,
                format!("{} is not a JSON object", p.display()),
            )),
        },
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(Map::new()),
        Err(e) => Err(e),
    }
}

pub fn write_map(map: &Map) -> std::io::Result<()> {
    let p = path().ok_or_else(|| std::io::Error::other("no config directory"))?;
    write_map_at(&p, map)
}

pub(crate) fn write_map_at(p: &Path, map: &Map) -> std::io::Result<()> {
    if let Some(dir) = p.parent() {
        std::fs::create_dir_all(dir)?;
    }
    let json = serde_json::to_string_pretty(map).map_err(std::io::Error::other)?;
    let tmp = p.with_extension(format!("json.tmp{}", std::process::id()));
    std::fs::write(&tmp, json)?;
    std::fs::rename(&tmp, p).inspect_err(|_| {
        let _ = std::fs::remove_file(&tmp);
    })
}

pub fn to_map(prefs: &Prefs) -> Map {
    match serde_json::to_value(prefs) {
        Ok(serde_json::Value::Object(m)) => m,
        _ => Map::new(),
    }
}

impl Prefs {
    pub fn load() -> Self {
        path()
            .and_then(|p| std::fs::read_to_string(p).ok())
            .and_then(|s| serde_json::from_str(&s).ok())
            .unwrap_or_default()
    }

    pub fn save_changes(before: &Prefs, after: &Prefs) -> Prefs {
        let (old, new) = (to_map(before), to_map(after));
        let mut file = read_map().unwrap_or_else(|_| new.clone());
        for (k, v) in &new {
            if old.get(k) != Some(v) {
                file.insert(k.clone(), v.clone());
            }
        }
        if let Err(e) = write_map(&file) {
            tracing::warn!("could not save prefs: {e}");
            return after.clone();
        }
        serde_json::from_value(serde_json::Value::Object(file)).unwrap_or_else(|_| after.clone())
    }

    /// The command to start, `claude` unless overridden.
    pub fn program(&self) -> &str {
        let c = self.claude_command.trim();
        if c.is_empty() { "claude" } else { c }
    }
}

/// Entity wrapper around the persisted [`Prefs`].
pub struct PrefsStore {
    pub prefs: Prefs,
    _watcher: Option<notify::RecommendedWatcher>,
}

impl PrefsStore {
    pub fn load() -> Self {
        Self {
            prefs: Prefs::load(),
            _watcher: None,
        }
    }

    /// Mutate a persisted preference and write it out.
    pub fn update(&mut self, cx: &mut gpui::Context<Self>, change: impl FnOnce(&mut Prefs)) {
        let before = self.prefs.clone();
        change(&mut self.prefs);
        self.prefs.font_clamp();
        self.prefs = Prefs::save_changes(&before, &self.prefs);
        cx.notify();
    }

    fn reload(&mut self, cx: &mut gpui::Context<Self>) {
        let fresh = Prefs::load();
        if fresh != self.prefs {
            self.prefs = fresh;
            cx.notify();
        }
    }

    pub fn watch(&mut self, cx: &mut gpui::Context<Self>) {
        use futures_util::StreamExt as _;
        use notify::Watcher as _;

        let Some(dir) = config_dir() else { return };
        let _ = std::fs::create_dir_all(&dir);
        let (tx, mut rx) = futures_channel::mpsc::unbounded::<()>();
        let watcher = notify::recommended_watcher(move |ev: notify::Result<notify::Event>| {
            let touches_prefs = ev.is_ok_and(|ev| {
                ev.paths
                    .iter()
                    .any(|p| p.file_name().is_some_and(|n| n == FILE_NAME))
            });
            if touches_prefs {
                let _ = tx.unbounded_send(());
            }
        });
        let mut watcher = match watcher {
            Ok(w) => w,
            Err(e) => return tracing::warn!("could not watch prefs: {e}"),
        };
        if let Err(e) = watcher.watch(&dir, notify::RecursiveMode::NonRecursive) {
            return tracing::warn!("could not watch {}: {e}", dir.display());
        }
        self._watcher = Some(watcher);
        cx.spawn(async move |this, cx| {
            while rx.next().await.is_some() {
                cx.background_executor()
                    .timer(std::time::Duration::from_millis(150))
                    .await;
                while rx.try_recv().is_ok() {}
                if this.update(cx, |this, cx| this.reload(cx)).is_err() {
                    break;
                }
            }
        })
        .detach();
    }
}

impl Prefs {
    fn font_clamp(&mut self) {
        self.terminal_font_size = self.terminal_font_size.clamp(MIN_FONT, MAX_FONT);
        self.vad_silence_ms = self
            .vad_silence_ms
            .clamp(MIN_VAD_SILENCE_MS, MAX_VAD_SILENCE_MS);
        self.speech_auto_enter_ms = self
            .speech_auto_enter_ms
            .clamp(MIN_AUTO_ENTER_MS, MAX_AUTO_ENTER_MS);
        self.max_workers = self.max_workers.clamp(MIN_WORKERS, MAX_WORKERS);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn partial_files_fall_back_to_defaults() {
        let p: Prefs = serde_json::from_str(r#"{"notifications":false}"#).unwrap();
        assert!(!p.notifications);
        assert!(p.chimes);
        assert!(p.ask_worktree);
        assert!(p.show_stashes);
        assert!(!p.send_doc_prompt);
        assert!(!p.self_build_enabled);
        assert_eq!(p.terminal_font_size, 13.0);
        assert_eq!(p.program(), "claude");
    }

    #[test]
    fn issue_prompt_replaces_placeholders_and_falls_back() {
        let mut p = Prefs::default();
        assert_eq!(
            p.issue_prompt_for("/t/a.md", 7, "Bug"),
            "Investigate this @/t/a.md"
        );
        p.issue_prompt = "fix #{number} {title}: @{issue}".into();
        assert_eq!(
            p.issue_prompt_for("/t/a.md", 7, "Bug"),
            "fix #7 Bug: @/t/a.md"
        );
        p.issue_prompt = "  ".into();
        assert_eq!(p.issue_prompt_for("x", 1, "t"), "Investigate this @x");
    }

    #[test]
    fn doc_prompt_takes_a_project_path_and_reads_old_templates() {
        let mut p = Prefs::default();
        assert_eq!(p.doc_prompt_for("notes/a.md"), "@notes/a.md -> implement");
        for (saved, expected) in [
            ("@docs/{doc} -> implement", "@notes/a.md -> implement"),
            ("docs/{doc} and ./docs/{doc}", "notes/a.md and ./notes/a.md"),
            ("mydocs/{doc}", "mydocs/notes/a.md"),
            ("  ", "@notes/a.md -> implement"),
        ] {
            p.doc_prompt = saved.into();
            assert_eq!(p.doc_prompt_for("notes/a.md"), expected, "{saved}");
        }
    }

    #[test]
    fn folders_default_and_ignore_values_of_the_wrong_type() {
        let p: Prefs = serde_json::from_str("{}").unwrap();
        assert_eq!(
            (p.docs_dir.as_str(), p.issues_dir.as_str()),
            ("docs", "issues")
        );
        let p: Prefs = serde_json::from_str(r#"{"docsDir":5,"theme":"light"}"#).unwrap();
        assert_eq!(p.theme, ThemePref::Light);
        assert_eq!(Folder::Docs.resolve(None, p.folder(Folder::Docs)), "docs");
    }

    #[test]
    fn language_defaults_to_system_and_round_trips() {
        assert_eq!(Prefs::default().language, LanguagePref::System);
        let p: Prefs = serde_json::from_str(r#"{"language":"spanish"}"#).unwrap();
        assert_eq!(p.language, LanguagePref::Spanish);
    }

    #[test]
    fn theme_defaults_to_system_and_round_trips() {
        assert_eq!(Prefs::default().theme, ThemePref::System);
        let p: Prefs = serde_json::from_str(r#"{"theme":"light"}"#).unwrap();
        assert_eq!(p.theme, ThemePref::Light);
        let json = serde_json::to_string(&Prefs {
            theme: ThemePref::Dark,
            ..Default::default()
        })
        .unwrap();
        assert!(json.contains(r#""theme":"dark""#));
    }

    #[test]
    fn speech_prefs_default_and_language_code() {
        let p = Prefs::default();
        assert!(!p.speech_enabled);
        assert_eq!(p.vad_silence_ms, 800);
        assert!(!p.speech_auto_enter);
        assert_eq!(p.speech_auto_enter_ms, 1000);
        let old: Prefs = serde_json::from_str(r#"{"speechEnabled":true}"#).unwrap();
        assert!(!old.speech_auto_enter);
        assert_eq!(old.speech_auto_enter_ms, 1000);
        let p: Prefs =
            serde_json::from_str(r#"{"speechLanguage":"auto","vadSilenceMs":1200}"#).unwrap();
        assert_eq!(p.speech_language_code(), None);
        assert_eq!(p.vad_silence_ms, 1200);
        let p = Prefs {
            speech_language: SpeechLanguage::Spanish,
            ..Default::default()
        };
        assert_eq!(p.speech_language_code(), Some("es"));
    }

    #[test]
    fn font_size_is_clamped() {
        let mut p = Prefs {
            terminal_font_size: 99.0,
            ..Default::default()
        };
        p.font_clamp();
        assert_eq!(p.terminal_font_size, MAX_FONT);
    }
}

#[cfg(test)]
mod persistence_tests {
    use super::*;

    #[test]
    fn atomic_write_replaces_file_and_leaves_no_temp() {
        let dir = std::env::temp_dir().join(format!("agentory-prefs-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let p = dir.join(FILE_NAME);
        let mut m = Map::new();
        m.insert("a".into(), 1.into());
        write_map_at(&p, &m).unwrap();
        m.insert("b".into(), 2.into());
        write_map_at(&p, &m).unwrap();
        assert_eq!(read_map_at(&p).unwrap(), m);
        assert_eq!(std::fs::read_dir(&dir).unwrap().count(), 1);
        assert!(read_map_at(&dir.join("missing.json")).unwrap().is_empty());
    }

    #[test]
    fn save_changes_merges_only_changed_keys() {
        let dir = std::env::temp_dir().join(format!("agentory-merge-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        unsafe { std::env::set_var(CONFIG_DIR_ENV, &dir) };

        std::fs::write(
            dir.join(FILE_NAME),
            r#"{"theme":"dark","notifications":true}"#,
        )
        .unwrap();
        let before = Prefs::default();
        let after = Prefs {
            notifications: false,
            ..Prefs::default()
        };
        let merged = Prefs::save_changes(&before, &after);
        assert_eq!(merged.theme, ThemePref::Dark);
        assert!(!merged.notifications);
        assert_eq!(Prefs::load(), merged);

        let after2 = Prefs {
            theme: ThemePref::Light,
            ..merged.clone()
        };
        assert_eq!(
            Prefs::save_changes(&merged, &after2).theme,
            ThemePref::Light
        );
        unsafe { std::env::remove_var(CONFIG_DIR_ENV) };
    }
}
