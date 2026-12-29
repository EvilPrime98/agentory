//! Session status via Claude Code hooks.
//!
//! Each session is started with `claude --settings <generated file>`. The file registers hooks
//! (`Notification`, `Stop`, `StopFailure`, `UserPromptSubmit`) that write the event name to
//! `<data dir>/Agentory/status/<session id>.status`; the app polls that file. No project or global
//! settings file is touched, and sessions started outside the app are unaffected.
//!
//! The file also registers `agentory status-line` as the status line, unless the user or the
//! project has their own. It saves the plan limits and context use Claude Code passes to it in
//! `<session id>.usage.json` (see `state::usage`).

use std::path::PathBuf;
use std::time::SystemTime;

use serde_json::json;

use crate::model::HookEvent;
use crate::platform::hooks;

pub fn status_dir() -> PathBuf {
    dirs::data_dir()
        .unwrap_or_else(std::env::temp_dir)
        .join("Agentory")
        .join("status")
}

fn status_file(session_id: &str) -> PathBuf {
    status_dir().join(format!("{session_id}.status"))
}

fn settings_file(session_id: &str) -> PathBuf {
    status_dir().join(format!("{session_id}.settings.json"))
}

/// Forward slashes work in both Git Bash and PowerShell, and need no JSON escaping.
fn shell_path(p: &std::path::Path) -> String {
    p.to_string_lossy().replace('\\', "/")
}

const BARE_HOOK: &str = "agentory bare-hook";
const CLEAR_HOOK: &str = "agentory clear-hook";
const STATUS_LINE: &str = "agentory status-line";

fn cleared_file(session_id: &str) -> PathBuf {
    status_dir().join(format!("{session_id}.claude"))
}

pub fn write_cleared(session_id: &str, claude_id: &str) -> std::io::Result<()> {
    std::fs::create_dir_all(status_dir())?;
    std::fs::write(cleared_file(session_id), claude_id)
}

pub fn take_cleared(session_id: &str) -> Option<String> {
    let path = cleared_file(session_id);
    let id = std::fs::read_to_string(&path).ok()?.trim().to_string();
    if id.is_empty() {
        return None;
    }
    let _ = std::fs::remove_file(path);
    Some(id)
}

fn usage_file(session_id: &str) -> PathBuf {
    status_dir().join(format!("{session_id}.usage.json"))
}

pub fn write_usage(session_id: &str, report: &serde_json::Value) -> std::io::Result<()> {
    std::fs::create_dir_all(status_dir())?;
    let path = usage_file(session_id);
    // Renamed into place, so the app never reads half a report.
    let tmp = path.with_extension("tmp");
    std::fs::write(&tmp, report.to_string())?;
    std::fs::rename(&tmp, &path).inspect_err(|_| {
        let _ = std::fs::remove_file(&tmp);
    })
}

pub fn read_usage(session_id: &str) -> Option<(Vec<u8>, SystemTime)> {
    let path = usage_file(session_id);
    let at = std::fs::metadata(&path).and_then(|m| m.modified()).ok()?;
    Some((std::fs::read(path).unwrap_or_default(), at))
}

fn system_prompt_file(session_id: &str) -> PathBuf {
    status_dir().join(format!("{session_id}.system.txt"))
}

/// The hook settings document for `session_id`.
pub fn settings_json(
    session_id: &str,
    bare: bool,
    status_line: bool,
    server: Option<&hooks::Target>,
) -> serde_json::Value {
    let target = shell_path(&status_file(session_id));
    let mut hooks: serde_json::Map<String, serde_json::Value> = HookEvent::ALL
        .into_iter()
        .map(|ev| {
            (
                ev.name().to_string(),
                json!([{ "hooks": [{
                    "type": "command",
                    "command": format!("echo {} > '{}'", ev.name(), target),
                }]}]),
            )
        })
        .collect();
    let mut on_clear = vec![json!({ "type": "command", "command": CLEAR_HOOK })];
    if bare {
        on_clear.push(json!({ "type": "command", "command": BARE_HOOK }));
    }
    hooks.insert(
        "SessionStart".to_string(),
        json!([{ "matcher": "clear", "hooks": on_clear }]),
    );
    if let Some(server) = server {
        let post = |timeout: u64| {
            json!([{ "hooks": [{
                "type": "http",
                "url": server.url,
                "headers": { "Authorization": format!("Bearer {}", server.key) },
                "timeout": timeout,
            }]}])
        };
        hooks.insert("PermissionRequest".into(), post(hooks::HOOK_TIMEOUT_SECS));
        hooks.insert("MessageDisplay".into(), post(DISPLAY_TIMEOUT_SECS));
    }
    let mut settings = json!({ "hooks": hooks });
    if status_line {
        settings["statusLine"] = json!({ "type": "command", "command": STATUS_LINE });
    }
    settings
}

/// Claude Code waits for this hook before it shows each batch of text.
const DISPLAY_TIMEOUT_SECS: u64 = 2;

/// Write the settings file for a session and return its path (for `--settings`).
pub fn write_settings(
    session_id: &str,
    bare: bool,
    status_line: bool,
    server: Option<&hooks::Target>,
) -> std::io::Result<PathBuf> {
    std::fs::create_dir_all(status_dir())?;
    let path = settings_file(session_id);
    let settings = settings_json(session_id, bare, status_line, server);
    std::fs::write(&path, serde_json::to_string_pretty(&settings)?)?;
    Ok(path)
}

pub fn write_system_prompt(session_id: &str, text: &str) -> std::io::Result<PathBuf> {
    std::fs::create_dir_all(status_dir())?;
    let path = system_prompt_file(session_id);
    std::fs::write(&path, text)?;
    Ok(path)
}

pub fn read_event(session_id: &str) -> Option<(HookEvent, SystemTime)> {
    let path = status_file(session_id);
    let at = std::fs::metadata(&path).and_then(|m| m.modified()).ok()?;
    let bytes = std::fs::read(path).ok()?;
    Some((parse_event(&bytes)?, at))
}

/// Windows PowerShell's `>` writes UTF-16: keep printable ASCII only.
fn parse_event(bytes: &[u8]) -> Option<HookEvent> {
    let text: String = bytes
        .iter()
        .filter(|b| b.is_ascii_alphabetic())
        .map(|&b| b as char)
        .collect();
    HookEvent::parse(&text)
}

/// Delete a session's files.
pub fn cleanup(session_id: &str) {
    let _ = std::fs::remove_file(status_file(session_id));
    let _ = std::fs::remove_file(settings_file(session_id));
    let _ = std::fs::remove_file(system_prompt_file(session_id));
    let _ = std::fs::remove_file(cleared_file(session_id));
    let _ = std::fs::remove_file(usage_file(session_id));
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_utf8_and_utf16_event_files() {
        assert_eq!(parse_event(b"Stop\r\n"), Some(HookEvent::Stop));
        let utf16: Vec<u8> = "\u{feff}Notification\r\n"
            .encode_utf16()
            .flat_map(|u| u.to_le_bytes())
            .collect();
        assert_eq!(parse_event(&utf16), Some(HookEvent::Notification));
        assert_eq!(parse_event(b""), None);
    }

    #[test]
    fn settings_register_every_status_hook() {
        let v = settings_json("abc", false, false, None);
        let on_clear = &v["hooks"]["SessionStart"][0];
        assert_eq!(on_clear["matcher"], "clear");
        assert_eq!(on_clear["hooks"].as_array().map(Vec::len), Some(1));
        assert_eq!(on_clear["hooks"][0]["command"], CLEAR_HOOK);
        for ev in HookEvent::ALL {
            let cmd = v["hooks"][ev.name()][0]["hooks"][0]["command"]
                .as_str()
                .unwrap();
            assert!(cmd.contains(ev.name()));
            assert!(cmd.contains("abc.status"));
            assert!(!cmd.contains('\\'));
        }
    }

    #[test]
    fn the_status_line_is_registered_only_when_asked() {
        assert!(settings_json("abc", false, false, None)["statusLine"].is_null());
        let v = settings_json("abc", false, true, None);
        assert_eq!(v["statusLine"]["type"], "command");
        assert_eq!(v["statusLine"]["command"], STATUS_LINE);
    }

    #[test]
    fn approval_hooks_need_a_server() {
        assert!(settings_json("abc", false, false, None)["hooks"]["PermissionRequest"].is_null());
        let server = hooks::Target {
            url: "http://127.0.0.1:1/hook".into(),
            key: "k".into(),
        };
        let v = settings_json("abc", false, false, Some(&server));
        for event in ["PermissionRequest", "MessageDisplay"] {
            let hook = &v["hooks"][event][0]["hooks"][0];
            assert_eq!(hook["type"], "http");
            assert_eq!(hook["headers"]["Authorization"], "Bearer k");
        }
    }

    #[test]
    fn bare_sessions_also_mark_the_transcript_started_by_clear() {
        let start = &settings_json("abc", true, false, None)["hooks"]["SessionStart"][0];
        assert_eq!(start["matcher"], "clear");
        assert_eq!(start["hooks"][1]["command"], BARE_HOOK);
    }
}
