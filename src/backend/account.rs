//! The GitHub account a project uses for git and `gh`, applied through the environment of each
//! process so the machine's `gh` account and git config stay untouched. Only the login is stored;
//! the token is read from `gh` when a process starts.

use std::path::{Path, PathBuf};
use std::process::Stdio;
use std::sync::RwLock;

use tokio::process::Command;

use crate::model::Project;

const HOST: &str = "github.com";

/// Injected when the chosen account has no token, so GitHub refuses the operation instead of
/// another account being used.
const UNAVAILABLE_TOKEN: &str = "agentory-account-unavailable";

const CREDENTIAL_KEY: &str = "credential.https://github.com.helper";

/// Answers git from `GH_TOKEN`. A shell function, so it needs no `gh` on the process `PATH`.
const CREDENTIAL_HELPER: &str = r#"!f() { test "$1" = get && printf 'username=x-access-token\npassword=%s\n' "$GH_TOKEN"; }; f"#;

/// Git subcommands that never reach GitHub. They run often, so they skip the token lookup.
const LOCAL_GIT: [&str; 9] = [
    "status",
    "diff",
    "log",
    "rev-parse",
    "show",
    "for-each-ref",
    "ls-files",
    "rev-list",
    "merge-base",
];

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum State {
    Ok,
    Rejected,
    /// `gh` could not check it (offline, timeout).
    Unknown,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Account {
    pub login: String,
    pub global: bool,
    pub state: State,
}

static PROJECTS: RwLock<Vec<(PathBuf, Option<String>)>> = RwLock::new(Vec::new());

/// Called whenever the project list changes, so calls made by folder find their account.
pub fn register(projects: &[Project]) {
    let entries = projects
        .iter()
        .filter(|p| !p.is_global())
        .map(|p| (normalized(&p.path), p.github_account.clone()))
        .collect();
    if let Ok(mut saved) = PROJECTS.write() {
        *saved = entries;
    }
}

fn normalized(path: &Path) -> PathBuf {
    if cfg!(windows) {
        PathBuf::from(path.to_string_lossy().to_lowercase())
    } else {
        path.to_path_buf()
    }
}

struct Checkout {
    root: PathBuf,
    main_repo: Option<PathBuf>,
}

fn checkout_of(dir: &Path) -> Option<Checkout> {
    let root = dir.ancestors().find(|a| a.join(".git").exists())?;
    let main_repo = std::fs::read_to_string(root.join(".git"))
        .ok()
        .and_then(|text| {
            let gitdir = Path::new(text.strip_prefix("gitdir:")?.trim());
            let worktrees = gitdir.parent()?;
            (worktrees.file_name()? == "worktrees").then_some(())?;
            Some(normalized(worktrees.parent()?.parent()?))
        });
    Some(Checkout {
        root: normalized(root),
        main_repo,
    })
}

fn pick(
    entries: &[(PathBuf, Option<String>)],
    dir: &Path,
    checkout: Option<Checkout>,
) -> Option<String> {
    let dir = normalized(dir);
    let containing = |path: &Path| {
        entries
            .iter()
            .filter(|(p, _)| path.starts_with(p))
            .max_by_key(|(p, _)| p.components().count())
    };
    let direct = containing(&dir);
    if let Some(Checkout { root, main_repo }) = checkout {
        if let Some((path, login)) = direct
            && path.starts_with(&root)
        {
            return login.clone();
        }
        // A worktree lives outside its project's folder.
        if let Some(main) = main_repo
            && let Some((_, login)) =
                containing(&main).or_else(|| entries.iter().find(|(p, _)| p.starts_with(&main)))
        {
            return login.clone();
        }
    }
    direct.and_then(|(_, login)| login.clone())
}

fn login_for(dir: &Path) -> Option<String> {
    let entries = PROJECTS.read().ok()?.clone();
    if entries.iter().all(|(_, login)| login.is_none()) {
        return None;
    }
    pick(&entries, dir, checkout_of(dir))
}

fn gh(args: &[&str]) -> std::process::Command {
    let mut cmd = std::process::Command::new("gh");
    cmd.args(args)
        .env("PATH", crate::selfbuild::preflight::augmented_path())
        // An inherited token would hide the accounts `gh` has stored.
        .env_remove("GH_TOKEN")
        .env_remove("GITHUB_TOKEN")
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt as _;
        cmd.creation_flags(0x0800_0000); // CREATE_NO_WINDOW
    }
    cmd
}

fn token_command(login: &str) -> std::process::Command {
    gh(&["auth", "token", "--hostname", HOST, "--user", login])
}

fn token_from(output: std::io::Result<std::process::Output>) -> String {
    output
        .ok()
        .filter(|o| o.status.success())
        .map(|o| String::from_utf8_lossy(&o.stdout).trim().to_string())
        .filter(|t| !t.is_empty())
        .unwrap_or_else(|| UNAVAILABLE_TOKEN.to_string())
}

fn account_variables(
    token: String,
    inherited_git_configs: usize,
    wslenv: Option<String>,
) -> Vec<(String, String)> {
    let mut env = vec![("GH_TOKEN".to_string(), token)];
    // The empty value drops every helper configured before it.
    for (i, value) in ["", CREDENTIAL_HELPER].into_iter().enumerate() {
        let n = inherited_git_configs + i;
        env.push((format!("GIT_CONFIG_KEY_{n}"), CREDENTIAL_KEY.to_string()));
        env.push((format!("GIT_CONFIG_VALUE_{n}"), value.to_string()));
    }
    env.push((
        "GIT_CONFIG_COUNT".into(),
        (inherited_git_configs + 2).to_string(),
    ));
    // WSL only receives the variables named here.
    let names: Vec<&str> = env.iter().map(|(k, _)| k.as_str()).collect();
    let shared = wslenv
        .iter()
        .map(String::as_str)
        .chain(names)
        .filter(|s| !s.is_empty())
        .collect::<Vec<_>>()
        .join(":");
    env.push(("WSLENV".into(), shared));
    env
}

fn environment(token: String) -> Vec<(String, String)> {
    let base = std::env::var("GIT_CONFIG_COUNT")
        .ok()
        .and_then(|n| n.parse().ok())
        .unwrap_or(0);
    account_variables(token, base, std::env::var("WSLENV").ok())
}

/// Blocking: for processes started from the UI thread.
pub fn env_blocking(login: &str) -> Vec<(String, String)> {
    environment(token_from(token_command(login).output()))
}

async fn env(login: &str) -> Vec<(String, String)> {
    let mut cmd = Command::from(token_command(login));
    cmd.kill_on_drop(true);
    environment(token_from(cmd.output().await))
}

pub async fn env_for_dir(dir: &Path) -> Vec<(String, String)> {
    match login_for(dir) {
        Some(login) => env(&login).await,
        None => Vec::new(),
    }
}

pub async fn env_for_call(program: &str, args: &[&str], dir: &Path) -> Vec<(String, String)> {
    let local = program == "git" && args.first().is_some_and(|a| LOCAL_GIT.contains(a));
    if local || !matches!(program, "git" | "gh") {
        return Vec::new();
    }
    env_for_dir(dir).await
}

pub fn has_account(dir: &Path) -> bool {
    login_for(dir).is_some()
}

fn parse_status(text: &str) -> Vec<Account> {
    let marker = format!(" to {HOST} account ");
    let mut accounts: Vec<Account> = Vec::new();
    for line in text.lines() {
        if let Some((before, after)) = line.split_once(&marker) {
            let Some(login) = after.split_whitespace().next() else {
                continue;
            };
            let state = if before.ends_with("Logged in") {
                State::Ok
            } else if before.ends_with("Failed to log in") {
                State::Rejected
            } else {
                State::Unknown
            };
            accounts.push(Account {
                login: login.to_string(),
                global: false,
                state,
            });
        } else if line.trim() == "- Active account: true"
            && let Some(last) = accounts.last_mut()
        {
            last.global = true;
        }
    }
    accounts
}

pub async fn list() -> Option<Vec<Account>> {
    let mut cmd = Command::from(gh(&["auth", "status", "--hostname", HOST]));
    cmd.kill_on_drop(true);
    // The exit status is a failure as soon as one account is broken, so only the text counts.
    let out = cmd.output().await.ok()?;
    let text = [out.stdout, out.stderr].concat();
    Some(parse_status(&String::from_utf8_lossy(&text)))
}

fn is_ssh(url: &str) -> bool {
    url.starts_with("ssh://")
        || (!url.contains("://")
            && url
                .split_once(':')
                .is_some_and(|(host, _)| host.contains('@') && !host.contains(['/', '\\'])))
}

/// Does the repo in `dir` push or pull over SSH, which the chosen account does not reach?
pub async fn has_ssh_remote(dir: &Path) -> bool {
    super::capture("git", &["remote", "-v"], dir)
        .await
        .is_ok_and(|out| {
            out.lines()
                .filter_map(|l| l.split_whitespace().nth(1))
                .any(is_ssh)
        })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn status_text_gives_each_account_its_state() {
        let text = "github.com\n  \
            ✓ Logged in to github.com account one (keyring)\n  - Active account: true\n\n  \
            X Failed to log in to github.com account two (keyring)\n  - Active account: false\n  \
            X Timeout trying to log in to github.com account three (keyring)\n";
        let found: Vec<_> = parse_status(text)
            .into_iter()
            .map(|a| (a.login, a.global, a.state))
            .collect();
        assert_eq!(
            found,
            [
                ("one".to_string(), true, State::Ok),
                ("two".to_string(), false, State::Rejected),
                ("three".to_string(), false, State::Unknown),
            ]
        );
    }

    #[test]
    fn folders_and_worktrees_find_their_project() {
        let entry = |p: &str, l: Option<&str>| (normalized(Path::new(p)), l.map(str::to_string));
        let entries = [
            entry("/home", Some("home")),
            entry("/home/code/app", Some("app")),
            entry("/home/code/app/vendor", None),
        ];
        let at = |dir: &str, checkout: Option<(&str, Option<&str>)>| {
            let checkout = checkout.map(|(root, main)| {
                let norm = |p: &str| normalized(Path::new(p));
                Checkout {
                    root: norm(root),
                    main_repo: main.map(norm),
                }
            });
            pick(&entries, Path::new(dir), checkout)
        };
        assert_eq!(at("/home/code/app/src", None).as_deref(), Some("app"));
        assert_eq!(at("/home/code/app/vendor", None), None);
        let worktree = Some(("/home/data/wt", Some("/home/code/app")));
        assert_eq!(at("/home/data/wt", worktree).as_deref(), Some("app"));
        assert_eq!(at("/elsewhere", None), None);
    }

    #[test]
    fn only_ssh_urls_count_as_ssh() {
        assert!(is_ssh("git@github.com:o/r.git"));
        assert!(is_ssh("ssh://git@github.com/o/r"));
        assert!(!is_ssh("https://github.com/o/r.git"));
        assert!(!is_ssh("C:/repos/origin.git"));
        assert!(!is_ssh("../origin"));
    }

    #[test]
    fn inherited_git_config_and_wslenv_are_kept() {
        let env = account_variables("t".into(), 1, Some("A/p".into()));
        let get = |k: &str| env.iter().find(|(n, _)| n == k).map(|(_, v)| v.as_str());
        assert_eq!(get("GIT_CONFIG_COUNT"), Some("3"));
        assert_eq!(get("GIT_CONFIG_VALUE_1"), Some(""));
        assert!(get("WSLENV").unwrap().starts_with("A/p:GH_TOKEN:"));
    }

    /// Git itself must take the token over any helper the machine has configured.
    #[tokio::test]
    async fn git_reads_the_token_from_the_environment() {
        use tokio::io::AsyncWriteExt as _;

        let mut child = Command::new("git")
            .args(["credential", "fill"])
            .envs(account_variables("secret".into(), 0, None))
            .env("GIT_TERMINAL_PROMPT", "0")
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .spawn()
            .unwrap();
        let mut stdin = child.stdin.take().unwrap();
        stdin
            .write_all(b"protocol=https\nhost=github.com\n\n")
            .await
            .unwrap();
        drop(stdin);
        let out = child.wait_with_output().await.unwrap();
        let text = String::from_utf8_lossy(&out.stdout);
        assert!(text.contains("password=secret"), "{text}");
    }
}
