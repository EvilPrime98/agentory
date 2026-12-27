use serde_json::Value;

use crate::model::{Folder, normalize_folder};
use crate::shortcuts;
use crate::state::prefs::{BARE_EFFORTS, MAX_FONT, MIN_FONT, Map, Prefs, to_map};

#[derive(Debug)]
pub enum Kind {
    Bool,
    Float {
        min: f32,
        max: f32,
    },
    Text,
    /// A key combo such as `ctrl-alt-m`; see `crate::shortcuts`.
    Shortcut,
    Choice(&'static [&'static str]),
    Folder(Folder),
}

#[derive(Debug)]
pub struct Setting {
    pub key: &'static str,
    pub field: &'static str,
    pub kind: Kind,
    pub description: &'static str,
}

pub const SETTINGS: &[Setting] = &[
    Setting {
        key: "theme",
        field: "theme",
        kind: Kind::Choice(&["system", "light", "dark"]),
        description: "Light or dark palette. system follows the OS appearance.",
    },
    Setting {
        key: "language",
        field: "language",
        kind: Kind::Choice(&["system", "english", "spanish"]),
        description: "Interface language. system follows the OS locale.",
    },
    Setting {
        key: "claude-command",
        field: "claudeCommand",
        kind: Kind::Text,
        description: "Program started in each agent session. Empty means `claude` from PATH.",
    },
    Setting {
        key: "bare-system-prompt",
        field: "bareSystemPrompt",
        kind: Kind::Text,
        description: "System prompt of bare sessions, replacing Claude Code's. May be empty.",
    },
    Setting {
        key: "bare-model",
        field: "bareModel",
        kind: Kind::Text,
        description: "Model of bare sessions (--model). Empty leaves the CLI's default.",
    },
    Setting {
        key: "bare-effort",
        field: "bareEffort",
        kind: Kind::Choice(&BARE_EFFORTS),
        description: "Effort of bare sessions (--effort). Empty leaves the CLI's default.",
    },
    Setting {
        key: "ask-worktree",
        field: "askWorktree",
        kind: Kind::Bool,
        description: "Offer a git worktree when starting a session in a git project.",
    },
    Setting {
        key: "show-stashes",
        field: "showStashes",
        kind: Kind::Bool,
        description: "Show the stash box and stash list on the Git page.",
    },
    Setting {
        key: "send-doc-prompt",
        field: "sendDocPrompt",
        kind: Kind::Bool,
        description: "Submit the prompt, not just type it, when running a doc from the Docs page.",
    },
    Setting {
        key: "doc-prompt",
        field: "docPrompt",
        kind: Kind::Text,
        description: "Prompt for running a doc from the Docs page. {doc} is the doc path relative to the project. Empty restores the default.",
    },
    Setting {
        key: "docs-dir",
        field: "docsDir",
        kind: Kind::Folder(Folder::Docs),
        description: "Docs folder, relative to the project root. Empty restores the default.",
    },
    Setting {
        key: "issues-dir",
        field: "issuesDir",
        kind: Kind::Folder(Folder::Issues),
        description: "Local issues folder (used without a GitHub remote), relative to the project root. Empty restores the default.",
    },
    Setting {
        key: "voice-orchestrator",
        field: "voiceOrchestrator",
        kind: Kind::Bool,
        description: "Docked panel with a Claude session that drives the app by voice. Needs voice dictation to listen.",
    },
    Setting {
        key: "orchestrator-model",
        field: "orchestratorModel",
        kind: Kind::Text,
        description: "Model of the voice orchestrator session (--model). Applies when it next starts.",
    },
    Setting {
        key: "notifications",
        field: "notifications",
        kind: Kind::Bool,
        description: "Toast when a session needs input or finishes.",
    },
    Setting {
        key: "chimes",
        field: "chimes",
        kind: Kind::Bool,
        description: "Play a sound when a session finishes, needs input or fails. Sounds and volume come from ~/.donechime.json.",
    },
    Setting {
        key: "ai-summaries",
        field: "aiSummaries",
        kind: Kind::Bool,
        description: "Summarise sessions waiting on you with a small Claude model. Costs usage and sends the end of the conversation to a model again.",
    },
    Setting {
        key: "fullscreen-agents",
        field: "fullscreenAgents",
        kind: Kind::Bool,
        description: "Launch agent sessions in Claude Code's fullscreen renderer.",
    },
    Setting {
        key: "terminal-font-size",
        field: "terminalFontSize",
        kind: Kind::Float {
            min: MIN_FONT,
            max: MAX_FONT,
        },
        description: "Terminal font size in points.",
    },
    Setting {
        key: "shortcut-capture-idea",
        field: "shortcutCaptureIdea",
        kind: Kind::Shortcut,
        description: "Park an idea for later.",
    },
    Setting {
        key: "shortcut-toggle-fullscreen",
        field: "shortcutToggleFullscreen",
        kind: Kind::Shortcut,
        description: "Toggle window fullscreen.",
    },
    Setting {
        key: "shortcut-toggle-sidebar",
        field: "shortcutToggleSidebar",
        kind: Kind::Shortcut,
        description: "Show or hide the sidebar.",
    },
    Setting {
        key: "shortcut-open-skills",
        field: "shortcutOpenSkills",
        kind: Kind::Shortcut,
        description: "Open the Skills page of the selected project.",
    },
    Setting {
        key: "shortcut-open-terminal",
        field: "shortcutOpenTerminal",
        kind: Kind::Shortcut,
        description: "Open a terminal in the selected project.",
    },
    Setting {
        key: "shortcut-toggle-microphone",
        field: "shortcutToggleMicrophone",
        kind: Kind::Shortcut,
        description: "Start or stop dictation in the active session (Sessions page only).",
    },
    Setting {
        key: "shortcut-new-session",
        field: "shortcutNewSession",
        kind: Kind::Shortcut,
        description: "Start an agent session in the project on screen, else the selected one.",
    },
    Setting {
        key: "shortcut-next-session",
        field: "shortcutNextSession",
        kind: Kind::Shortcut,
        description: "Switch to the next session.",
    },
    Setting {
        key: "shortcut-prev-session",
        field: "shortcutPrevSession",
        kind: Kind::Shortcut,
        description: "Switch to the previous session.",
    },
    Setting {
        key: "shortcut-orchestrator",
        field: "shortcutOrchestrator",
        kind: Kind::Shortcut,
        description: "Turn the voice orchestrator's microphone on or off.",
    },
];

#[derive(Debug, PartialEq)]
pub struct SettingError {
    pub code: &'static str,
    pub message: String,
    pub allowed: Vec<String>,
}

pub fn find(key: &str) -> Result<&'static Setting, SettingError> {
    SETTINGS
        .iter()
        .find(|s| s.key == key)
        .ok_or_else(|| SettingError {
            code: "unknown_key",
            message: format!("unknown setting `{key}`"),
            allowed: SETTINGS.iter().map(|s| s.key.to_string()).collect(),
        })
}

impl Kind {
    pub fn name(&self) -> &'static str {
        match self {
            Kind::Bool => "bool",
            Kind::Float { .. } => "number",
            Kind::Text => "string",
            Kind::Shortcut => "shortcut",
            Kind::Choice(_) => "choice",
            Kind::Folder(_) => "folder",
        }
    }
}

impl Setting {
    pub fn allowed(&self) -> Vec<String> {
        match &self.kind {
            Kind::Bool => vec!["true".into(), "false".into()],
            Kind::Float { min, max } => vec![format!("{min}..={max}")],
            Kind::Text | Kind::Shortcut | Kind::Folder(_) => Vec::new(),
            Kind::Choice(c) => c.iter().map(|s| s.to_string()).collect(),
        }
    }

    pub fn default_value(&self) -> Value {
        to_map(&Prefs::default())
            .remove(self.field)
            .unwrap_or(Value::Null)
    }

    pub fn value_in(&self, file: &Map) -> Value {
        let stored = file.get(self.field).cloned();
        match self.kind {
            Kind::Folder(_) => stored
                .and_then(|v| v.as_str().and_then(normalize_folder))
                .map(Value::String),
            _ => stored,
        }
        .unwrap_or_else(|| self.default_value())
    }

    /// `parse` plus the checks that need the other stored settings (shortcut duplicates).
    pub fn parse_in(&self, raw: &str, file: &Map) -> Result<Value, SettingError> {
        let value = self.parse(raw)?;
        if let (Kind::Shortcut, Value::String(combo)) = (&self.kind, &value) {
            shortcuts::validate(self.key, combo, |a| {
                file.get(a.field)
                    .and_then(Value::as_str)
                    .and_then(|v| shortcuts::normalize(v).ok())
                    .unwrap_or_else(|| a.default.to_string())
            })
            .map_err(|e| SettingError {
                code: "invalid_value",
                message: e.to_string(),
                allowed: Vec::new(),
            })?;
        }
        Ok(value)
    }

    pub fn parse(&self, raw: &str) -> Result<Value, SettingError> {
        let invalid = |what: &str| SettingError {
            code: "invalid_value",
            message: format!("`{raw}` is not valid for `{}`: {what}", self.key),
            allowed: self.allowed(),
        };
        let invalid_with = |message: String| SettingError {
            code: "invalid_value",
            message,
            allowed: Vec::new(),
        };
        match &self.kind {
            Kind::Bool => match raw {
                "true" => Ok(Value::Bool(true)),
                "false" => Ok(Value::Bool(false)),
                _ => Err(invalid("expected true or false")),
            },
            Kind::Float { min, max } => {
                let n: f32 = raw
                    .trim()
                    .parse()
                    .map_err(|_| invalid("expected a number"))?;
                if !n.is_finite() || n < *min || n > *max {
                    return Err(invalid(&format!("out of range {min}..={max}")));
                }
                serde_json::Number::from_f64(f64::from(n))
                    .map(Value::Number)
                    .ok_or_else(|| invalid("expected a number"))
            }
            Kind::Text => Ok(Value::String(raw.to_string())),
            Kind::Shortcut => shortcuts::normalize(raw)
                .map(Value::String)
                .map_err(|e| invalid_with(e.to_string())),
            Kind::Choice(c) => c
                .contains(&raw)
                .then(|| Value::String(raw.to_string()))
                .ok_or_else(|| invalid("not one of the allowed values")),
            Kind::Folder(_) if raw.trim().is_empty() => Ok(self.default_value()),
            Kind::Folder(_) => normalize_folder(raw).map(Value::String).ok_or_else(|| {
                invalid(
                    "expected a folder inside the project, as a relative path without `..` that is not the project root",
                )
            }),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn setting(key: &str) -> &'static Setting {
        find(key).unwrap()
    }

    #[test]
    fn rejects_out_of_range_and_unknown_values() {
        assert!(setting("terminal-font-size").parse("8").is_err());
        assert!(setting("terminal-font-size").parse("29").is_err());
        assert!(setting("terminal-font-size").parse("abc").is_err());
        assert!(setting("terminal-font-size").parse("14").is_ok());
        let e = setting("theme").parse("blue").unwrap_err();
        assert_eq!(e.code, "invalid_value");
        assert_eq!(e.allowed, ["system", "light", "dark"]);
        assert!(setting("notifications").parse("yes").is_err());
        assert_eq!(find("last-shell").unwrap_err().code, "unknown_key");
    }

    #[test]
    fn every_setting_maps_to_a_prefs_field_and_every_choice_deserializes() {
        let defaults = to_map(&Prefs::default());
        for s in SETTINGS {
            assert!(defaults.contains_key(s.field), "{} missing in Prefs", s.key);
            assert_eq!(
                s.key.replace('-', "").to_lowercase(),
                s.field.to_lowercase()
            );
            if let Kind::Choice(choices) = &s.kind {
                for c in *choices {
                    let mut m = Map::new();
                    m.insert(s.field.into(), Value::String(c.to_string()));
                    serde_json::from_value::<Prefs>(Value::Object(m))
                        .unwrap_or_else(|e| panic!("{} = {c}: {e}", s.key));
                }
            }
        }
    }

    #[test]
    fn every_shortcut_action_is_a_setting() {
        for a in &crate::shortcuts::ACTIONS {
            let s = setting(a.key);
            assert_eq!(s.field, a.field);
            assert_eq!(s.default_value(), a.default);
        }
    }

    #[test]
    fn shortcut_set_rejects_duplicates_and_bare_keys() {
        let mut file = Map::new();
        let s = setting("shortcut-open-skills");
        assert!(s.parse_in("ctrl-alt-m", &file).is_err());
        assert!(s.parse_in("x", &file).is_err());
        assert_eq!(s.parse_in("alt-ctrl-k", &file).unwrap(), "ctrl-alt-k");
        file.insert("shortcutToggleMicrophone".into(), "ctrl-alt-k".into());
        assert!(s.parse_in("ctrl-alt-k", &file).is_err());
        assert!(s.parse_in("ctrl-alt-m", &file).is_ok());
    }

    #[test]
    fn app_state_fields_are_not_exposed() {
        for hidden in [
            "selfBuildEnabled",
            "sidebarCollapsed",
            "hiddenSidebarPages",
            "lastShell",
        ] {
            assert!(SETTINGS.iter().all(|s| s.field != hidden));
        }
    }
}
