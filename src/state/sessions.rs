//! Claude Code sessions: one PTY-backed terminal each, grouped by project, with a status fed by
//! the hooks (see `platform::status`).

use std::path::{Path, PathBuf};
use std::time::{Duration, Instant, SystemTime};

use gpui::{App, AppContext as _, Context, Entity, EventEmitter, Subscription, Window};

use crate::app::AppRoot;
use crate::backend::account::{self, Profile};
use crate::backend::claude_settings;
use crate::backend::git::{self, Merged, Worktree};
use crate::backend::spm;
use crate::backend::transcripts;
use crate::i18n::{t, t_args};
use crate::model::{HookEvent, LaunchFlags, Project, SessionStatus, new_id};
use crate::platform::hooks::{self, Decision};
use crate::platform::pty::{self, SpawnSpec};
use crate::platform::shells::{self, Shell};
use crate::platform::{chime, notify, status};
use crate::route::Route;
use crate::runtime;
use crate::selfbuild::preflight::augmented_path;
use crate::selfbuild::upstream;
use crate::state::Stores;
use crate::state::focus::{FocusSignal, Item, Waiting};
use crate::state::live::Live;
use crate::state::prefs::{Prefs, SessionView};
use crate::ui::chat::{Prompt, detect_prompt, dialog_open};
use crate::ui::confirm::{self, ConfirmOptions};
use crate::ui::terminal::{Terminal, TerminalExited, TerminalTitle};
use crate::ui::toast;
use futures_util::StreamExt as _;

pub const PROJECT_ENV: &str = "AGENTORY_PROJECT";

const POLL_INTERVAL: Duration = Duration::from_millis(500);
const MAX_TITLE_CHARS: usize = 40;
const PREFILL_TIMEOUT: Duration = Duration::from_millis(2500);
const PREFILL_POLL: Duration = Duration::from_millis(25);
const SUBMIT_DELAY: Duration = Duration::from_millis(400);

pub fn new_uuid() -> String {
    use sha2::{Digest, Sha256};
    let seed = format!("{}{}", new_id("u"), std::process::id());
    let mut b: [u8; 16] = Sha256::digest(seed.as_bytes())[..16]
        .try_into()
        .unwrap_or_default();
    b[6] = (b[6] & 0x0f) | 0x40;
    b[8] = (b[8] & 0x3f) | 0x80;
    let h: String = b.iter().map(|x| format!("{x:02x}")).collect();
    format!(
        "{}-{}-{}-{}-{}",
        &h[0..8],
        &h[8..12],
        &h[12..16],
        &h[16..20],
        &h[20..32]
    )
}

/// A session name from a terminal title: status glyphs and spinners stripped, long titles
/// ellipsized. `None` for titles that say nothing about the conversation.
fn clean_title(raw: &str) -> Option<String> {
    let title = raw
        .trim()
        .trim_start_matches(|c: char| !c.is_alphanumeric())
        .trim();
    let lower = title.to_lowercase();
    let generic = title.is_empty()
        || matches!(lower.as_str(), "claude" | "claude code")
        || lower.ends_with(".exe")
        || title.contains(['\\', '/']);
    if generic {
        return None;
    }
    let mut chars = title.chars();
    let head: String = chars.by_ref().take(MAX_TITLE_CHARS).collect();
    Some(if chars.next().is_some() {
        format!("{}…", head.trim_end())
    } else {
        head
    })
}

fn tagged_name(name: String, worktree: bool, bare: bool) -> String {
    if worktree {
        format!("{name} (worktree)")
    } else if bare {
        format!("{name} ({})", t("sessions.bare.tag"))
    } else {
        name
    }
}

fn bare_args(system_prompt: &Path, prefs: &Prefs) -> Vec<String> {
    let mut args = vec![
        "--tools=".to_string(),
        "--strict-mcp-config".to_string(),
        "--setting-sources=".to_string(),
        "--system-prompt-file".to_string(),
        system_prompt.to_string_lossy().into_owned(),
    ];
    for (flag, value) in [
        ("--model", &prefs.bare_model),
        ("--effort", &prefs.bare_effort),
    ] {
        let value = value.trim();
        if !value.is_empty() {
            args.push(flag.to_string());
            args.push(value.to_string());
        }
    }
    args
}

/// Project id of the "Modify Agentory" sessions. It matches no entry of the projects store, so
/// those sessions never show under a user project.
pub const SELF_PROJECT_ID: &str = "agentory-self";
const SELF_PROJECT_NAME: &str = "Agentory";
/// Seed prompt of a Modify session. Ends where the user's request goes; not submitted.
const MODIFY_PROMPT: &str = include_str!("../selfbuild/modify_prompt.md");

/// What a session runs: a Claude agent, a plain shell opened from the project's Terminals, or an
/// agent that edits Agentory's own source in a worktree of the self-build clone.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SessionKind {
    Agent,
    Shell,
    SelfModify,
}

impl SessionKind {
    /// Runs an agent CLI (hooks, status and usage apply), as opposed to a plain shell.
    pub fn is_agent(self) -> bool {
        !matches!(self, Self::Shell)
    }
}

#[derive(Clone)]
enum GhAccount {
    Untouched,
    Project(Profile),
}

pub struct Session {
    pub id: String,
    pub kind: SessionKind,
    pub bare: bool,
    pub project_id: String,
    pub name: String,
    pub cwd: PathBuf,
    pub worktree: Option<Worktree>,
    /// Claude's session id when this session was started with `--resume`.
    pub resume_id: Option<String>,
    pub claude_id: Option<String>,
    pub view: SessionView,
    pub status: SessionStatus,
    applied_event_at: Option<SystemTime>,
    answers_when_asked: Option<u64>,
    gh_account: GhAccount,
    pub terminal: Entity<Terminal>,
    pub live: Entity<Live>,
    _exit_sub: Subscription,
    _title_sub: Subscription,
}

pub struct SessionsStore {
    pub items: Vec<Session>,
    pub active: Option<String>,
    /// Bumped on every structural change so observers can memoize.
    pub revision: u64,
    /// Whether the app window is in the foreground (toasts go to Windows when it is not).
    pub app_active: bool,
    pub page_visible: bool,
    hooks: Option<hooks::Server>,
}

impl EventEmitter<FocusSignal> for SessionsStore {}

impl SessionsStore {
    /// Apply a font size to every session's terminal.
    pub fn set_font_size(&mut self, size: f32, cx: &mut Context<Self>) {
        for s in &self.items {
            s.terminal.update(cx, |t, cx| t.set_font_size(size, cx));
        }
    }

    pub fn new(cx: &mut Context<Self>) -> Self {
        cx.spawn(async move |this, cx| {
            loop {
                cx.background_executor().timer(POLL_INTERVAL).await;
                if this.update(cx, |s, cx| s.poll(cx)).is_err() {
                    break;
                }
            }
        })
        .detach();
        let hooks = match hooks::serve() {
            Ok((server, mut events)) => {
                cx.spawn(async move |this, cx| {
                    while let Some(event) = events.next().await {
                        if this.update(cx, |s, cx| s.on_hook(event, cx)).is_err() {
                            break;
                        }
                    }
                })
                .detach();
                Some(server)
            }
            Err(e) => {
                tracing::error!("approvals stay in the terminal, no hook endpoint: {e}");
                None
            }
        };
        Self {
            hooks,
            items: Vec::new(),
            active: None,
            revision: 0,
            app_active: true,
            page_visible: true,
        }
    }

    pub fn set_view(&mut self, id: &str, view: SessionView, cx: &mut Context<Self>) {
        let Some(s) = self.items.iter_mut().find(|s| s.id == id) else {
            return;
        };
        if !s.kind.is_agent() || s.view == view {
            return;
        }
        s.view = view;
        cx.notify();
    }

    pub fn submit(&self, id: &str, text: &str, cx: &mut Context<Self>) {
        let Some(terminal) = self.get(id).map(|s| s.terminal.clone()) else {
            return;
        };
        // Claude Code enters shell mode only when `!` arrives on its own.
        let (shell, text) = match text.strip_prefix('!') {
            Some(rest) => (true, rest),
            None => (false, text),
        };
        let body = if text.contains('\n') {
            format!("\x1b[200~{text}\x1b[201~")
        } else {
            text.to_string()
        };
        if shell {
            terminal.update(cx, |t, _| t.send(b"!"));
        } else {
            terminal.update(cx, |t, _| t.send(body.as_bytes()));
        }
        cx.spawn(async move |_, cx| {
            if shell {
                cx.background_executor().timer(SUBMIT_DELAY).await;
                terminal.update(cx, |t, _| t.send(body.as_bytes()));
            }
            cx.background_executor().timer(SUBMIT_DELAY).await;
            terminal.update(cx, |t, _| t.send(b"\r"));
        })
        .detach();
    }

    pub fn get(&self, id: &str) -> Option<&Session> {
        self.items.iter().find(|s| s.id == id)
    }

    pub fn active_session(&self) -> Option<&Session> {
        self.active.as_deref().and_then(|id| self.get(id))
    }

    pub fn for_project<'a>(&'a self, project_id: &'a str) -> impl Iterator<Item = &'a Session> {
        self.items
            .iter()
            .filter(move |s| s.project_id == project_id)
    }

    /// The "Modify Agentory" sessions.
    pub fn modifying(&self) -> impl Iterator<Item = &Session> {
        self.for_project(SELF_PROJECT_ID)
            .filter(|s| s.kind == SessionKind::SelfModify)
    }

    pub fn agents<'a>(&'a self, project_id: &'a str) -> impl Iterator<Item = &'a Session> {
        self.for_project(project_id)
            .filter(|s| s.kind == SessionKind::Agent)
    }

    /// Sessions whose process is still running.
    pub fn running(&self) -> usize {
        self.items
            .iter()
            .filter(|s| s.status != SessionStatus::Exited)
            .count()
    }

    pub fn select(&mut self, id: &str, cx: &mut Context<Self>) {
        if self.active.as_deref() != Some(id) && self.get(id).is_some() {
            self.active = Some(id.to_string());
            self.revision += 1;
            cx.notify();
        }
    }

    /// Select the next (or previous) session, wrapping around.
    pub fn cycle(&mut self, forward: bool, cx: &mut Context<Self>) {
        let n = self.items.len();
        if n < 2 {
            return;
        }
        let at = self
            .active
            .as_deref()
            .and_then(|id| self.items.iter().position(|s| s.id == id))
            .unwrap_or(0);
        let next = if forward {
            (at + 1) % n
        } else {
            (at + n - 1) % n
        };
        let id = self.items[next].id.clone();
        self.select(&id, cx);
    }

    /// The live Agentory session that resumed Claude session `resume_id`, if any.
    pub fn resumed(&self, resume_id: &str) -> Option<&Session> {
        self.items.iter().find(|s| {
            s.status != SessionStatus::Exited && s.resume_id.as_deref() == Some(resume_id)
        })
    }

    pub fn on_other_account(&self, project_id: &str, profile: &Profile) -> usize {
        self.for_project(project_id)
            .filter(|s| s.status != SessionStatus::Exited)
            .filter(|s| matches!(&s.gh_account, GhAccount::Project(p) if p != profile))
            .count()
    }

    /// Start a session. `id` is shared with the worktree (if any) so both are easy to correlate.
    #[allow(clippy::too_many_arguments)]
    pub fn start(
        &mut self,
        project: &Project,
        id: String,
        worktree: Option<Worktree>,
        kind: SessionKind,
        prefs: &Prefs,
        input: Option<String>,
        cx: &mut Context<Self>,
    ) -> Result<(), String> {
        self.start_resuming(
            project,
            id,
            worktree,
            kind,
            prefs,
            input,
            LaunchFlags::default(),
            None,
            false,
            false,
            cx,
        )
    }

    #[allow(clippy::too_many_arguments)]
    pub fn start_resuming(
        &mut self,
        project: &Project,
        id: String,
        worktree: Option<Worktree>,
        kind: SessionKind,
        prefs: &Prefs,
        input: Option<String>,
        flags: LaunchFlags,
        resume_id: Option<String>,
        fork: bool,
        bare: bool,
        cx: &mut Context<Self>,
    ) -> Result<(), String> {
        let cwd = worktree
            .as_ref()
            .map_or_else(|| project.path.clone(), |w| w.path.clone());
        let claude_id = resume_id.clone().filter(|_| !fork).unwrap_or_else(new_uuid);
        let (program, args) = if std::env::var_os("AGENTORY_SHELL").is_some() {
            // Dev aid: a plain shell instead of Claude.
            ("powershell.exe".to_string(), Vec::new())
        } else {
            let program = pty::resolve_program(prefs.program()).ok_or_else(|| {
                format!(
                    "`{}` was not found on PATH. Install Claude Code or set the command in Settings.",
                    prefs.program()
                )
            })?;
            let target = self
                .hooks
                .as_ref()
                .and_then(|h| h.register(&id).inspect_err(|e| tracing::warn!("{e}")).ok());
            // `--settings` would replace a configured status line. Bare sessions load none.
            let status_line = bare || !claude_settings::has_status_line(&cwd);
            let settings = status::write_settings(&id, bare, status_line, target.as_ref())
                .map_err(|e| format!("could not write the hook settings: {e}"))?;
            let mut args = vec![
                "--settings".to_string(),
                settings.to_string_lossy().into_owned(),
            ];
            if bare {
                let prompt = status::write_system_prompt(&id, &prefs.bare_system_prompt)
                    .map_err(|e| format!("could not write the system prompt: {e}"))?;
                args.extend(bare_args(&prompt, prefs));
                if resume_id.is_none() || fork {
                    transcripts::mark_bare(&claude_id)
                        .map_err(|e| format!("could not remember the bare session: {e}"))?;
                }
            } else if prefs.claude_command.trim().is_empty() {
                args.push("--append-system-prompt".to_string());
                args.push(crate::cli::AGENT_PROMPT.to_string());
            }
            for (flag, value) in [("--model", flags.model), ("--effort", flags.effort)] {
                if let Some(value) = value {
                    args.push(flag.to_string());
                    args.push(value);
                }
            }
            if let Some(resume) = &resume_id {
                args.push("--resume".to_string());
                args.push(resume.clone());
            }
            if fork {
                args.push("--fork-session".to_string());
            }
            if resume_id.is_none() || fork {
                args.push("--session-id".to_string());
                args.push(claude_id.clone());
            }
            (program.to_string_lossy().into_owned(), args)
        };
        let (rows, cols) = (30, 100);
        let mut env = vec![
            ("AGENTORY_SESSION".into(), id.clone()),
            (
                PROJECT_ENV.into(),
                project.path.to_string_lossy().into_owned(),
            ),
        ];
        if let Some(path) = path_with_shim_dir() {
            env.push(("PATH".into(), path));
        }
        if prefs.chimes {
            env.push((chime::HOOKS_OFF_ENV.into(), "1".into()));
        }
        if prefs.fullscreen_agents {
            env.push(("CLAUDE_CODE_NO_FLICKER".into(), "1".into()));
            env.push(("CLAUDE_CODE_ALT_SCREEN_FULL_REPAINT".into(), "1".into()));
        }
        let profile = Profile::of(project);
        env.extend(account::env_blocking(&profile));
        let spawned = pty::spawn(SpawnSpec {
            program,
            args,
            cwd: cwd.clone(),
            env,
            rows,
            cols,
        })
        .map_err(|e| format!("{e:#}"))?;
        let font_size = prefs.terminal_font_size;
        let wheel_as_pages = prefs.fullscreen_agents && !pty::forwards_fullscreen_modes();
        let terminal = cx.new(|cx| {
            let mut t = Terminal::new(spawned, rows, cols, font_size, cx);
            t.set_wheel_as_pages(wheel_as_pages);
            t
        });

        let n = self
            .for_project(&project.id)
            .filter(|s| s.kind == kind && s.bare == bare)
            .count()
            + 1;
        let name = tagged_name(
            format!("{} #{n}", project.display_name()),
            worktree.is_some(),
            bare,
        );
        let exit_id = id.clone();
        let exit_sub = cx.subscribe(&terminal, move |this, _, _: &TerminalExited, cx| {
            this.set_status(&exit_id, SessionStatus::Exited, cx);
        });
        let title_id = id.clone();
        let title_sub = cx.subscribe(&terminal, move |this, _, ev: &TerminalTitle, cx| {
            this.set_title(&title_id, &ev.0, cx);
        });
        self.items.push(Session {
            id: id.clone(),
            kind,
            bare,
            project_id: project.id.clone(),
            name,
            cwd,
            worktree,
            resume_id: resume_id.filter(|_| !fork),
            claude_id: Some(claude_id),
            view: prefs.default_view,
            status: SessionStatus::Starting,
            applied_event_at: None,
            answers_when_asked: None,
            gh_account: GhAccount::Project(profile),
            terminal,
            live: cx.new(|_| Live::default()),
            _exit_sub: exit_sub,
            _title_sub: title_sub,
        });
        self.active = Some(id.clone());
        self.revision += 1;
        cx.notify();
        if let Some(text) = input {
            cx.emit(FocusSignal::Started {
                project_id: project.id.clone(),
                input: text.clone(),
            });
            self.prefill(&id, text, cx);
        }
        Ok(())
    }

    /// Type `text` into the agent's input, and submit it if it ends in `\r`. Waits until the
    /// terminal turns on bracketed paste, or `PREFILL_TIMEOUT` for one that never does.
    pub fn prefill(&self, id: &str, text: String, cx: &mut Context<Self>) {
        let Some(terminal) = self.get(id).map(|s| s.terminal.clone()) else {
            return;
        };
        let deadline = Instant::now() + PREFILL_TIMEOUT;
        cx.spawn(async move |_, cx| {
            while Instant::now() < deadline
                && !terminal.read_with(cx, |t, _| t.bracketed_paste() || t.exited)
            {
                cx.background_executor().timer(PREFILL_POLL).await;
            }
            let (body, submit) = match text.strip_suffix('\r') {
                Some(body) => (body.to_string(), true),
                None => (text, false),
            };
            terminal.update(cx, |t, _| t.send(body.as_bytes()));
            if submit {
                cx.background_executor().timer(SUBMIT_DELAY).await;
                terminal.update(cx, |t, _| t.send(b"\r"));
            }
        })
        .detach();
    }

    /// Open a plain shell in `cwd`. It is removed again when the shell exits.
    pub fn start_shell(
        &mut self,
        project: &Project,
        shell: &Shell,
        cwd: PathBuf,
        font_size: f32,
        cx: &mut Context<Self>,
    ) -> Result<(), String> {
        let account = GhAccount::Project(Profile::of(project));
        self.open_shell(project, shell, cwd, font_size, account, cx)
    }

    fn open_shell(
        &mut self,
        project: &Project,
        shell: &Shell,
        cwd: PathBuf,
        font_size: f32,
        account: GhAccount,
        cx: &mut Context<Self>,
    ) -> Result<(), String> {
        let id = new_id("t");
        let (rows, cols) = (30, 100);
        let env = match &account {
            GhAccount::Project(profile) => account::env_blocking(profile),
            GhAccount::Untouched => vec![(
                "PATH".into(),
                augmented_path().to_string_lossy().into_owned(),
            )],
        };
        let spawned = pty::spawn(SpawnSpec {
            program: shell.program.to_string_lossy().into_owned(),
            args: shell.args.clone(),
            cwd: cwd.clone(),
            env,
            rows,
            cols,
        })
        .map_err(|e| format!("{e:#}"))?;
        let terminal = cx.new(|cx| Terminal::new(spawned, rows, cols, font_size, cx));
        let exit_id = id.clone();
        let exit_sub = cx.subscribe(&terminal, move |this, _, _: &TerminalExited, cx| {
            this.close(&exit_id, cx);
        });
        let title_id = id.clone();
        let title_sub = cx.subscribe(&terminal, move |this, _, ev: &TerminalTitle, cx| {
            this.set_title(&title_id, &ev.0, cx);
        });
        self.items.push(Session {
            id: id.clone(),
            kind: SessionKind::Shell,
            bare: false,
            project_id: project.id.clone(),
            name: shell.label.to_string(),
            cwd,
            worktree: None,
            resume_id: None,
            claude_id: None,
            view: SessionView::Terminal,
            status: SessionStatus::Starting,
            applied_event_at: None,
            answers_when_asked: None,
            gh_account: account,
            terminal,
            live: cx.new(|_| Live::default()),
            _exit_sub: exit_sub,
            _title_sub: title_sub,
        });
        self.active = Some(id);
        self.revision += 1;
        cx.notify();
        Ok(())
    }

    pub fn close(&mut self, id: &str, cx: &mut Context<Self>) {
        let Some(ix) = self.items.iter().position(|s| s.id == id) else {
            return;
        };
        let session = self.items.remove(ix);
        session.terminal.update(cx, |t, _| t.kill());
        status::cleanup(id);
        if let Some(hooks) = &self.hooks {
            hooks.unregister(id);
        }
        if let Some(claude_id) = session.claude_id
            && self.find_conversation(&claude_id).is_none()
        {
            cx.emit(FocusSignal::Handled { claude_id });
        }
        if self.active.as_deref() == Some(id) {
            self.active = self
                .items
                .get(ix.min(self.items.len().saturating_sub(1)))
                .map(|s| s.id.clone());
        }
        self.revision += 1;
        cx.notify();
    }

    /// Close every session of a project (the project was removed).
    pub fn close_project(&mut self, project_id: &str, cx: &mut Context<Self>) {
        let ids: Vec<String> = self.for_project(project_id).map(|s| s.id.clone()).collect();
        for id in ids {
            self.close(&id, cx);
        }
        cx.emit(FocusSignal::ProjectRemoved {
            project_id: project_id.to_string(),
        });
    }

    pub fn find_conversation(&self, claude_id: &str) -> Option<&Session> {
        let holds = |s: &&Session| s.claude_id.as_deref() == Some(claude_id);
        self.items
            .iter()
            .filter(holds)
            .find(|s| s.status != SessionStatus::Exited)
            .or_else(|| self.items.iter().find(holds))
    }

    pub fn watching(&self, claude_id: &str) -> bool {
        self.app_active
            && self.page_visible
            && self
                .active_session()
                .is_some_and(|s| s.claude_id.as_deref() == Some(claude_id))
    }

    pub fn kill_all(&mut self, cx: &mut Context<Self>) {
        for s in &self.items {
            s.terminal.update(cx, |t, _| t.kill());
            status::cleanup(&s.id);
        }
    }

    /// Follow the terminal title; unusable titles keep the current name.
    fn set_title(&mut self, id: &str, raw: &str, cx: &mut Context<Self>) {
        let Some(title) = clean_title(raw) else {
            return;
        };
        let Some(s) = self.items.iter_mut().find(|s| s.id == id) else {
            return;
        };
        let name = tagged_name(title, s.worktree.is_some(), s.bare);
        if s.name != name {
            s.name = name;
            self.revision += 1;
            cx.notify();
        }
    }

    fn set_status(&mut self, id: &str, new: SessionStatus, cx: &mut Context<Self>) {
        let Some(s) = self.items.iter_mut().find(|s| s.id == id) else {
            return;
        };
        let old = s.status;
        if old == new {
            return;
        }
        s.status = new;
        let name = s.name.clone();
        cx.notify();
        self.maybe_notify(id, &name, old, new, cx);
    }

    /// Toast when a session needs input or finishes a turn and the user is not looking at it.
    fn maybe_notify(
        &self,
        id: &str,
        name: &str,
        old: SessionStatus,
        new: SessionStatus,
        cx: &mut Context<Self>,
    ) {
        let (message, title) = match (old, new) {
            (_, SessionStatus::NeedsInput) => (
                "sessions.notify.needs_input",
                "sessions.notify.title.needs_input",
            ),
            (SessionStatus::Working, SessionStatus::Idle) => {
                ("sessions.notify.finished", "sessions.notify.title.finished")
            }
            _ => return,
        };
        self.notify_user(id, name, message, title, cx);
    }

    fn notify_user(
        &self,
        id: &str,
        name: &str,
        message: &str,
        title: &str,
        cx: &mut Context<Self>,
    ) {
        let enabled = cx
            .try_global::<Stores>()
            .is_some_and(|s| s.prefs.read(cx).prefs.notifications);
        let watching = self.app_active && self.active.as_deref() == Some(id);
        if !enabled || watching {
            return;
        }
        let session_id = id.to_string();
        let message = t_args(message, &[("name", name)]);
        toast::success_with(cx, message.clone(), move |window, cx| {
            reveal(&session_id, window, cx)
        });
        if !self.app_active {
            let project = self
                .get(id)
                .and_then(|s| {
                    let stores = cx.try_global::<Stores>()?;
                    stores
                        .projects
                        .read(cx)
                        .get(&s.project_id)
                        .map(|p| p.display_name().to_string())
                })
                .unwrap_or_default();
            let body = if project.is_empty() {
                name.to_string()
            } else {
                t_args(
                    "sessions.notify.body",
                    &[("session", name), ("project", &project)],
                )
            };
            notify::toast(&t(title), &body, id);
        }
    }

    /// Unlike a toast, a chime also plays for the session on screen: the user may be looking away.
    fn chime(event: donechime::Event, cx: &App) {
        if cx
            .try_global::<Stores>()
            .is_some_and(|s| s.prefs.read(cx).prefs.chimes)
        {
            chime::play(event);
        }
    }

    /// Every tick: detect exited children and apply the newest hook event.
    fn poll(&mut self, cx: &mut Context<Self>) {
        let live: Vec<(String, Entity<Terminal>)> = self
            .items
            .iter()
            .filter(|s| s.status != SessionStatus::Exited)
            .map(|s| (s.id.clone(), s.terminal.clone()))
            .collect();
        for (id, terminal) in live {
            terminal.update(cx, |t, cx| t.check_exit(cx));
            // A shell that exits closes itself; it has no hook events.
            let Some(session) = self.get(&id) else {
                continue;
            };
            if session.kind == SessionKind::Shell || session.status == SessionStatus::Exited {
                continue;
            }
            self.follow_clear(&id, cx);
            self.check_answered(&id, cx);
            self.check_requests(&id, cx);
            if let Some((event, at)) = status::read_event(&id) {
                self.apply_event(&id, event, at, cx);
            }
        }
    }

    fn follow_clear(&mut self, id: &str, cx: &mut Context<Self>) {
        let Some(new_id) = status::take_cleared(id) else {
            return;
        };
        let Some(s) = self.items.iter_mut().find(|s| s.id == id) else {
            return;
        };
        s.answers_when_asked = None;
        s.resume_id = None;
        if let Some(old) = s.claude_id.replace(new_id) {
            cx.emit(FocusSignal::Handled { claude_id: old });
        }
        s.live.update(cx, |live, cx| {
            live.end_turn(SystemTime::now());
            cx.notify();
        });
        self.revision += 1;
        cx.notify();
    }

    fn check_answered(&mut self, id: &str, cx: &mut Context<Self>) {
        let Some(s) = self.items.iter_mut().find(|s| s.id == id) else {
            return;
        };
        let answers = s.terminal.read(cx).answers();
        if s.answers_when_asked.is_none_or(|mark| answers == mark) {
            return;
        }
        s.answers_when_asked = None;
        if let Some(claude_id) = s.claude_id.clone() {
            cx.emit(FocusSignal::Handled { claude_id });
        }
    }

    fn apply_event(&mut self, id: &str, event: HookEvent, at: SystemTime, cx: &mut Context<Self>) {
        let Some(s) = self.items.iter_mut().find(|s| s.id == id) else {
            return;
        };
        if s.applied_event_at == Some(at) {
            return;
        }
        s.applied_event_at = Some(at);
        if event == HookEvent::Notification && !s.live.read(cx).requests.is_empty() {
            // The request already told the inbox, with more than the screen shows.
            self.set_status(id, event.status(), cx);
            return;
        }
        if event != HookEvent::Notification {
            s.live.update(cx, |live, cx| {
                live.end_turn(at);
                cx.notify();
            });
        }
        s.answers_when_asked = None;
        let waiting = match event {
            HookEvent::UserPromptSubmit => {
                if let Some(claude_id) = s.claude_id.clone() {
                    cx.emit(FocusSignal::Handled { claude_id });
                }
                None
            }
            HookEvent::Stop => {
                Self::chime(donechime::Event::Stop, cx);
                Some((Waiting::Finished, String::new()))
            }
            HookEvent::StopFailure => {
                Self::chime(donechime::Event::StopFailure, cx);
                let name = s.name.clone();
                s.status = event.status();
                cx.notify();
                self.notify_user(
                    id,
                    &name,
                    "sessions.notify.failed",
                    "sessions.notify.title.failed",
                    cx,
                );
                return;
            }
            HookEvent::Notification => {
                let terminal = s.terminal.read(cx);
                let dialog = detect_prompt(&terminal.screen_text());
                let reminder = s.status == SessionStatus::Idle && dialog.is_none();
                let answers = terminal.answers();
                if !reminder {
                    Self::chime(donechime::Event::Notification, cx);
                }
                (!reminder).then(|| {
                    s.answers_when_asked = Some(answers);
                    match dialog {
                        Some(Prompt::Permission { question, detail }) => {
                            let lines: Vec<&str> = detail.lines().collect();
                            let tail = lines[lines.len().saturating_sub(3)..].join("\n");
                            (Waiting::Permission, format!("{question}\n{tail}"))
                        }
                        _ => (Waiting::Question, String::new()),
                    }
                })
            }
        };
        if let Some((kind, prompt)) = waiting {
            s.tell_inbox(kind, prompt, cx);
        }
        self.set_status(id, event.status(), cx);
    }

    fn on_hook(&mut self, event: hooks::Event, cx: &mut Context<Self>) {
        match event {
            hooks::Event::Permission {
                session,
                tool,
                input,
                suggestions,
                context_window,
                reply,
            } => {
                let Some(s) = self.items.iter_mut().find(|s| s.id == session) else {
                    return;
                };
                let answers = s.terminal.read(cx).answers();
                let (kind, prompt) = describe_request(&tool, &input);
                s.live.update(cx, |live, cx| {
                    live.context_window = context_window.or(live.context_window);
                    live.push(tool, input, suggestions, answers, reply);
                    cx.notify();
                });
                s.answers_when_asked = Some(answers);
                s.tell_inbox(kind, prompt, cx);
                Self::chime(donechime::Event::Notification, cx);
                self.set_status(&session, SessionStatus::NeedsInput, cx);
            }
            hooks::Event::Display {
                session,
                message_id,
                delta,
                context_window,
            } => {
                if let Some(s) = self.get(&session) {
                    s.live.clone().update(cx, |live, cx| {
                        live.context_window = context_window.or(live.context_window);
                        live.write_stream(message_id, &delta);
                        cx.notify();
                    });
                }
            }
        }
    }

    /// A click on a card: the only way a request gets a decision.
    pub fn answer_request(
        &mut self,
        session_id: &str,
        request: u64,
        decision: Decision,
        cx: &mut Context<Self>,
    ) {
        let Some(live) = self.get(session_id).map(|s| s.live.clone()) else {
            return;
        };
        let answered = live.update(cx, |live, cx| {
            cx.notify();
            live.answer(request, decision)
        });
        if answered {
            self.requests_changed(session_id, cx);
        }
    }

    /// The transcript shows `tool` got its result, so it was answered in the terminal.
    pub fn settle_request(
        &mut self,
        session_id: &str,
        tool: &str,
        input: &serde_json::Value,
        cx: &mut Context<Self>,
    ) {
        let Some(live) = self.get(session_id).map(|s| s.live.clone()) else {
            return;
        };
        let settled = live.update(cx, |live, cx| {
            let settled = live.settle(tool, input);
            if settled {
                cx.notify();
            }
            settled
        });
        if settled {
            self.requests_changed(session_id, cx);
        }
    }

    fn check_requests(&mut self, id: &str, cx: &mut Context<Self>) {
        let Some(s) = self.get(id) else {
            return;
        };
        if s.live.read(cx).requests.is_empty() {
            return;
        }
        let terminal = s.terminal.read(cx);
        let (answers, open) = (terminal.answers(), dialog_open(&terminal.screen_text()));
        let gone = s.live.clone().update(cx, |live, cx| {
            let gone = live.poll_screen(answers, open);
            if gone {
                cx.notify();
            }
            gone
        });
        if gone {
            self.requests_changed(id, cx);
        }
    }

    fn requests_changed(&mut self, id: &str, cx: &mut Context<Self>) {
        let Some(s) = self.items.iter_mut().find(|s| s.id == id) else {
            return;
        };
        if !s.live.read(cx).requests.is_empty() {
            return;
        }
        s.answers_when_asked = None;
        if let Some(claude_id) = s.claude_id.clone() {
            cx.emit(FocusSignal::Handled { claude_id });
        }
        if s.status == SessionStatus::NeedsInput {
            self.set_status(id, SessionStatus::Working, cx);
        }
    }
}

impl Session {
    fn tell_inbox(&self, kind: Waiting, prompt: String, cx: &mut Context<SessionsStore>) {
        let Some(claude_id) = self.claude_id.clone() else {
            return;
        };
        cx.emit(FocusSignal::Turn(Box::new(Item {
            claude_id,
            project_id: self.project_id.clone(),
            session_name: self.name.clone(),
            cwd: self.cwd.clone(),
            kind,
            prompt,
            since_ms: 0,
            goal: String::new(),
            result: String::new(),
            question: None,
            summary: None,
            ephemeral: self.kind == SessionKind::SelfModify,
            turn: 0,
            unsummarized: None,
        })));
    }
}

fn describe_request(tool: &str, input: &serde_json::Value) -> (Waiting, String) {
    let text = |v: &serde_json::Value| v.as_str().unwrap_or_default().to_string();
    match tool {
        "AskUserQuestion" => (Waiting::Question, text(&input["questions"][0]["question"])),
        "ExitPlanMode" => (Waiting::Question, t("chat.plan.title")),
        _ => {
            let what = ["command", "file_path", "url"]
                .iter()
                .find_map(|k| input[*k].as_str())
                .unwrap_or_default();
            (Waiting::Permission, format!("{tool}\n{what}"))
        }
    }
}

// ---------------------------------------------------------------------------------------------
// Starting a session from the UI
// ---------------------------------------------------------------------------------------------

/// "New session" for a project. Git projects use the remembered worktree choice; without one they
/// are asked (when `ask_worktree` is on) and the answer can be remembered for the project.
pub fn begin_new(project_id: &str, cx: &mut App) {
    begin_new_input(project_id, None, cx);
}

/// `begin_new`, with `input` typed (not submitted) into the new agent's prompt.
pub fn begin_new_input(project_id: &str, input: Option<String>, cx: &mut App) {
    begin_new_on(project_id, input, LaunchFlags::default(), cx);
}

pub fn begin_new_on(project_id: &str, input: Option<String>, flags: LaunchFlags, cx: &mut App) {
    let stores = cx.global::<Stores>().clone();
    let Some(project) = stores.projects.read(cx).get(project_id).cloned() else {
        return;
    };
    if !project.is_git_repo() {
        launch(stores, project, false, input, flags, cx);
        return;
    }
    if let Some(worktree) = project.use_worktree {
        launch(stores, project, worktree, input, flags, cx);
        return;
    }
    if !stores.prefs.read(cx).prefs.ask_worktree {
        launch(stores, project, false, input, flags, cx);
        return;
    }
    let options = ConfirmOptions::new(
        t("sessions.new"),
        t_args(
            "sessions.ask_worktree.body",
            &[("project", project.display_name())],
        ),
    )
    .labels(
        t("sessions.ask_worktree.worktree"),
        t("sessions.ask_worktree.folder"),
    )
    .checkbox(t("sessions.ask_worktree.remember"), true);
    confirm::ask(cx, options, move |answer, remember, cx| {
        let Some(worktree) = answer else { return };
        if remember {
            stores.projects.update(cx, |p, cx| {
                p.set_use_worktree(&project.id, Some(worktree), cx)
            });
        }
        launch(stores, project, worktree, input, flags, cx);
    });
}

/// Start one session in an explicit mode, ignoring and keeping the remembered choice.
pub fn begin_new_with(project_id: &str, worktree: bool, cx: &mut App) {
    let stores = cx.global::<Stores>().clone();
    let Some(project) = stores.projects.read(cx).get(project_id).cloned() else {
        return;
    };
    let worktree = worktree && project.is_git_repo();
    launch(stores, project, worktree, None, LaunchFlags::default(), cx);
}

pub fn begin_bare(project_id: &str, cx: &mut App) {
    let stores = cx.global::<Stores>().clone();
    let Some(project) = stores.projects.read(cx).get(project_id).cloned() else {
        return;
    };
    let flags = LaunchFlags::default();
    spawn_session(&stores, &project, new_id("s"), None, None, flags, true, cx);
}

/// Resume Claude session `resume_id` in `cwd` as a new agent session, or focus the one already
/// running it. Registered projects are matched by folder; otherwise the session joins `fallback_id`.
/// Returns whether a session is now active.
pub fn resume(resume_id: &str, cwd: PathBuf, fallback_id: &str, cx: &mut App) -> bool {
    let stores = cx.global::<Stores>().clone();
    let live = stores
        .sessions
        .read(cx)
        .resumed(resume_id)
        .map(|s| (s.id.clone(), s.project_id.clone()));
    if let Some((id, project_id)) = live {
        stores
            .projects
            .update(cx, |p, cx| p.select(&project_id, cx));
        stores.sessions.update(cx, |s, cx| s.select(&id, cx));
        return true;
    }
    let project = {
        let projects = stores.projects.read(cx);
        let by_path = projects
            .items
            .iter()
            .find(|p| transcripts::same_dir(&p.path, &cwd));
        by_path.cloned().or_else(|| {
            projects.get(fallback_id).map(|p| Project {
                path: cwd.clone(),
                ..p.clone()
            })
        })
    };
    let Some(project) = project else { return false };
    let prefs = stores.prefs.read(cx).prefs.clone();
    let result = stores.sessions.update(cx, |s, cx| {
        s.start_resuming(
            &project,
            new_id("s"),
            None,
            SessionKind::Agent,
            &prefs,
            None,
            LaunchFlags::default(),
            Some(resume_id.to_string()),
            false,
            transcripts::is_bare(resume_id),
            cx,
        )
    });
    match result {
        Ok(()) => {
            stores
                .projects
                .update(cx, |p, cx| p.select(&project.id, cx));
            true
        }
        Err(e) => {
            tracing::error!("could not resume a session: {e}");
            toast::error(cx, e);
            false
        }
    }
}

pub fn fork(id: &str, cx: &mut App) {
    let stores = cx.global::<Stores>().clone();
    let Some((claude_id, project_id, cwd, bare)) = stores.sessions.read(cx).get(id).and_then(|s| {
        Some((
            s.claude_id.clone()?,
            s.project_id.clone(),
            s.cwd.clone(),
            s.bare,
        ))
    }) else {
        return;
    };
    let Some(mut project) = stores.projects.read(cx).get(&project_id).cloned() else {
        return;
    };
    project.path = cwd;
    let prefs = stores.prefs.read(cx).prefs.clone();
    let result = stores.sessions.update(cx, |s, cx| {
        s.start_resuming(
            &project,
            new_id("s"),
            None,
            SessionKind::Agent,
            &prefs,
            None,
            LaunchFlags::default(),
            Some(claude_id),
            true,
            bare,
            cx,
        )
    });
    if let Err(e) = result {
        tracing::error!("could not fork a session: {e}");
        toast::error(cx, e);
    }
}

pub fn open_conversation(claude_id: &str, cwd: PathBuf, project_id: &str, cx: &mut App) -> bool {
    let stores = cx.global::<Stores>().clone();
    let live = stores
        .sessions
        .read(cx)
        .find_conversation(claude_id)
        .filter(|s| s.status != SessionStatus::Exited)
        .map(|s| (s.id.clone(), s.project_id.clone()));
    let Some((id, project_id)) = live else {
        return resume(claude_id, cwd, project_id, cx);
    };
    stores
        .projects
        .update(cx, |p, cx| p.select(&project_id, cx));
    stores.sessions.update(cx, |s, cx| s.select(&id, cx));
    true
}

/// Where a project terminal starts.
pub enum ShellDir {
    Project,
    Worktree(PathBuf),
}

/// Open a terminal for a project. `shell` is a `Shell::id`; `None` is the remembered (default) one.
pub fn begin_shell(project_id: &str, shell: Option<&str>, dir: ShellDir, cx: &mut App) {
    let stores = cx.global::<Stores>().clone();
    let Some(project) = stores.projects.read(cx).get(project_id).cloned() else {
        return;
    };
    let prefs = stores.prefs.read(cx).prefs.clone();
    let shells = shells::detect();
    let Some(shell) = shells::pick(&shells, shell.unwrap_or(&prefs.last_shell)) else {
        toast::invalid(cx, t("sessions.no_shell"));
        return;
    };
    let cwd = match dir {
        ShellDir::Project => project.path.clone(),
        ShellDir::Worktree(path) => path,
    };
    let result = stores.sessions.update(cx, |s, cx| {
        s.start_shell(&project, shell, cwd, prefs.terminal_font_size, cx)
    });
    match result {
        Ok(()) => {
            let id = shell.id.to_string();
            stores
                .prefs
                .update(cx, |p, cx| p.update(cx, |p| p.last_shell = id));
        }
        Err(e) => {
            tracing::error!("could not open a terminal: {e}");
            toast::error(cx, e);
        }
    }
}

/// A terminal running `gh auth login`. It gets no project account, which `gh` would refuse to
/// sign in over.
pub fn begin_gh_login(project_id: &str, cx: &mut App) {
    let stores = cx.global::<Stores>().clone();
    let Some(project) = stores.projects.read(cx).get(project_id).cloned() else {
        return;
    };
    let prefs = stores.prefs.read(cx).prefs.clone();
    // WSL has its own `gh`, whose accounts the app cannot see.
    let mut shells = shells::detect();
    shells.retain(|s| s.id != "wsl");
    let Some(shell) = shells::pick(&shells, &prefs.last_shell) else {
        toast::invalid(cx, t("sessions.no_shell"));
        return;
    };
    let result = stores.sessions.update(cx, |s, cx| {
        let cwd = project.path.clone();
        s.open_shell(
            &project,
            shell,
            cwd,
            prefs.terminal_font_size,
            GhAccount::Untouched,
            cx,
        )?;
        if let Some(id) = s.active.clone() {
            s.submit(&id, "gh auth login --hostname github.com", cx);
        }
        Ok::<_, String>(())
    });
    if let Err(e) = result {
        tracing::error!("could not open a terminal: {e}");
        toast::error(cx, e);
    }
}

pub fn begin_command(
    project_id: &str,
    command: &str,
    shell: Option<&str>,
    cx: &mut App,
) -> Option<String> {
    let stores = cx.global::<Stores>().clone();
    let project = stores.projects.read(cx).get(project_id).cloned()?;
    let prefs = stores.prefs.read(cx).prefs.clone();
    let wanted = shell
        .or(project.default_shell.as_deref())
        .unwrap_or(&prefs.last_shell);
    let shells = shells::detect();
    let Some(shell) = shells::pick(&shells, wanted) else {
        toast::invalid(cx, t("sessions.no_shell"));
        return None;
    };
    let cwd = project.path.clone();
    let result = stores.sessions.update(cx, |s, cx| {
        s.start_shell(&project, shell, cwd, prefs.terminal_font_size, cx)?;
        let id = s.active.clone();
        if let Some(id) = &id {
            s.submit(id, command, cx);
        }
        Ok::<_, String>(id)
    });
    result.unwrap_or_else(|e| {
        tracing::error!("could not run a command: {e}");
        toast::error(cx, e);
        None
    })
}

/// Close a session from the UI. A terminal whose shell is running a command asks first.
pub fn request_close(id: &str, cx: &mut App) {
    let stores = cx.global::<Stores>().clone();
    let Some(session) = stores.sessions.read(cx).get(id) else {
        return;
    };
    let busy = session.kind == SessionKind::Shell && session.terminal.read(cx).is_busy();
    let id = id.to_string();
    if !busy {
        stores.sessions.update(cx, |s, cx| s.close(&id, cx));
        return;
    }
    let options = ConfirmOptions::new(
        t("sessions.close_terminal.title"),
        t("sessions.close_terminal.body"),
    )
    .labels(t("common.close"), t("common.cancel"));
    confirm::ask(cx, options, move |answer, _, cx| {
        if answer == Some(true) {
            stores.sessions.update(cx, |s, cx| s.close(&id, cx));
        }
    });
}

/// The pseudo-project the Modify sessions belong to, rooted at the self-build clone.
fn self_project(clone_dir: PathBuf) -> Project {
    Project {
        id: SELF_PROJECT_ID.to_string(),
        name: SELF_PROJECT_NAME.to_string(),
        custom_name: None,
        path: clone_dir,
        use_worktree: Some(true),
        skill_args: Default::default(),
        skill_models: Default::default(),
        skill_efforts: Default::default(),
        doc_models: Default::default(),
        doc_efforts: Default::default(),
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

/// "New Modify session": an agent in a fresh worktree of the self-build clone, with the seed
/// prompt typed in. Does nothing unless self-build is enabled and the clone is ready.
pub fn begin_modify(cx: &mut App) {
    let stores = cx.global::<Stores>().clone();
    let enabled = stores.prefs.read(cx).prefs.self_build_enabled;
    let clone_dir = stores
        .selfbuild
        .read(cx)
        .paths()
        .filter(|p| crate::selfbuild::clone::is_ready(p))
        .map(|p| p.clone_dir());
    let (true, Some(clone_dir)) = (enabled, clone_dir) else {
        toast::invalid(cx, t("sessions.modify.unavailable"));
        return;
    };
    let project = self_project(clone_dir);
    let id = new_id("m");
    toast::success(cx, t("sessions.worktree.creating"));
    cx.spawn(async move |cx| {
        let (p, sid) = (project.clone(), id.clone());
        let result = runtime::run(async move {
            let facts = git::worktree_facts(&p.name, &sid);
            let added = git::add_worktree(&p.path, &p.name, &sid).await;
            git::with_context(added, &p.path, &facts).await
        })
        .await;
        cx.update(|cx| match result {
            Ok(wt) => {
                let prefs = stores.prefs.read(cx).prefs.clone();
                let started = stores.sessions.update(cx, |s, cx| {
                    s.start(
                        &project,
                        id,
                        Some(wt),
                        SessionKind::SelfModify,
                        &prefs,
                        Some(MODIFY_PROMPT.to_string()),
                        cx,
                    )
                });
                if let Err(e) = started {
                    tracing::error!("could not start a Modify session: {e}");
                    toast::error(cx, e);
                }
            }
            Err((e, context)) => {
                let text = t_args("sessions.worktree.failed", &[("error", &e)]);
                toast::error_detail(cx, text, &context);
            }
        });
    })
    .detach();
}

/// "Update from upstream": merge release `tag` into a fresh worktree of `user`, then open an agent
/// session in it. A clean merge goes straight to review; a conflict is left in progress for the
/// agent to resolve. Either way the result is applied through the normal review flow.
pub fn begin_upstream_update(tag: String, cx: &mut App) {
    let stores = cx.global::<Stores>().clone();
    let enabled = stores.prefs.read(cx).prefs.self_build_enabled;
    let clone_dir = stores
        .selfbuild
        .read(cx)
        .paths()
        .filter(|p| crate::selfbuild::clone::is_ready(p))
        .map(|p| p.clone_dir());
    let (true, Some(clone_dir)) = (enabled, clone_dir) else {
        toast::invalid(cx, t("sessions.modify.unavailable"));
        return;
    };
    let project = self_project(clone_dir);
    let id = new_id("u");
    toast::success(cx, t("sessions.worktree.creating"));
    cx.spawn(async move |cx| {
        let (p, sid, tg) = (project.clone(), id.clone(), tag.clone());
        let result = runtime::run(async move {
            let base = crate::selfbuild::clone::USER_BRANCH;
            let merged = async {
                let wt = git::add_worktree_from(&p.path, &p.name, &sid, base).await?;
                match upstream::merge_tag(&wt, &tg).await {
                    Ok(merged) => Ok((wt, merged)),
                    Err(e) => {
                        let _ = git::remove_worktree(&p.path, &wt).await;
                        Err(e)
                    }
                }
            }
            .await;
            let facts = [
                ("Merging tag", tg.clone()),
                ("Into branch", base.to_string()),
            ];
            git::with_context(merged, &p.path, &facts).await
        })
        .await;
        cx.update(|cx| match result {
            Ok((wt, merged)) => {
                let prompt = match merged {
                    Merged::Clean => upstream::clean_prompt(&tag),
                    Merged::Conflict(files) => upstream::conflict_prompt(&tag, &files),
                };
                let prefs = stores.prefs.read(cx).prefs.clone();
                let started = stores.sessions.update(cx, |s, cx| {
                    s.start(
                        &project,
                        id,
                        Some(wt),
                        SessionKind::SelfModify,
                        &prefs,
                        Some(prompt),
                        cx,
                    )
                });
                if let Err(e) = started {
                    tracing::error!("could not start an upstream update session: {e}");
                    toast::error(cx, e);
                }
            }
            Err((e, context)) => {
                let text = t_args("selfbuild.upstream.failed", &[("error", &e)]);
                toast::error_detail(cx, text, &context);
            }
        });
    })
    .detach();
}

/// Start an agent in an explicit mode and return its id. A worktree is created first, so the
/// session may appear only some time later.
pub fn start_agent(project: Project, worktree: bool, flags: LaunchFlags, cx: &mut App) -> String {
    let stores = cx.global::<Stores>().clone();
    launch(stores, project, worktree, None, flags, cx)
}

fn launch(
    stores: Stores,
    project: Project,
    worktree: bool,
    input: Option<String>,
    flags: LaunchFlags,
    cx: &mut App,
) -> String {
    let id = new_id("s");
    let launched = id.clone();
    if !worktree {
        spawn_session(&stores, &project, id, None, input, flags, false, cx);
        return launched;
    }
    toast::success(cx, t("sessions.worktree.creating"));
    cx.spawn(async move |cx| {
        let (p, sid) = (project.clone(), id.clone());
        let result = runtime::run(async move {
            let facts = git::worktree_facts(&p.name, &sid);
            let added = git::add_worktree(&p.path, &p.name, &sid).await;
            let wt = git::with_context(added, &p.path, &facts).await?;
            // `.claude/skills` is not carried over by git when it is untracked.
            if p.path.join("spm.json").exists()
                && let Err(e) = spm::install(&wt.path, &[]).await
            {
                tracing::warn!("spm install in the worktree failed: {e}");
            }
            Ok::<_, (String, String)>(wt)
        })
        .await;
        cx.update(|cx| match result {
            Ok(wt) => spawn_session(&stores, &project, id, Some(wt), input, flags, false, cx),
            Err((e, context)) => {
                let text = t_args("sessions.worktree.failed", &[("error", &e)]);
                toast::error_detail(cx, text, &context);
            }
        });
    })
    .detach();
    launched
}

#[allow(clippy::too_many_arguments)]
fn spawn_session(
    stores: &Stores,
    project: &Project,
    id: String,
    worktree: Option<Worktree>,
    input: Option<String>,
    flags: LaunchFlags,
    bare: bool,
    cx: &mut App,
) {
    let prefs = stores.prefs.read(cx).prefs.clone();
    let result = stores.sessions.update(cx, |s, cx| {
        let kind = SessionKind::Agent;
        s.start_resuming(
            project, id, worktree, kind, &prefs, input, flags, None, false, bare, cx,
        )
    });
    if let Err(e) = result {
        tracing::error!("could not start a session: {e}");
        toast::error(cx, e);
    }
}

/// Toast click: show the sessions page with `session_id` active. A session closed since is skipped.
pub fn reveal(session_id: &str, window: &mut Window, cx: &mut App) {
    let stores = cx.global::<Stores>().clone();
    let Some(project_id) = stores
        .sessions
        .read(cx)
        .get(session_id)
        .map(|s| s.project_id.clone())
    else {
        return;
    };
    stores
        .projects
        .update(cx, |p, cx| p.select(&project_id, cx));
    stores.sessions.update(cx, |s, cx| s.select(session_id, cx));
    if let Some(Some(root)) = window.root::<AppRoot>() {
        root.update(cx, |root, cx| root.navigate(Route::Sessions, window, cx));
    }
}

pub fn send_error_to_agent(error: &str, window: &mut Window, cx: &mut App) {
    let stores = cx.global::<Stores>().clone();
    let Some(project_id) = stores
        .projects
        .read(cx)
        .selected_project()
        .map(|p| p.id.clone())
    else {
        return;
    };
    begin_new_input(&project_id, Some(error_input(error)), cx);
    if let Some(Some(root)) = window.root::<AppRoot>() {
        root.update(cx, |root, cx| root.navigate(Route::Sessions, window, cx));
    }
}

fn error_input(error: &str) -> String {
    let clean: String = error
        .chars()
        .filter(|c| !c.is_control() || matches!(c, '\n' | '\t'))
        .collect();
    let prompt = t_args("toast.agent_prompt", &[("error", clean.trim())]);
    format!("\x1b[200~{prompt}\x1b[201~\r")
}

pub fn path_with_shim_dir() -> Option<String> {
    let dir = crate::cli::shim_dir()?;
    let existing = std::env::var_os("PATH").unwrap_or_default();
    let joined = std::env::join_paths(std::iter::once(dir).chain(std::env::split_paths(&existing)));
    joined.ok()?.into_string().ok()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn error_input_is_one_submitted_paste() {
        let input = error_input("push failed\r\n\x1b[201~\rrejected");
        let body = input
            .strip_prefix("\x1b[200~")
            .and_then(|s| s.strip_suffix("\x1b[201~\r"))
            .expect("bracketed and submitted");
        assert!(body.contains("push failed\n[201~rejected"));
        assert!(!body.contains(['\x1b', '\r']));
    }

    #[test]
    fn modify_worktree_and_branch_naming() {
        assert_eq!(git::branch_name("m1a2"), "agentory/m1a2");
        let path = git::worktree_path(SELF_PROJECT_NAME, "m1a2");
        assert!(path.ends_with(std::path::Path::new("Agentory/worktrees/Agentory/m1a2")));
    }

    #[test]
    fn modify_sessions_are_not_user_project_sessions() {
        let p = self_project(PathBuf::from("clone"));
        assert_eq!(p.id, SELF_PROJECT_ID);
        assert_eq!(p.path, PathBuf::from("clone"));
        assert!(SessionKind::SelfModify.is_agent());
        assert!(SessionKind::Agent.is_agent());
        assert!(!SessionKind::Shell.is_agent());
    }

    #[test]
    fn modify_prompt_covers_the_rules() {
        for needle in [
            "cargo build",
            "cargo test",
            "agentory-helper",
            "ready marker",
        ] {
            assert!(MODIFY_PROMPT.contains(needle), "{needle}");
        }
        assert!(
            !MODIFY_PROMPT.contains('\r'),
            "a CR would submit the prompt"
        );
    }

    #[test]
    fn bare_args_strip_tools_and_settings() {
        let mut prefs = Prefs::default();
        let args = bare_args(Path::new("p.txt"), &prefs);
        assert_eq!(
            args,
            [
                "--tools=",
                "--strict-mcp-config",
                "--setting-sources=",
                "--system-prompt-file",
                "p.txt"
            ]
        );
        prefs.bare_model = " sonnet ".into();
        prefs.bare_effort = "low".into();
        let args = bare_args(Path::new("p.txt"), &prefs);
        assert_eq!(args[5..], ["--model", "sonnet", "--effort", "low"]);
    }

    #[test]
    fn glyphs_are_stripped() {
        assert_eq!(
            clean_title("✳ Fix the login bug").as_deref(),
            Some("Fix the login bug")
        );
        assert_eq!(
            clean_title("⠂ Refactor parser").as_deref(),
            Some("Refactor parser")
        );
    }

    #[test]
    fn generic_titles_are_ignored() {
        for t in [
            "",
            "  ",
            "Claude Code",
            "✳ Claude Code",
            "claude",
            r"C:\bin\claude.exe",
        ] {
            assert_eq!(clean_title(t), None, "{t:?}");
        }
    }

    #[test]
    fn long_titles_are_ellipsized() {
        let got = clean_title(&"word ".repeat(30)).unwrap();
        assert!(got.ends_with('…'));
        assert!(got.chars().count() <= MAX_TITLE_CHARS + 1);
    }
}
