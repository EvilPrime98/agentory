//! The GitHub account a project uses for git and `gh`, and the author of its commits, applied
//! through the environment of each process so the machine's `gh` account and git config stay
//! untouched. Only the login is stored for the account; its token is read from `gh` when a process
//! starts.

use std::path::{Path, PathBuf};
use std::process::Stdio;
use std::sync::RwLock;

use tokio::process::Command;

use crate::model::{GitAuthor, Project};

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

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Profile {
    pub login: Option<String>,
    pub author: Option<GitAuthor>,
}

impl Profile {
    pub fn of(project: &Project) -> Self {
        Self {
            login: project.github_account.clone(),
            author: project.git_author.clone(),
        }
    }
}

static PROJECTS: RwLock<Vec<(PathBuf, Profile)>> = RwLock::new(Vec::new());

/// Called whenever the project list changes, so calls made by folder find their profile.
pub fn register(projects: &[Project]) {
    let entries = projects
        .iter()
        .filter(|p| !p.is_global())
        .map(|p| (normalized(&p.path), Profile::of(p)))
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

fn pick(entries: &[(PathBuf, Profile)], dir: &Path, checkout: Option<Checkout>) -> Profile {
    let dir = normalized(dir);
    let containing = |path: &Path| {
        entries
            .iter()
            .filter(|(p, _)| path.starts_with(p))
            .max_by_key(|(p, _)| p.components().count())
    };
    let direct = containing(&dir);
    if let Some(Checkout { root, main_repo }) = checkout {
        if let Some((path, profile)) = direct
            && path.starts_with(&root)
        {
            return profile.clone();
        }
        // A worktree lives outside its project's folder.
        if let Some(main) = main_repo
            && let Some((_, profile)) =
                containing(&main).or_else(|| entries.iter().find(|(p, _)| p.starts_with(&main)))
        {
            return profile.clone();
        }
    }
    direct
        .map(|(_, profile)| profile.clone())
        .unwrap_or_default()
}

fn profile_for(dir: &Path) -> Profile {
    let entries = PROJECTS.read().map(|e| e.clone()).unwrap_or_default();
    if entries.iter().all(|(_, p)| *p == Profile::default()) {
        return Profile::default();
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
    token: Option<String>,
    author: Option<&GitAuthor>,
    inherited_git_configs: usize,
    wslenv: Option<String>,
) -> Vec<(String, String)> {
    let mut env = Vec::new();
    let mut configs: Vec<(&str, &str)> = Vec::new();
    if let Some(token) = token {
        env.push(("GH_TOKEN".to_string(), token));
        // The empty value drops every helper configured before it.
        configs.extend([(CREDENTIAL_KEY, ""), (CREDENTIAL_KEY, CREDENTIAL_HELPER)]);
    }
    if let Some(author) = author {
        configs.extend([("user.name", &*author.name), ("user.email", &*author.email)]);
    }
    if configs.is_empty() {
        return env;
    }
    for (i, (key, value)) in configs.iter().enumerate() {
        let n = inherited_git_configs + i;
        env.push((format!("GIT_CONFIG_KEY_{n}"), key.to_string()));
        env.push((format!("GIT_CONFIG_VALUE_{n}"), value.to_string()));
    }
    env.push((
        "GIT_CONFIG_COUNT".into(),
        (inherited_git_configs + configs.len()).to_string(),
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

fn environment(token: Option<String>, author: Option<&GitAuthor>) -> Vec<(String, String)> {
    let base = std::env::var("GIT_CONFIG_COUNT")
        .ok()
        .and_then(|n| n.parse().ok())
        .unwrap_or(0);
    account_variables(token, author, base, std::env::var("WSLENV").ok())
}

/// Blocking: for processes started from the UI thread.
pub fn env_blocking(profile: &Profile) -> Vec<(String, String)> {
    let token = profile
        .login
        .as_deref()
        .map(|login| token_from(token_command(login).output()));
    environment(token, profile.author.as_ref())
}

async fn token(login: &str) -> String {
    let mut cmd = Command::from(token_command(login));
    cmd.kill_on_drop(true);
    token_from(cmd.output().await)
}

pub async fn env_for_dir(dir: &Path) -> Vec<(String, String)> {
    let Profile { login, author } = profile_for(dir);
    let token = match login {
        Some(login) => Some(token(&login).await),
        None => None,
    };
    environment(token, author.as_ref())
}

pub async fn env_for_call(program: &str, args: &[&str], dir: &Path) -> Vec<(String, String)> {
    let local = program == "git" && args.first().is_some_and(|a| LOCAL_GIT.contains(a));
    if local || !matches!(program, "git" | "gh") {
        return Vec::new();
    }
    env_for_dir(dir).await
}

pub fn has_account(dir: &Path) -> bool {
    profile_for(dir).login.is_some()
}

pub async fn machine_author(dir: &Path) -> Option<GitAuthor> {
    let args = ["config", "--get-regexp", r"^user\.(name|email)$"];
    let out = super::capture_with_env("git", &args, dir, Vec::new(), false)
        .await
        .ok()?;
    // Git lists the values from the lowest to the highest priority.
    let last = |key: &str| {
        out.lines()
            .filter_map(|line| line.strip_prefix(key)?.strip_prefix(' '))
            .next_back()
            .filter(|value| !value.is_empty())
            .map(str::to_string)
    };
    Some(GitAuthor {
        name: last("user.name")?,
        email: last("user.email")?,
    })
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

    fn author() -> GitAuthor {
        GitAuthor {
            name: "Zoë Project".into(),
            email: "zoe@example.com".into(),
        }
    }

    fn get<'a>(env: &'a [(String, String)], key: &str) -> Option<&'a str> {
        env.iter().find(|(n, _)| n == key).map(|(_, v)| v.as_str())
    }

    #[test]
    fn folders_and_worktrees_find_their_project() {
        let entry = |p: &str, l: Option<&str>| {
            let profile = Profile {
                login: l.map(str::to_string),
                author: None,
            };
            (normalized(Path::new(p)), profile)
        };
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
        assert_eq!(at("/home/code/app/src", None).login.as_deref(), Some("app"));
        assert_eq!(at("/home/code/app/vendor", None).login, None);
        let worktree = Some(("/home/data/wt", Some("/home/code/app")));
        assert_eq!(at("/home/data/wt", worktree).login.as_deref(), Some("app"));
        assert_eq!(at("/elsewhere", None), Profile::default());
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
        let env = account_variables(Some("t".into()), None, 1, Some("A/p".into()));
        assert_eq!(get(&env, "GIT_CONFIG_COUNT"), Some("3"));
        assert_eq!(get(&env, "GIT_CONFIG_VALUE_1"), Some(""));
        assert!(get(&env, "WSLENV").unwrap().starts_with("A/p:GH_TOKEN:"));
    }

    #[test]
    fn the_account_and_the_author_apply_on_their_own_or_together() {
        let vars = |token: Option<&str>, author: Option<&GitAuthor>| {
            account_variables(token.map(str::to_string), author, 0, None)
        };
        let author = author();

        assert!(vars(None, None).is_empty());

        let login = vars(Some("t"), None);
        assert_eq!(get(&login, "GH_TOKEN"), Some("t"));
        assert_eq!(get(&login, "GIT_CONFIG_COUNT"), Some("2"));
        assert_eq!(get(&login, "GIT_CONFIG_KEY_1"), Some(CREDENTIAL_KEY));
        assert_eq!(get(&login, "GIT_CONFIG_VALUE_1"), Some(CREDENTIAL_HELPER));
        assert_eq!(get(&login, "GIT_CONFIG_KEY_2"), None);

        let alone = vars(None, Some(&author));
        assert_eq!(get(&alone, "GH_TOKEN"), None);
        assert_eq!(get(&alone, "GIT_CONFIG_COUNT"), Some("2"));
        assert_eq!(get(&alone, "GIT_CONFIG_KEY_0"), Some("user.name"));
        assert_eq!(get(&alone, "GIT_CONFIG_VALUE_1"), Some("zoe@example.com"));
        assert!(get(&alone, "WSLENV").unwrap().contains("GIT_CONFIG_KEY_0"));

        let both = vars(Some("t"), Some(&author));
        assert_eq!(get(&both, "GIT_CONFIG_COUNT"), Some("4"));
        assert_eq!(get(&both, "GIT_CONFIG_KEY_1"), Some(CREDENTIAL_KEY));
        assert_eq!(get(&both, "GIT_CONFIG_KEY_2"), Some("user.name"));
        assert_eq!(get(&both, "GIT_CONFIG_VALUE_2"), Some("Zoë Project"));
    }

    #[tokio::test]
    async fn git_commits_as_the_injected_author() {
        let repo = std::env::temp_dir().join(format!("agentory-author-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&repo);
        std::fs::create_dir_all(&repo).unwrap();
        let env = account_variables(None, Some(&author()), 0, None);
        let git = async |args: &[&str]| {
            let out = Command::new("git")
                .args(args)
                .current_dir(&repo)
                // Either would win over `user.*`.
                .env_remove("GIT_AUTHOR_NAME")
                .env_remove("GIT_AUTHOR_EMAIL")
                .env_remove("GIT_COMMITTER_NAME")
                .env_remove("GIT_COMMITTER_EMAIL")
                .envs(env.clone())
                .output()
                .await
                .unwrap();
            assert!(out.status.success(), "git {args:?}: {out:?}");
            String::from_utf8_lossy(&out.stdout).trim().to_string()
        };
        git(&["init"]).await;
        git(&["config", "user.name", "Local"]).await;
        git(&["config", "user.email", "local@example.com"]).await;
        git(&["config", "commit.gpgsign", "false"]).await;
        git(&["commit", "--allow-empty", "-m", "x"]).await;
        assert_eq!(
            git(&["log", "-1", "--format=%an|%ae|%cn|%ce"]).await,
            "Zoë Project|zoe@example.com|Zoë Project|zoe@example.com"
        );
        let _ = std::fs::remove_dir_all(&repo);
    }

    #[tokio::test]
    async fn the_machine_author_is_the_one_in_the_repo_config() {
        let repo = std::env::temp_dir().join(format!("agentory-machine-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&repo);
        std::fs::create_dir_all(&repo).unwrap();
        for args in [
            &["init"][..],
            &["config", "user.name", "Local Name"],
            &["config", "user.email", "local@example.com"],
        ] {
            crate::backend::sh(&repo, args).await;
        }
        let found = machine_author(&repo).await.unwrap();
        assert_eq!(found.name, "Local Name");
        assert_eq!(found.email, "local@example.com");
        let _ = std::fs::remove_dir_all(&repo);
    }

    /// Git itself must take the token over any helper the machine has configured.
    #[tokio::test]
    async fn git_reads_the_token_from_the_environment() {
        use tokio::io::AsyncWriteExt as _;

        let mut child = Command::new("git")
            .args(["credential", "fill"])
            .envs(account_variables(Some("secret".into()), None, 0, None))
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
