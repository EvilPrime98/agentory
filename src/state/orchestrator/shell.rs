//! What the orchestrator may type into a shell terminal, and how it tells a command has finished.

use std::time::{Duration, Instant};

/// Long enough for real commands, short enough to read whole in the confirmation.
const MAX_LINE: usize = 400;
/// The names `terminal key` takes, with the keystroke each one stands for.
pub const KEYS: [(&str, &str); 9] = [
    ("enter", "enter"),
    ("esc", "escape"),
    ("tab", "tab"),
    ("up", "up"),
    ("down", "down"),
    ("left", "left"),
    ("right", "right"),
    ("ctrl-c", "ctrl-c"),
    ("ctrl-d", "ctrl-d"),
];
/// The one key that only stops things, so it needs no yes.
pub const INTERRUPT: &str = "ctrl-c";

const SETTLED: Duration = Duration::from_secs(1);
/// How long an unchanged screen is waited on before assuming nothing was going to be drawn.
const UNANSWERED: Duration = Duration::from_secs(3);
const SILENT: Duration = Duration::from_secs(8);

/// A single line with no control characters: one yes must not run a second, unseen command.
pub fn clean_line(text: &str) -> Result<&str, String> {
    let text = text.trim();
    if text.is_empty() {
        return Err("the text is empty".into());
    }
    if text.chars().any(char::is_control) {
        return Err("only a single line without control characters can be typed".into());
    }
    if text.chars().count() > MAX_LINE {
        return Err(format!("the text is longer than {MAX_LINE} characters"));
    }
    Ok(text)
}

/// Whether the text left of the cursor is a bare shell prompt, with nothing typed after it.
pub fn at_prompt(cursor_line: &str) -> bool {
    cursor_line
        .trim_end()
        .ends_with(['>', '$', '#', '%', '❯', '➜', 'λ'])
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Outcome {
    /// The shell is back at its prompt.
    Finished,
    /// Nothing is drawn or running, yet there is no prompt: most likely a question.
    Quiet,
    Running,
}

impl Outcome {
    pub fn name(self) -> &'static str {
        match self {
            Self::Finished => "finished",
            Self::Quiet => "waiting_or_silent",
            Self::Running => "running",
        }
    }
}

pub struct Watch {
    started: Instant,
    deadline: Instant,
    screen: String,
    changed_at: Option<Instant>,
}

impl Watch {
    pub fn new(screen: String, now: Instant, deadline: Instant) -> Self {
        Self {
            started: now,
            deadline,
            screen,
            changed_at: None,
        }
    }

    /// `busy` scans the process table, so it is asked only when the screen looks done.
    pub fn observe(
        &mut self,
        now: Instant,
        screen: String,
        cursor_line: &str,
        busy: impl FnOnce() -> bool,
    ) -> Option<Outcome> {
        if screen != self.screen {
            self.screen = screen;
            self.changed_at = Some(now);
        }
        let quiet = now - self.changed_at.unwrap_or(self.started);
        let answered = self.changed_at.is_some() || now - self.started >= UNANSWERED;
        let prompt = at_prompt(cursor_line);
        let looks_done = (prompt && answered && quiet >= SETTLED) || quiet >= SILENT;
        if looks_done && !busy() {
            return Some(if prompt {
                Outcome::Finished
            } else {
                Outcome::Quiet
            });
        }
        (now >= self.deadline).then_some(Outcome::Running)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_one_plain_line_is_typed() {
        assert_eq!(clean_line("  git status "), Ok("git status"));
        for bad in [
            "",
            "  ",
            "a\nb",
            "a\rb",
            "a\x1b[A",
            "a\tb",
            &"x".repeat(401),
        ] {
            assert!(clean_line(bad).is_err(), "{bad:?}");
        }
    }

    #[test]
    fn bare_prompts_are_recognised() {
        for prompt in ["PS C:\\x> ", "C:\\x>", "$ ", "root# ", "~ ❯ "] {
            assert!(at_prompt(prompt), "{prompt}");
        }
        for other in ["", "PS C:\\x> rm -r", "Continue? [y/N] ", "Password: "] {
            assert!(!at_prompt(other), "{other}");
        }
    }

    fn watch(start: Instant) -> Watch {
        Watch::new("$ ".into(), start, start + Duration::from_secs(60))
    }

    #[test]
    fn a_command_finishes_back_at_a_quiet_prompt() {
        let start = Instant::now();
        let at = |secs| start + Duration::from_secs(secs);
        let mut w = watch(start);
        // Not echoed yet: the old prompt must not count.
        assert_eq!(w.observe(at(2), "$ ".into(), "$ ", || false), None);
        assert_eq!(w.observe(at(2), "$ ls\n$ ".into(), "$ ", || false), None);
        assert_eq!(
            w.observe(at(3), "$ ls\n$ ".into(), "$ ", || false),
            Some(Outcome::Finished)
        );
    }

    #[test]
    fn a_question_is_quiet_and_a_busy_shell_runs_until_the_deadline() {
        let start = Instant::now();
        let at = |secs| start + Duration::from_secs(secs);
        let ask = |w: &mut Watch, secs, busy| {
            w.observe(at(secs), "Sure? ".into(), "Sure? ", move || busy)
        };
        let mut w = watch(start);
        assert_eq!(ask(&mut w, 1, false), None);
        assert_eq!(ask(&mut w, 9, false), Some(Outcome::Quiet));
        let mut w = watch(start);
        assert_eq!(ask(&mut w, 1, true), None);
        assert_eq!(ask(&mut w, 30, true), None);
        assert_eq!(ask(&mut w, 60, true), Some(Outcome::Running));
    }
}
