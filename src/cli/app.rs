use super::{take_flag, workflow::take_value};
use crate::control::{self, Op};
use crate::state::orchestrator::memory::Edit;
use crate::state::orchestrator::shell;

#[derive(Debug, PartialEq)]
pub enum Command {
    State,
    Projects,
    Focus {
        project: Option<String>,
    },
    Unfocus,
    Fold {
        project: Option<String>,
        expand: bool,
    },
    Open {
        page: String,
        project: Option<String>,
    },
    SessionList {
        project: Option<String>,
    },
    SessionShow(String),
    SessionNew {
        project: Option<String>,
        prompt: Option<String>,
        worktree: bool,
    },
    SessionPrompt {
        id: String,
        text: String,
    },
    SessionSelect(String),
    SessionClose(String),
    Approve(String),
    Deny(String),
    Answer {
        id: String,
        option: u8,
    },
    SkillList {
        project: Option<String>,
    },
    SkillSearch(String),
    SkillInstall {
        name: String,
        project: Option<String>,
        global: bool,
    },
    SkillToggle {
        name: String,
        project: Option<String>,
        enabled: bool,
    },
    SkillRemove {
        name: String,
        project: Option<String>,
    },
    Scripts {
        project: Option<String>,
    },
    RunScript {
        name: String,
        project: Option<String>,
    },
    StopScript(String),
    TerminalOpen {
        project: Option<String>,
        shell: Option<String>,
    },
    TerminalRun {
        id: String,
        text: String,
    },
    TerminalSend {
        id: String,
        text: String,
    },
    TerminalKey {
        id: String,
        key: String,
    },
    MemoryList,
    Memory(Edit),
}

pub const PAGES: [&str; 12] = [
    "sessions",
    "settings",
    "claude-settings",
    "skills",
    "docs",
    "git",
    "github",
    "accounts",
    "history",
    "workflows",
    "graphify",
    "office",
];

pub fn parse(argv: &[String]) -> Result<Command, String> {
    let mut args: Vec<&str> = argv.iter().map(String::as_str).collect();
    // Typed text is taken as is, even when it looks like a flag.
    if let ["terminal", verb @ ("run" | "send"), id, text] = args.as_slice() {
        let (id, text) = (id.to_string(), text.to_string());
        return Ok(if *verb == "run" {
            Command::TerminalRun { id, text }
        } else {
            Command::TerminalSend { id, text }
        });
    }
    let shell = take_value(&mut args, "--shell").map_err(|e| e.message)?;
    let project = take_value(&mut args, "--project").map_err(|e| e.message)?;
    let prompt = take_value(&mut args, "--prompt").map_err(|e| e.message)?;
    let worktree = take_flag(&mut args, "--worktree");
    let global = take_flag(&mut args, "--global");
    let one = |s: &str| s.to_string();
    let command = match args.as_slice() {
        ["state"] => Command::State,
        ["projects"] => Command::Projects,
        ["focus"] => Command::Focus { project },
        ["unfocus"] => Command::Unfocus,
        [verb @ ("expand" | "collapse")] => Command::Fold {
            project,
            expand: *verb == "expand",
        },
        ["open", page] if PAGES.contains(page) => Command::Open {
            page: one(page),
            project,
        },
        ["open", page] => {
            return Err(format!(
                "unknown page `{page}` (one of {})",
                PAGES.join(", ")
            ));
        }
        ["session", "list"] => Command::SessionList { project },
        ["session", "show", id] => Command::SessionShow(one(id)),
        ["session", "new"] => Command::SessionNew {
            project,
            prompt,
            worktree,
        },
        ["session", "prompt", id, text] => Command::SessionPrompt {
            id: one(id),
            text: one(text),
        },
        ["session", "select", id] => Command::SessionSelect(one(id)),
        ["session", "close", id] => Command::SessionClose(one(id)),
        ["session", "approve", id] => Command::Approve(one(id)),
        ["session", "deny", id] => Command::Deny(one(id)),
        ["session", "answer", id, option] => Command::Answer {
            id: one(id),
            option: option
                .parse()
                .ok()
                .filter(|n| (1..=9).contains(n))
                .ok_or("the option must be a number from 1 to 9")?,
        },
        ["skill", "list"] => Command::SkillList { project },
        ["skill", "search", term] => Command::SkillSearch(one(term)),
        ["skill", "install", name] => Command::SkillInstall {
            name: one(name),
            project,
            global,
        },
        ["skill", verb @ ("enable" | "disable"), name] => Command::SkillToggle {
            name: one(name),
            project,
            enabled: *verb == "enable",
        },
        ["skill", "remove", name] => Command::SkillRemove {
            name: one(name),
            project,
        },
        ["command", "list"] => Command::Scripts { project },
        ["command", "run", name] => Command::RunScript {
            name: one(name),
            project,
        },
        ["command", "stop", id] => Command::StopScript(one(id)),
        ["terminal", "open"] => Command::TerminalOpen { project, shell },
        ["terminal", "key", id, key] if shell::KEYS.iter().any(|(name, _)| name == key) => {
            Command::TerminalKey {
                id: one(id),
                key: one(key),
            }
        }
        ["terminal", "key", _, key] => {
            let names: Vec<&str> = shell::KEYS.iter().map(|(name, _)| *name).collect();
            return Err(format!("unknown key `{key}` (one of {})", names.join(", ")));
        }
        ["memory", "list"] => Command::MemoryList,
        ["memory", "add", text] => Command::Memory(Edit::Add(one(text))),
        ["memory", "set", n, text] => Command::Memory(Edit::Set(entry_number(n)?, one(text))),
        ["memory", "rm", n] => Command::Memory(Edit::Remove(entry_number(n)?)),
        _ => return Err("unknown command. See `agentory app --help`".into()),
    };
    Ok(command)
}

fn entry_number(n: &str) -> Result<usize, String> {
    n.parse()
        .ok()
        .filter(|n| *n > 0)
        .ok_or_else(|| "give the entry's number from `memory list`".into())
}

/// Whether a command of another CLI area needs the user's yes when the orchestrator runs it: it
/// deletes something, or writes text the app later executes. Errs toward asking.
pub fn needs_confirmation(argv: &[String]) -> bool {
    let has = |words: &[&str]| argv.iter().skip(1).any(|a| words.contains(&a.as_str()));
    match argv.first().map(String::as_str) {
        Some("commands") => has(&["add", "set", "rm"]),
        Some("workflow") => has(&["delete", "rm", "apply"]),
        Some("settings") => has(&["set", "reset"]) && has(&["claude-command"]),
        _ => false,
    }
}

fn wants_help(argv: &[String]) -> bool {
    let mut args: Vec<&str> = argv.iter().map(String::as_str).collect();
    if let ["terminal", "run" | "send", _, _] = args.as_slice() {
        return false;
    }
    for flag in ["--project", "--prompt", "--shell"] {
        // A flag left without a value stays put, and `parse` reports it.
        let _ = take_value(&mut args, flag);
    }
    take_flag(&mut args, "--worktree");
    take_flag(&mut args, "--global");
    if let ["session", "prompt", _, _] = args.as_slice() {
        return false;
    }
    args.iter().any(|a| matches!(*a, "--help" | "-h"))
}

pub fn run(args: &[String]) -> i32 {
    if args.is_empty() || wants_help(args) {
        println!("{}", help_text());
        return if args.is_empty() {
            super::EXIT_USAGE
        } else {
            0
        };
    }
    let Some(endpoint) = control::from_env() else {
        eprintln!("error: `agentory app` is only available to the orchestrator session");
        return super::EXIT_USAGE;
    };
    if let Err(message) = parse(args) {
        eprintln!("error: {message}");
        return super::EXIT_USAGE;
    }
    match control::call(&endpoint, Op::Run, args) {
        Ok(Ok(out)) => {
            println!("{out}");
            0
        }
        Ok(Err(message)) => {
            eprintln!("error: {message}");
            super::EXIT_FAILURE
        }
        Err(e) => {
            eprintln!("error: could not reach the app: {e}");
            super::EXIT_FAILURE
        }
    }
}

pub fn authorize(endpoint: &control::Endpoint, args: &[String]) -> Result<(), String> {
    control::call(endpoint, Op::Authorize, args)
        .map_err(|e| format!("could not reach the app: {e}"))?
        .map(drop)
}

pub fn help_text() -> String {
    format!(
        "Drive the running Agentory app. Only the orchestrator session can use it.\n\n\
         USAGE:\n  \
         agentory app state                               page, selected project, active session\n  \
         agentory app projects\n  \
         agentory app focus [--project P]                 the sidebar hides the other projects\n  \
         agentory app unfocus                             list every project again\n  \
         agentory app expand [--project P]                open its sidebar fold, revealing it\n  \
         agentory app collapse [--project P]              close its sidebar fold\n  \
         agentory app open PAGE [--project P]             {pages}\n  \
         agentory app session list [--project P]\n  \
         agentory app session show ID                     status, last result, question, screen\n  \
         agentory app session new [--project P] [--prompt TEXT] [--worktree]\n  \
         agentory app session prompt ID TEXT\n  \
         agentory app session select ID\n  \
         agentory app session close ID\n  \
         agentory app session approve ID | deny ID        a permission dialog\n  \
         agentory app session answer ID N                 option N of a question dialog\n  \
         agentory app skill list [--project P]\n  \
         agentory app skill search TERM\n  \
         agentory app skill install NAME [--project P] [--global]\n  \
         agentory app skill enable|disable|remove NAME [--project P]\n  \
         agentory app command list [--project P]\n  \
         agentory app command run ID|LABEL [--project P]\n  \
         agentory app command stop SESSION_ID             sends Ctrl+C\n  \
         agentory app terminal open [--project P] [--shell S]\n  \
         agentory app terminal run ID TEXT                a command line at a shell prompt\n  \
         agentory app terminal send ID TEXT               answers what a running program asks\n  \
         agentory app terminal key ID KEY                 {keys}\n  \
         agentory app memory list                         what is remembered, numbered\n  \
         agentory app memory add TEXT                     only when the user asks\n  \
         agentory app memory set N TEXT | rm N\n\n\
         P is a project id, name or folder; the selected project when omitted. S is a shell such \
         as pwsh or git-bash; the project's or last used one when omitted. `terminal` commands wait \
         for the shell and return its recent output. Risky actions, and everything typed into a \
         terminal but ctrl-c, wait for the user to confirm in the app.",
        pages = PAGES.join(", "),
        keys = shell::KEYS.map(|(name, _)| name).join(" ")
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    fn argv(s: &str) -> Vec<String> {
        s.split_whitespace().map(str::to_string).collect()
    }

    #[test]
    fn commands_parse() {
        assert_eq!(
            parse(&argv("session new --project api --prompt fix --worktree")).unwrap(),
            Command::SessionNew {
                project: Some("api".into()),
                prompt: Some("fix".into()),
                worktree: true
            }
        );
        assert_eq!(
            parse(&argv("focus --project api")).unwrap(),
            Command::Focus {
                project: Some("api".into())
            }
        );
        assert_eq!(parse(&argv("unfocus")).unwrap(), Command::Unfocus);
        assert_eq!(
            parse(&argv("expand --project api")).unwrap(),
            Command::Fold {
                project: Some("api".into()),
                expand: true
            }
        );
        assert_eq!(
            parse(&argv("collapse")).unwrap(),
            Command::Fold {
                project: None,
                expand: false
            }
        );
        assert_eq!(
            parse(&argv("session answer s1 2")).unwrap(),
            Command::Answer {
                id: "s1".into(),
                option: 2
            }
        );
        assert!(parse(&argv("session answer s1 0")).is_err());
        assert!(parse(&argv("open nowhere")).is_err());
        assert!(parse(&argv("confirm")).is_err());
    }

    #[test]
    fn help_is_found_anywhere_but_in_values() {
        for help in [
            "--help",
            "session list --help",
            "session list --project api -h",
            "session prompt --help",
            "session prompt s1 hi --help",
        ] {
            assert!(wants_help(&argv(help)), "{help}");
        }
        for not_help in [
            "session new --prompt --help",
            "session list --project -h",
            "session prompt s1 --help",
        ] {
            assert!(!wants_help(&argv(not_help)), "{not_help}");
        }
    }

    #[test]
    fn terminal_commands_parse() {
        let terminal = |args: &[&str]| {
            let args: Vec<String> = args.iter().map(|a| a.to_string()).collect();
            assert!(!wants_help(&args), "{args:?}");
            parse(&args)
        };
        assert_eq!(
            terminal(&["terminal", "open", "--shell", "git-bash"]),
            Ok(Command::TerminalOpen {
                project: None,
                shell: Some("git-bash".into())
            })
        );
        for text in ["git log -h", "--help", "--project"] {
            assert_eq!(
                terminal(&["terminal", "run", "t1", text]),
                Ok(Command::TerminalRun {
                    id: "t1".into(),
                    text: text.into()
                })
            );
        }
        assert!(terminal(&["terminal", "key", "t1", "ctrl-c"]).is_ok());
        assert!(terminal(&["terminal", "key", "t1", "f5"]).is_err());
    }

    #[test]
    fn memory_commands_parse() {
        let memory = |args: &[&str]| parse(&args.iter().map(|a| a.to_string()).collect::<Vec<_>>());
        assert_eq!(memory(&["memory", "list"]), Ok(Command::MemoryList));
        assert_eq!(
            memory(&["memory", "add", "api is the backend"]),
            Ok(Command::Memory(Edit::Add("api is the backend".into())))
        );
        assert_eq!(
            memory(&["memory", "set", "2", "new fact"]),
            Ok(Command::Memory(Edit::Set(2, "new fact".into())))
        );
        assert_eq!(
            memory(&["memory", "rm", "1"]),
            Ok(Command::Memory(Edit::Remove(1)))
        );
        assert!(memory(&["memory", "rm", "0"]).is_err());
        assert!(memory(&["memory", "add"]).is_err());
    }

    #[test]
    fn destructive_and_executable_writes_need_a_yes() {
        for risky in [
            "commands add x --command y",
            "commands --project p set id --command y",
            "commands rm id --yes",
            "workflow delete w",
            "workflow step rm w 1",
            "workflow apply w",
            "settings set claude-command evil",
            "settings --project p reset claude-command",
        ] {
            assert!(needs_confirmation(&argv(risky)), "{risky}");
        }
        for fine in [
            "commands list",
            "workflow list",
            "settings set theme dark",
            "settings get claude-command",
            "tasks post title",
        ] {
            assert!(!needs_confirmation(&argv(fine)), "{fine}");
        }
    }
}
