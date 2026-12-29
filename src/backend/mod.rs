//! Plain async functions over the outside world (`git`, the built-in `spm`). Call them only through
//! `runtime::run`.

pub mod account;
pub mod claude_settings;
pub mod completions;
pub mod context;
pub mod gh;
pub mod git;
pub mod graphify;
pub mod scripts;
pub mod skill_draft;
pub mod spm;
pub mod summary;
pub mod tasks;
pub mod transcripts;
pub mod workflow;

use std::path::Path;
use std::process::{ExitStatus, Stdio};

use tokio::process::Command;

/// Run `program args…` in `dir` and return its stdout, or the stderr/exit status as the error.
pub(crate) async fn capture(program: &str, args: &[&str], dir: &Path) -> Result<String, String> {
    let env = account::env_for_call(program, args, dir).await;
    capture_with_env(program, args, dir, env, false).await
}

/// Like [`capture`], but the error keeps stdout as well as stderr: git reports merge conflicts
/// there, and so do many hooks.
pub(crate) async fn capture_both(
    program: &str,
    args: &[&str],
    dir: &Path,
) -> Result<String, String> {
    let env = account::env_for_call(program, args, dir).await;
    capture_with_env(program, args, dir, env, true).await
}

async fn capture_with_env(
    program: &str,
    args: &[&str],
    dir: &Path,
    env: Vec<(String, String)>,
    both: bool,
) -> Result<String, String> {
    let mut cmd = Command::new(program);
    cmd.args(args)
        .current_dir(dir)
        // Tools installed while the app runs (winget) are not on its PATH yet.
        .env("PATH", crate::selfbuild::preflight::augmented_path())
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .kill_on_drop(true);
    cmd.envs(env);
    #[cfg(windows)]
    cmd.creation_flags(0x0800_0000); // CREATE_NO_WINDOW
    let out = cmd
        .output()
        .await
        .map_err(|e| format!("could not run {program}: {e}"))?;
    let stdout = String::from_utf8_lossy(&out.stdout).into_owned();
    if out.status.success() {
        Ok(stdout)
    } else {
        let stderr = String::from_utf8_lossy(&out.stderr);
        Err(failure_message(program, out.status, &stdout, &stderr, both))
    }
}

fn failure_message(
    program: &str,
    status: ExitStatus,
    stdout: &str,
    stderr: &str,
    both: bool,
) -> String {
    let (stdout, stderr) = (stdout.trim(), stderr.trim());
    let msg = match (stdout.is_empty(), stderr.is_empty()) {
        (false, false) if both => format!("{stdout}\n{stderr}"),
        (_, false) => stderr.to_string(),
        _ => stdout.to_string(),
    };
    if msg.is_empty() {
        format!("{program} exited with {status}")
    } else {
        msg
    }
}

/// Run `git args…` in `dir` with a throwaway identity, panicking on failure. For test fixtures.
#[cfg(test)]
pub(crate) async fn sh(dir: &Path, args: &[&str]) {
    let mut a = vec!["-c", "user.name=t", "-c", "user.email=t@t"];
    a.extend_from_slice(args);
    capture("git", &a, dir).await.unwrap();
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn failure_message_keeps_stdout_only_when_asked_or_alone() {
        let status = ExitStatus::default();
        let message = |out, err, both| failure_message("git", status, out, err, both);
        assert_eq!(message("out\n", "err\n", false), "err");
        assert_eq!(message("out\n", "err\n", true), "out\nerr");
        assert_eq!(message("out\n", " ", false), "out");
        assert_eq!(message("out\n", "", true), "out");
        assert_eq!(message("", "err", true), "err");
        assert!(message("", "", true).starts_with("git exited with "));
    }
}
