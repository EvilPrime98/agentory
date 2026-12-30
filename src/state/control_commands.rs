use std::time::{Duration, Instant};

use gpui::App;
use serde_json::{Value, json};

use crate::backend::spm::{self, Prepared};
use crate::backend::{scripts, transcripts};
use crate::cli::app::{self, Command};
use crate::control::{Op, Reply, Request};
use crate::i18n::{t, t_args};
use crate::model::{LaunchFlags, Project, SessionStatus};
use crate::platform::shells;
use crate::route::Route;
use crate::runtime;
use crate::state::Stores;
use crate::state::focus::Waiting;
use crate::state::orchestrator::{EntryKind, Show, memory, shell};
use crate::state::sessions::{self, SessionKind};
use crate::ui::chat::{Prompt, detect_prompt};
use crate::ui::shell::sidebar::SidebarHandle;
use crate::ui::terminal::Terminal;

const SCREEN_LINES: usize = 40;
const PROMPT_DELAY: Duration = Duration::from_millis(2500);
const PROMPT_WAIT: Duration = Duration::from_secs(90);
/// How long a terminal command is waited for once it has been typed.
const COMMAND_WAIT: Duration = Duration::from_secs(60);
/// Counted from the request's arrival, confirmation included: the caller gives up soon after.
const REPLY_BY: Duration = Duration::from_secs(105);
const OUTPUT_LINES: usize = 200;

type Res = Result<String, String>;

pub fn handle(request: Request, cx: &mut App) {
    let stores = cx.global::<Stores>().clone();
    let Request { op, argv, reply } = request;
    if !stores.prefs.read(cx).prefs.voice_orchestrator {
        return reply.send(Err("the voice orchestrator is turned off".into()));
    }
    match op {
        Op::Authorize => {
            let detail = command_line(&argv);
            let title = t("orchestrator.confirm.command");
            confirm(title, detail, reply, cx, |reply, _| {
                reply.send(Ok(String::new()))
            });
        }
        Op::Run => match app::parse(&argv) {
            Ok(command) => run(command, reply, cx),
            Err(e) => reply.send(Err(e)),
        },
    }
}

/// The command as the user reads it, so where each argument ends is visible.
fn command_line(argv: &[String]) -> String {
    argv.iter().fold("agentory".to_string(), |line, arg| {
        if arg.is_empty() || arg.contains(char::is_whitespace) {
            format!("{line} \"{arg}\"")
        } else {
            format!("{line} {arg}")
        }
    })
}

fn confirm(
    title: String,
    detail: String,
    reply: Reply,
    cx: &mut App,
    yes: impl FnOnce(Reply, &mut App) + 'static,
) {
    let store = cx.global::<Stores>().orchestrator.clone();
    store.update(cx, |store, cx| {
        store.confirm(
            title,
            detail,
            move |answer, cx| {
                if answer {
                    yes(reply, cx)
                } else {
                    reply.send(Err("the user did not confirm; do not retry".into()))
                }
            },
            cx,
        )
    });
}

fn did(key: &str, args: &[(&str, &str)], cx: &mut App) {
    let text = t_args(key, args);
    let store = cx.global::<Stores>().orchestrator.clone();
    store.update(cx, |s, cx| s.push(EntryKind::Action, text, cx));
}

fn show(route: Route, cx: &mut App) {
    let store = cx.global::<Stores>().orchestrator.clone();
    store.update(cx, |_, cx| cx.emit(Show(route)));
}

fn pretty(value: Value) -> Res {
    serde_json::to_string_pretty(&value).map_err(|e| e.to_string())
}

fn project(wanted: Option<&str>, cx: &App) -> Result<Project, String> {
    let projects = cx.global::<Stores>().projects.read(cx);
    let Some(wanted) = wanted else {
        return projects
            .selected_project()
            .cloned()
            .ok_or_else(|| "no project is selected; pass --project".into());
    };
    let lower = wanted.to_lowercase();
    projects
        .items
        .iter()
        .find(|p| p.id == wanted)
        .or_else(|| {
            projects.items.iter().find(|p| {
                p.display_name().to_lowercase() == lower
                    || p.name.to_lowercase() == lower
                    || transcripts::same_dir(&p.path, std::path::Path::new(wanted))
            })
        })
        .cloned()
        .ok_or_else(|| format!("no project `{wanted}`; see `agentory app projects`"))
}

fn status_name(status: SessionStatus) -> &'static str {
    match status {
        SessionStatus::Starting => "starting",
        SessionStatus::Working => "working",
        SessionStatus::NeedsInput => "needs_input",
        SessionStatus::Idle => "idle",
        SessionStatus::Exited => "exited",
    }
}

struct Target {
    id: String,
    name: String,
    project_id: String,
    kind: SessionKind,
    status: SessionStatus,
    claude_id: Option<String>,
    screen: String,
    busy: bool,
}

fn target(id: &str, cx: &App) -> Result<Target, String> {
    let sessions = cx.global::<Stores>().sessions.read(cx);
    let s = sessions
        .get(id)
        .ok_or_else(|| format!("no session `{id}`; see `agentory app session list`"))?;
    let terminal = s.terminal.read(cx);
    Ok(Target {
        id: s.id.clone(),
        name: s.name.clone(),
        project_id: s.project_id.clone(),
        kind: s.kind,
        status: s.status,
        claude_id: s.claude_id.clone(),
        screen: terminal.screen_text(),
        busy: s.kind == SessionKind::Shell && terminal.is_busy(),
    })
}

fn screen_tail(screen: &str) -> String {
    let lines: Vec<&str> = screen
        .lines()
        .map(str::trim_end)
        .filter(|l| !l.is_empty())
        .collect();
    lines[lines.len().saturating_sub(SCREEN_LINES)..].join("\n")
}

fn dialog_text(screen: &str) -> Option<String> {
    Some(match detect_prompt(screen)? {
        Prompt::Permission { question, detail } => format!("{detail}\n{question}"),
        Prompt::Other => screen_tail(screen),
    })
}

fn offers_yes(screen: &str) -> bool {
    screen.lines().any(|line| {
        let line = line.trim_start_matches(['❯', '>', '│', ' ']);
        line.split_once(". ").is_some_and(|(n, rest)| {
            n.parse::<u8>().is_ok() && (rest.starts_with("Yes") || rest.starts_with("Allow"))
        })
    })
}

fn has_menu(screen: &str) -> bool {
    screen.lines().any(|line| {
        line.trim_start_matches(['│', ' '])
            .strip_prefix('❯')
            .and_then(|rest| rest.trim_start().split_once('.'))
            .is_some_and(|(n, _)| n.parse::<u8>().is_ok())
    })
}

fn in_dialog(screen: &str) -> bool {
    has_menu(screen) || offers_yes(screen)
}

fn promptable(target: &Target, waiting: Option<Waiting>, text: &str) -> Result<String, String> {
    if !target.kind.is_agent() {
        return Err("that session is a terminal; only agents take prompts".into());
    }
    if target.status == SessionStatus::Exited {
        return Err("that session has exited".into());
    }
    // `NeedsInput` alone is not enough: an idle reminder sets it too.
    let asked = target.status == SessionStatus::NeedsInput
        && matches!(waiting, Some(Waiting::Permission | Waiting::Question));
    if asked || in_dialog(&target.screen) {
        return Err(
            "that agent is showing a dialog; see `session show`, then approve, deny or answer"
                .into(),
        );
    }
    clean_prompt(text)
}

fn clean_prompt(text: &str) -> Result<String, String> {
    let text: String = text
        .replace("\r\n", "\n")
        .chars()
        .filter(|c| !c.is_control() || matches!(c, '\n' | '\t'))
        .collect();
    let text = text.trim();
    if text.is_empty() {
        return Err("the prompt is empty".into());
    }
    if text.starts_with('!') {
        return Err("a prompt cannot start with `!`: it would run as a shell command".into());
    }
    Ok(text.to_string())
}

fn submit(id: &str, text: &str, cx: &mut App) {
    let sessions = cx.global::<Stores>().sessions.clone();
    sessions.update(cx, |s, cx| s.submit(id, text, cx));
}

fn prompt_when_ready(id: String, name: String, text: String, cx: &mut App) {
    cx.spawn(async move |cx| {
        let asked = Instant::now();
        let mut seen: Option<Instant> = None;
        while asked.elapsed() < PROMPT_WAIT {
            cx.background_executor()
                .timer(Duration::from_millis(250))
                .await;
            let done = cx.update(|cx| {
                let Ok(target) = target(&id, cx) else {
                    return false;
                };
                if seen.get_or_insert_with(Instant::now).elapsed() < PROMPT_DELAY {
                    return false;
                }
                // A folder-trust dialog may be up: Enter would accept it.
                if in_dialog(&target.screen) {
                    return false;
                }
                submit(&id, &text, cx);
                did(
                    "orchestrator.did.prompt",
                    &[("session", &target.name), ("text", &text)],
                    cx,
                );
                true
            });
            if done {
                return;
            }
        }
        cx.update(|cx| {
            did("orchestrator.did.not_sent", &[("session", &name)], cx);
        });
    })
    .detach();
}

fn run(command: Command, reply: Reply, cx: &mut App) {
    match command {
        Command::State => reply.send(state(cx)),
        Command::Projects => reply.send(projects(cx)),
        Command::Focus { project } => reply.send(focus(project.as_deref(), cx)),
        Command::Unfocus => reply.send(unfocus(cx)),
        Command::Fold { project, expand } => reply.send(set_fold(project.as_deref(), expand, cx)),
        Command::Open { page, project } => reply.send(open(&page, project.as_deref(), cx)),
        Command::SessionList { project } => reply.send(session_list(project.as_deref(), cx)),
        Command::SessionShow(id) => reply.send(session_show(&id, cx)),
        Command::SessionNew {
            project,
            prompt,
            worktree,
        } => reply.send(session_new(project.as_deref(), prompt, worktree, cx)),
        Command::SessionPrompt { id, text } => reply.send(session_prompt(&id, &text, cx)),
        Command::SessionSelect(id) => reply.send(session_select(&id, cx)),
        Command::SessionClose(id) => session_close(&id, reply, cx),
        Command::Approve(id) => approve(&id, reply, cx),
        Command::Deny(id) => reply.send(deny(&id, cx)),
        Command::Answer { id, option } => answer(&id, option, reply, cx),
        Command::SkillList { project } => skill_list(project.as_deref(), reply, cx),
        Command::SkillSearch(term) => skill_search(term, reply, cx),
        Command::SkillInstall {
            name,
            project,
            global,
        } => skill_install(name, project.as_deref(), global, reply, cx),
        Command::SkillToggle {
            name,
            project,
            enabled,
        } => skill_toggle(name, project.as_deref(), enabled, reply, cx),
        Command::SkillRemove { name, project } => skill_remove(name, project.as_deref(), reply, cx),
        Command::Scripts { project } => reply.send(command_list(project.as_deref(), cx)),
        Command::RunScript { name, project } => {
            reply.send(command_run(&name, project.as_deref(), cx))
        }
        Command::StopScript(id) => reply.send(command_stop(&id, cx)),
        Command::TerminalOpen { project, shell } => {
            terminal_open(project.as_deref(), shell.as_deref(), reply, cx)
        }
        Command::TerminalRun { id, text } => terminal_type(&id, &text, Typing::Run, reply, cx),
        Command::TerminalSend { id, text } => terminal_type(&id, &text, Typing::Send, reply, cx),
        Command::TerminalKey { id, key } => terminal_key(&id, &key, reply, cx),
        Command::MemoryList => reply.send(memory_list()),
        Command::Memory(edit) => memory_edit(edit, reply, cx),
    }
}

fn state(cx: &App) -> Res {
    let stores = cx.global::<Stores>();
    let sessions = stores.sessions.read(cx);
    let projects = stores.projects.read(cx);
    let selected = projects.selected_project();
    let focused = projects.focused().and_then(|id| projects.get(id));
    let brief = |p: &Project| json!({ "id": p.id, "name": p.display_name() });
    pretty(json!({
        "page": sessions.page_visible.then_some("sessions"),
        "selectedProject": selected.map(brief),
        "focusedProject": focused.map(brief),
        "activeSession": sessions.active_session().map(|s| json!({
            "id": s.id, "name": s.name, "status": status_name(s.status),
        })),
    }))
}

fn projects(cx: &App) -> Res {
    let sidebar = cx.try_global::<SidebarHandle>().map(|h| h.0.read(cx));
    let items: Vec<Value> = cx
        .global::<Stores>()
        .projects
        .read(cx)
        .items
        .iter()
        .map(|p| {
            json!({
                "id": p.id,
                "name": p.display_name(),
                "path": p.path,
                "expanded": sidebar.is_some_and(|s| s.is_expanded(&p.id)),
            })
        })
        .collect();
    pretty(Value::Array(items))
}

fn focus(wanted: Option<&str>, cx: &mut App) -> Res {
    let project = project(wanted, cx)?;
    let projects = cx.global::<Stores>().projects.clone();
    projects.update(cx, |p, cx| p.set_focus(Some(&project.id), cx));
    let name = project.display_name();
    did("orchestrator.did.focus", &[("project", name)], cx);
    Ok(format!("focused {name}"))
}

fn unfocus(cx: &mut App) -> Res {
    let projects = cx.global::<Stores>().projects.clone();
    projects.update(cx, |p, cx| p.set_focus(None, cx));
    did("orchestrator.did.unfocus", &[], cx);
    Ok("every project is listed".into())
}

fn set_fold(wanted: Option<&str>, expand: bool, cx: &mut App) -> Res {
    let project = project(wanted, cx)?;
    let sidebar = cx
        .try_global::<SidebarHandle>()
        .map(|h| h.0.clone())
        .ok_or("the sidebar is not ready")?;
    let revealed = sidebar.update(cx, |s, cx| s.set_expanded(&project, expand, cx));
    let name = project.display_name();
    let (key, done) = if expand {
        ("orchestrator.did.expand", "expanded")
    } else {
        ("orchestrator.did.collapse", "collapsed")
    };
    did(key, &[("project", name)], cx);
    Ok(if revealed.is_empty() {
        format!("{done} {name}")
    } else {
        format!("{done} {name}; also {}", revealed.join(", "))
    })
}

fn open(page: &str, wanted: Option<&str>, cx: &mut App) -> Res {
    let selected = match (page, wanted) {
        ("settings" | "claude-settings" | "sessions", None) => None,
        _ => Some(project(wanted, cx)?),
    };
    let id = selected.as_ref().map(|p| p.id.clone()).unwrap_or_default();
    let route = match page {
        "settings" => Route::Settings,
        "claude-settings" => Route::ClaudeSettings,
        "skills" => Route::Skills(id.clone()),
        "docs" => Route::Docs(id.clone()),
        "git" => Route::Git(id.clone()),
        "github" => Route::Github(id.clone()),
        "accounts" => Route::Accounts(id.clone()),
        "history" => Route::SessionHistory(id.clone()),
        "workflows" => Route::Workflows(id.clone()),
        "graphify" => Route::Graphify(id.clone()),
        "office" => Route::Office(id.clone()),
        _ => Route::Sessions,
    };
    if selected.is_some() {
        let projects = cx.global::<Stores>().projects.clone();
        projects.update(cx, |p, cx| p.select(&id, cx));
    }
    let title = route.title();
    show(route, cx);
    did("orchestrator.did.open", &[("page", &title)], cx);
    Ok(format!("opened {page}"))
}

fn session_list(wanted: Option<&str>, cx: &App) -> Res {
    let only = wanted.map(|w| project(Some(w), cx)).transpose()?;
    let stores = cx.global::<Stores>();
    let sessions = stores.sessions.read(cx);
    let board = &stores.focus.read(cx).board;
    let projects = stores.projects.read(cx);
    let items: Vec<Value> = sessions
        .items
        .iter()
        .filter(|s| only.as_ref().is_none_or(|p| p.id == s.project_id))
        .map(|s| {
            let waiting = s.claude_id.as_deref().and_then(|c| board.item(c));
            json!({
                "id": s.id,
                "name": s.name,
                "project": projects.get(&s.project_id).map(|p| p.display_name()),
                "kind": if s.kind.is_agent() { "agent" } else { "terminal" },
                "status": status_name(s.status),
                "active": sessions.active.as_deref() == Some(s.id.as_str()),
                "goal": waiting.map(|w| w.goal.as_str()),
            })
        })
        .collect();
    pretty(Value::Array(items))
}

fn session_show(id: &str, cx: &App) -> Res {
    let target = target(id, cx)?;
    let recap = target.claude_id.as_deref().and_then(transcripts::recap);
    let dialog = match detect_prompt(&target.screen) {
        Some(Prompt::Permission { question, detail }) => {
            Some(json!({ "type": "permission", "question": question, "detail": detail }))
        }
        Some(Prompt::Other) => Some(json!({ "type": "question" })),
        None => None,
    };
    pretty(json!({
        "id": target.id,
        "name": target.name,
        "status": status_name(target.status),
        "goal": recap.as_ref().map(|r| &r.goal),
        "lastResult": recap.as_ref().map(|r| &r.result),
        "question": recap.as_ref().and_then(|r| r.question.as_ref()),
        "dialog": dialog,
        "screen": screen_tail(&target.screen),
    }))
}

fn session_new(wanted: Option<&str>, prompt: Option<String>, worktree: bool, cx: &mut App) -> Res {
    let project = project(wanted, cx)?;
    let (id, worktree) = new_agent(project, prompt, worktree, LaunchFlags::default(), cx)?;
    pretty(json!({ "id": id, "worktree": worktree }))
}

fn new_agent(
    project: Project,
    prompt: Option<String>,
    worktree: bool,
    flags: LaunchFlags,
    cx: &mut App,
) -> Result<(String, bool), String> {
    let prompt = prompt.as_deref().map(clean_prompt).transpose()?;
    // The dialog asking about worktrees would stall a voice request.
    let worktree = (worktree || project.use_worktree == Some(true)) && project.is_git_repo();
    let projects = cx.global::<Stores>().projects.clone();
    projects.update(cx, |p, cx| p.select(&project.id, cx));
    let name = project.display_name().to_string();
    let id = sessions::start_agent(project, worktree, flags, cx);
    show(Route::Sessions, cx);
    if !worktree && target(&id, cx).is_err() {
        return Err("the session could not be started".into());
    }
    did("orchestrator.did.new", &[("project", &name)], cx);
    if let Some(text) = prompt {
        prompt_when_ready(id.clone(), name, text, cx);
    }
    Ok((id, worktree))
}

fn session_prompt(id: &str, text: &str, cx: &mut App) -> Res {
    let target = target(id, cx)?;
    let board = &cx.global::<Stores>().focus.read(cx).board;
    let waiting = target
        .claude_id
        .as_deref()
        .and_then(|c| board.item(c))
        .map(|item| item.kind);
    let text = promptable(&target, waiting, text)?;
    submit(id, &text, cx);
    did(
        "orchestrator.did.prompt",
        &[("session", &target.name), ("text", &text)],
        cx,
    );
    Ok(format!("sent to {}", target.name))
}

fn session_select(id: &str, cx: &mut App) -> Res {
    let target = target(id, cx)?;
    let stores = cx.global::<Stores>().clone();
    stores
        .projects
        .update(cx, |p, cx| p.select(&target.project_id, cx));
    stores.sessions.update(cx, |s, cx| s.select(id, cx));
    show(Route::Sessions, cx);
    did("orchestrator.did.select", &[("session", &target.name)], cx);
    Ok(format!("selected {}", target.name))
}

fn session_close(id: &str, reply: Reply, cx: &mut App) {
    let target = match target(id, cx) {
        Ok(target) => target,
        Err(e) => return reply.send(Err(e)),
    };
    let working = target.busy
        || target.kind.is_agent()
            && matches!(
                target.status,
                SessionStatus::Working | SessionStatus::NeedsInput
            );
    let (id, name) = (target.id, target.name);
    let close = move |name: String, reply: Reply, cx: &mut App| {
        let sessions = cx.global::<Stores>().sessions.clone();
        sessions.update(cx, |s, cx| s.close(&id, cx));
        did("orchestrator.did.close", &[("session", &name)], cx);
        reply.send(Ok(format!("closed {name}")));
    };
    if !working {
        return close(name, reply, cx);
    }
    let title = t_args("orchestrator.confirm.close", &[("session", &name)]);
    let detail = t("orchestrator.confirm.close_detail");
    confirm(title, detail, reply, cx, move |reply, cx| {
        close(name, reply, cx)
    });
}

fn keys(id: &str, bytes: &[u8], cx: &mut App) -> Result<(), String> {
    let sessions = cx.global::<Stores>().sessions.read(cx);
    let terminal = sessions
        .get(id)
        .map(|s| s.terminal.clone())
        .ok_or("that session is gone")?;
    terminal.update(cx, |t, _| t.send(bytes));
    Ok(())
}

fn approve(id: &str, reply: Reply, cx: &mut App) {
    let target = match target(id, cx) {
        Ok(target) => target,
        Err(e) => return reply.send(Err(e)),
    };
    let grantable = target.kind.is_agent() && offers_yes(&target.screen);
    let Some(detail) = dialog_text(&target.screen).filter(|_| grantable) else {
        return reply.send(Err("that agent is not asking for permission".into()));
    };
    let title = t_args("orchestrator.confirm.approve", &[("session", &target.name)]);
    confirm(title, detail.clone(), reply, cx, move |reply, cx| {
        // Approve only what the user was shown.
        let now = self::target(&target.id, cx);
        if !now.is_ok_and(|now| dialog_text(&now.screen).as_ref() == Some(&detail)) {
            return reply.send(Err(
                "the dialog changed; look again with `session show`".into()
            ));
        }
        let sent = keys(&target.id, b"1", cx).map(|()| format!("approved {}", target.name));
        did("orchestrator.did.approve", &[("session", &target.name)], cx);
        reply.send(sent);
    });
}

fn deny(id: &str, cx: &mut App) -> Res {
    let target = target(id, cx)?;
    if !target.kind.is_agent() || detect_prompt(&target.screen).is_none() {
        return Err("that agent is not showing a dialog".into());
    }
    keys(id, b"\x1b", cx)?;
    did("orchestrator.did.deny", &[("session", &target.name)], cx);
    Ok(format!("denied {}", target.name))
}

fn answer(id: &str, option: u8, reply: Reply, cx: &mut App) {
    let target = match target(id, cx) {
        Ok(target) => target,
        Err(e) => return reply.send(Err(e)),
    };
    if !target.kind.is_agent() || !in_dialog(&target.screen) {
        return reply.send(Err("that agent is not asking a question".into()));
    }
    if matches!(
        detect_prompt(&target.screen),
        Some(Prompt::Permission { .. })
    ) {
        return reply.send(Err(
            "that is a permission dialog: use approve or deny".into()
        ));
    }
    let risky = offers_yes(&target.screen);
    let (id, name, screen) = (target.id, target.name, screen_tail(&target.screen));
    let send = move |name: String, reply: Reply, cx: &mut App| {
        let n = option.to_string();
        let sent = keys(&id, n.as_bytes(), cx).map(|()| format!("answered {name} with {n}"));
        did(
            "orchestrator.did.answer",
            &[("session", &name), ("option", &n)],
            cx,
        );
        reply.send(sent);
    };
    if !risky {
        return send(name, reply, cx);
    }
    let title = t_args(
        "orchestrator.confirm.answer",
        &[("session", &name), ("option", &option.to_string())],
    );
    confirm(title, screen, reply, cx, move |reply, cx| {
        send(name, reply, cx)
    });
}

fn skill_list(wanted: Option<&str>, reply: Reply, cx: &mut App) {
    let project = match project(wanted, cx) {
        Ok(p) => p,
        Err(e) => return reply.send(Err(e)),
    };
    cx.spawn(async move |_| {
        let result = runtime::run(async move {
            let snapshot = spm::read_snapshot(&project.path);
            let available = if snapshot.manifest.is_some() {
                spm::list_available(&project.path).await.unwrap_or_default()
            } else {
                Vec::new()
            };
            let available: Vec<Value> = available
                .iter()
                .map(|s| json!({ "name": s.name, "description": s.description }))
                .collect();
            let global: Vec<&str> = snapshot.globals.iter().map(|g| g.name.as_str()).collect();
            pretty(json!({
                "installed": snapshot.installed,
                "global": global,
                "available": available,
            }))
        })
        .await;
        reply.send(result);
    })
    .detach();
}

fn skill_search(term: String, reply: Reply, cx: &mut App) {
    cx.spawn(async move |_| {
        let result = runtime::run(async move { spm::search_market(&term).await }).await;
        reply.send(result.and_then(|hits| {
            let items: Vec<Value> = hits
                .iter()
                .map(|h| {
                    json!({
                        "install": format!("skillsmp:{}", h.id()),
                        "description": h.description,
                        "stars": h.stars,
                    })
                })
                .collect();
            pretty(Value::Array(items))
        }));
    })
    .detach();
}

fn skill_done(key: &str, name: &str, result: Res, reply: Reply, cx: &mut App) {
    let skills = cx.global::<Stores>().skills.clone();
    skills.update(cx, |s, cx| s.refresh(cx));
    if result.is_ok() {
        did(key, &[("name", name)], cx);
    }
    reply.send(result);
}

fn skill_project(wanted: Option<&str>, cx: &App) -> Result<Project, String> {
    if cx.global::<Stores>().skills.read(cx).busy.is_some() {
        return Err("another skill operation is running; try again shortly".into());
    }
    project(wanted, cx)
}

fn skill_install(name: String, wanted: Option<&str>, global: bool, reply: Reply, cx: &mut App) {
    let project = match skill_project(wanted, cx) {
        Ok(p) => p,
        Err(e) => return reply.send(Err(e)),
    };
    let dir = project.path.clone();
    let into = if global {
        t("orchestrator.confirm.global")
    } else {
        project.display_name().to_string()
    };
    let title = t_args(
        "orchestrator.confirm.install",
        &[("name", &name), ("project", &into)],
    );
    let Some((market, id)) = spm::parse_market_ref(&name) else {
        return confirm(title, name.clone(), reply, cx, move |reply, cx| {
            cx.spawn(async move |cx| {
                let names = vec![name.clone()];
                let result = runtime::run(async move {
                    if global {
                        spm::install_global(&dir, &names).await
                    } else {
                        spm::install(&dir, &names).await
                    }
                })
                .await;
                cx.update(|cx| skill_done("orchestrator.did.install", &name, result, reply, cx));
            })
            .detach();
        });
    };
    // A market skill is fetched first, so the confirmation shows what would be installed.
    let (market, id) = (market.to_string(), id.to_string());
    cx.spawn(async move |cx| {
        let from = dir.clone();
        let prepared =
            runtime::run(async move { spm::prepare_install(&from, &market, &id, global).await })
                .await;
        cx.update(|cx| match prepared {
            Err(e) => reply.send(Err(e)),
            Ok(Prepared::Done(message)) => reply.send(Ok(message)),
            Ok(Prepared::Review(review)) => {
                confirm(title, review.text(), reply, cx, move |reply, cx| {
                    cx.spawn(async move |cx| {
                        let result =
                            runtime::run(async move { spm::confirm(&dir, *review).await }).await;
                        cx.update(|cx| {
                            skill_done("orchestrator.did.install", &name, result, reply, cx)
                        });
                    })
                    .detach();
                });
            }
        });
    })
    .detach();
}

fn skill_toggle(name: String, wanted: Option<&str>, enabled: bool, reply: Reply, cx: &mut App) {
    let project = match skill_project(wanted, cx) {
        Ok(p) => p,
        Err(e) => return reply.send(Err(e)),
    };
    let key = if enabled {
        "orchestrator.did.enable"
    } else {
        "orchestrator.did.disable"
    };
    cx.spawn(async move |cx| {
        let skill = name.clone();
        let result =
            runtime::run(
                async move { spm::set_skill_enabled(&project.path, &skill, enabled).await },
            )
            .await;
        cx.update(|cx| skill_done(key, &name, result, reply, cx));
    })
    .detach();
}

fn skill_remove(name: String, wanted: Option<&str>, reply: Reply, cx: &mut App) {
    let project = match skill_project(wanted, cx) {
        Ok(p) => p,
        Err(e) => return reply.send(Err(e)),
    };
    let title = t_args(
        "orchestrator.confirm.remove",
        &[("name", &name), ("project", project.display_name())],
    );
    let detail = project.path.display().to_string();
    confirm(title, detail, reply, cx, move |reply, cx| {
        cx.spawn(async move |cx| {
            let skill = name.clone();
            let result =
                runtime::run(async move { spm::uninstall(&project.path, &skill).await }).await;
            cx.update(|cx| skill_done("orchestrator.did.remove", &name, result, reply, cx));
        })
        .detach();
    });
}

fn command_list(wanted: Option<&str>, cx: &App) -> Res {
    let project = project(wanted, cx)?;
    let mut items: Vec<Value> = project
        .commands
        .iter()
        .map(|c| json!({ "id": c.id, "name": c.name, "command": c.command }))
        .collect();
    items.extend(
        scripts::detect_visible(&project.path, &project.hidden_detected)
            .iter()
            .map(|d| json!({ "id": d.label, "name": d.label, "command": d.command })),
    );
    pretty(Value::Array(items))
}

fn command_run(wanted_command: &str, wanted: Option<&str>, cx: &mut App) -> Res {
    let project = project(wanted, cx)?;
    let lower = wanted_command.to_lowercase();
    let custom = project
        .commands
        .iter()
        .find(|c| c.id == wanted_command || c.name.to_lowercase() == lower);
    let agent = custom.and_then(|c| Some((c.agent_line()?.to_string(), c.launch_flags())));
    if let Some((line, flags)) = agent {
        let (id, _) = new_agent(project, Some(line), false, flags, cx)?;
        return pretty(json!({ "session": id }));
    }
    let (line, shell) = custom
        .map(|c| (c.command.clone(), c.shell.clone()))
        .or_else(|| {
            scripts::detect_visible(&project.path, &project.hidden_detected)
                .into_iter()
                .find(|d| d.label.to_lowercase() == lower)
                .map(|d| (d.command, None))
        })
        .ok_or_else(|| format!("no command `{wanted_command}`; see `agentory app command list`"))?;
    let projects = cx.global::<Stores>().projects.clone();
    projects.update(cx, |p, cx| p.select(&project.id, cx));
    let id = sessions::begin_command(&project.id, &line, shell.as_deref(), cx)
        .ok_or("the terminal could not be opened")?;
    show(Route::Sessions, cx);
    did("orchestrator.did.run", &[("command", &line)], cx);
    pretty(json!({ "session": id }))
}

fn command_stop(id: &str, cx: &mut App) -> Res {
    let target = target(id, cx)?;
    if target.kind.is_agent() {
        return Err("that session is an agent, not a terminal".into());
    }
    keys(id, b"\x03", cx)?;
    did("orchestrator.did.stop", &[("session", &target.name)], cx);
    Ok(format!("sent Ctrl+C to {}", target.name))
}

struct ShellTarget {
    id: String,
    name: String,
    project: String,
    terminal: gpui::Entity<Terminal>,
}

fn shell_target(id: &str, cx: &App) -> Result<ShellTarget, String> {
    let stores = cx.global::<Stores>();
    let session = stores
        .sessions
        .read(cx)
        .get(id)
        .ok_or_else(|| format!("no session `{id}`; see `agentory app session list`"))?;
    if session.kind.is_agent() {
        return Err("that session is an agent; use `session prompt`".into());
    }
    if session.terminal.read(cx).exited {
        return Err("that terminal has exited".into());
    }
    let project = stores.projects.read(cx).get(&session.project_id);
    Ok(ShellTarget {
        id: session.id.clone(),
        name: session.name.clone(),
        project: project.map_or_else(String::new, |p| p.display_name().to_string()),
        terminal: session.terminal.clone(),
    })
}

/// Reply with the terminal's output once it settles.
fn follow_terminal(id: String, deadline: Instant, reply: Reply, cx: &mut App) {
    let Ok(target) = shell_target(&id, cx) else {
        return reply.send(Ok("the terminal closed".into()));
    };
    let screen = target.terminal.read(cx).screen_text();
    let mut watch = shell::Watch::new(screen, Instant::now(), deadline);
    cx.spawn(async move |cx| {
        loop {
            cx.background_executor()
                .timer(Duration::from_millis(250))
                .await;
            let result = cx.update(|cx| {
                let Ok(target) = shell_target(&id, cx) else {
                    return Some(Ok("the terminal closed".to_string()));
                };
                let terminal = target.terminal.read(cx);
                let outcome = watch.observe(
                    Instant::now(),
                    terminal.screen_text(),
                    &terminal.cursor_line(),
                    || terminal.runs_program(),
                )?;
                Some(pretty(json!({
                    "session": target.id,
                    "state": outcome.name(),
                    "output": terminal.recent_text(OUTPUT_LINES),
                })))
            });
            if let Some(result) = result {
                return reply.send(result);
            }
        }
    })
    .detach();
}

fn terminal_open(wanted: Option<&str>, wanted_shell: Option<&str>, reply: Reply, cx: &mut App) {
    let opened = project(wanted, cx).and_then(|project| {
        let shells = shells::detect();
        let prefs = &cx.global::<Stores>().prefs.read(cx).prefs;
        let found = match wanted_shell {
            Some(wanted) => shells.iter().find(|s| {
                s.id.eq_ignore_ascii_case(wanted) || s.label.eq_ignore_ascii_case(wanted)
            }),
            None => shells::pick(
                &shells,
                project
                    .default_shell
                    .as_deref()
                    .unwrap_or(&prefs.last_shell),
            ),
        };
        let found = found.ok_or_else(|| {
            let ids: Vec<&str> = shells.iter().map(|s| s.id).collect();
            format!("no such shell; this machine has {}", ids.join(", "))
        })?;
        let font_size = prefs.terminal_font_size;
        let projects = cx.global::<Stores>().projects.clone();
        projects.update(cx, |p, cx| p.select(&project.id, cx));
        let sessions = cx.global::<Stores>().sessions.clone();
        let id = sessions.update(cx, |s, cx| {
            s.start_shell(&project, found, project.path.clone(), font_size, cx)?;
            s.active.clone().ok_or_else(|| "no terminal".to_string())
        })?;
        show(Route::Sessions, cx);
        did(
            "orchestrator.did.terminal",
            &[("shell", found.label), ("project", project.display_name())],
            cx,
        );
        Ok(id)
    });
    match opened {
        Ok(id) => follow_terminal(id, Instant::now() + COMMAND_WAIT, reply, cx),
        Err(e) => reply.send(Err(e)),
    }
}

#[derive(Clone, Copy, PartialEq)]
enum Typing {
    /// A command line, only at an idle prompt.
    Run,
    /// An answer to whatever is on the cursor's line.
    Send,
}

fn ready_for(typing: Typing, terminal: &Terminal) -> Result<(), String> {
    if typing == Typing::Run
        && (!shell::at_prompt(&terminal.cursor_line()) || terminal.runs_program())
    {
        return Err(
            "that terminal is not at an empty prompt; see `session show`, then use send or key, \
             or open another terminal"
                .into(),
        );
    }
    Ok(())
}

fn terminal_type(id: &str, text: &str, typing: Typing, reply: Reply, cx: &mut App) {
    let arrived = Instant::now();
    let checked = shell::clean_line(text).and_then(|text| {
        let target = shell_target(id, cx)?;
        ready_for(typing, target.terminal.read(cx))?;
        Ok((target, text.to_string()))
    });
    let (target, text) = match checked {
        Ok(checked) => checked,
        Err(e) => return reply.send(Err(e)),
    };
    let asked = target.terminal.read(cx).cursor_line();
    let (title, detail) = match typing {
        Typing::Run => ("orchestrator.confirm.run", text.clone()),
        Typing::Send => (
            "orchestrator.confirm.send",
            format!("{}\n→ {text}", asked.trim()),
        ),
    };
    let title = t_args(
        title,
        &[("session", &target.name), ("project", &target.project)],
    );
    confirm(title, detail, reply, cx, move |reply, cx| {
        // Type only into the terminal as the user was shown it.
        let now = shell_target(&target.id, cx).and_then(|now| {
            let terminal = now.terminal.read(cx);
            ready_for(typing, terminal)?;
            if typing == Typing::Send && terminal.cursor_line() != asked {
                return Err("the terminal changed meanwhile; see `session show`".into());
            }
            Ok(())
        });
        if let Err(e) = now {
            return reply.send(Err(e));
        }
        let sessions = cx.global::<Stores>().sessions.clone();
        sessions.update(cx, |s, cx| s.submit(&target.id, &text, cx));
        did(
            "orchestrator.did.type",
            &[("session", &target.name), ("text", &text)],
            cx,
        );
        let deadline = (Instant::now() + COMMAND_WAIT).min(arrived + REPLY_BY);
        follow_terminal(target.id, deadline, reply, cx);
    });
}

fn terminal_key(id: &str, key: &str, reply: Reply, cx: &mut App) {
    let arrived = Instant::now();
    let target = match shell_target(id, cx) {
        Ok(target) => target,
        Err(e) => return reply.send(Err(e)),
    };
    let Some((name, keystroke)) = shell::KEYS.iter().copied().find(|(name, _)| *name == key) else {
        return reply.send(Err(format!("unknown key `{key}`")));
    };
    let asked = target.terminal.read(cx).cursor_line();
    let title = t_args(
        "orchestrator.confirm.key",
        &[
            ("key", name),
            ("session", &target.name),
            ("project", &target.project),
        ],
    );
    let detail = asked.trim().to_string();
    let press = move |reply: Reply, cx: &mut App| {
        target.terminal.update(cx, |t, _| t.press(keystroke));
        did(
            "orchestrator.did.type",
            &[("session", &target.name), ("text", name)],
            cx,
        );
        let deadline = (Instant::now() + COMMAND_WAIT).min(arrived + REPLY_BY);
        follow_terminal(target.id, deadline, reply, cx);
    };
    if name == shell::INTERRUPT {
        return press(reply, cx);
    }
    let id = id.to_string();
    confirm(title, detail, reply, cx, move |reply, cx| {
        let unchanged =
            shell_target(&id, cx).is_ok_and(|now| now.terminal.read(cx).cursor_line() == asked);
        if !unchanged {
            return reply.send(Err(
                "the terminal changed meanwhile; see `session show`".into()
            ));
        }
        press(reply, cx)
    });
}

fn memory_list() -> Res {
    let path = memory::path().ok_or("no config directory")?;
    let items: Vec<Value> = memory::entries(&memory::read(&path)?)
        .iter()
        .zip(1..)
        .map(|(text, n)| json!({ "n": n, "text": text }))
        .collect();
    pretty(Value::Array(items))
}

/// Memory reaches every later conversation, so each change waits for a yes to its exact text.
fn memory_edit(edit: memory::Edit, reply: Reply, cx: &mut App) {
    let prepared = memory::path()
        .ok_or_else(|| "no config directory".to_string())
        .and_then(|path| {
            let before = memory::read(&path)?;
            let change = memory::change(&before, &edit)?;
            Ok((path, before, change))
        });
    let (path, before, change) = match prepared {
        Ok(prepared) => prepared,
        Err(e) => return reply.send(Err(e)),
    };
    let (title, done) = match edit {
        memory::Edit::Add(_) => (
            "orchestrator.confirm.memory_add",
            "orchestrator.did.memory_add",
        ),
        memory::Edit::Set(..) => (
            "orchestrator.confirm.memory_set",
            "orchestrator.did.memory_set",
        ),
        memory::Edit::Remove(_) => (
            "orchestrator.confirm.memory_rm",
            "orchestrator.did.memory_rm",
        ),
    };
    let detail = [&change.old, &change.new]
        .into_iter()
        .flatten()
        .map(String::as_str)
        .collect::<Vec<_>>()
        .join("\n→ ");
    confirm(t(title), detail, reply, cx, move |reply, cx| {
        // A hand edit while the question was up would be overwritten.
        let written = memory::read(&path).and_then(|now| {
            if now != before {
                return Err("the memory changed meanwhile; see `memory list`".into());
            }
            memory::write(&path, &change.text)
        });
        if written.is_ok() {
            let text = change.new.or(change.old).unwrap_or_default();
            did(done, &[("text", &text)], cx);
        }
        reply.send(written.map(|()| "memory updated".into()));
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn dialogs_that_can_grant_are_recognised() {
        for yes in [
            " ❯ 1. Yes",
            "│   2. Yes, and don't ask again",
            "1. Allow once",
        ] {
            assert!(offers_yes(yes), "{yes}");
        }
        for no in ["1. Rust", "> Yes please", "Version 1.2. Yes"] {
            assert!(!offers_yes(no), "{no}");
        }
    }

    #[test]
    fn selection_dialogs_are_recognised() {
        assert!(has_menu("  Which one?\n❯ 1. Red\n  2. Blue"));
        assert!(has_menu("│ ❯ 2. Blue"));
        assert!(!has_menu("> fix bug 1. then 2.\n❯ hello. world"));
    }

    #[test]
    fn the_confirmed_command_shows_its_arguments() {
        let argv = ["commands", "add", "x", "--command", "echo hi"].map(String::from);
        assert_eq!(
            command_line(&argv),
            "agentory commands add x --command \"echo hi\""
        );
    }

    #[test]
    fn prompts_cannot_reach_the_shell_or_send_keys() {
        assert!(clean_prompt(" ! rm -rf .").is_err());
        assert!(clean_prompt("\x1b!ls").is_err());
        assert!(clean_prompt(" \r\n").is_err());
        assert_eq!(
            clean_prompt("fix\x1b[Z it\r\nnow").unwrap(),
            "fix[Z it\nnow"
        );
    }
}
