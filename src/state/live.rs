//! What a running agent session is doing right now, as its hooks report it. It belongs to the
//! session, so it outlives the chat view and `/clear`.

use std::time::SystemTime;

use serde_json::Value;

use crate::platform::hooks::{Decision, Reply};

const GONE_POLLS: u8 = 2;

pub struct Request {
    pub id: u64,
    pub tool: String,
    pub input: Value,
    pub suggestions: Vec<Value>,
    asked_at: SystemTime,
    answers_mark: u64,
    reply: Reply,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Stream {
    pub message_id: String,
    pub text: String,
}

#[derive(Default)]
pub struct Live {
    pub requests: Vec<Request>,
    pub stream: Option<Stream>,
    pub context_window: Option<u64>,
    pub draft: String,
    next_id: u64,
    gone_polls: u8,
}

impl Live {
    pub fn push(
        &mut self,
        tool: String,
        input: Value,
        suggestions: Vec<Value>,
        answers_mark: u64,
        reply: Reply,
    ) {
        self.next_id += 1;
        self.gone_polls = 0;
        self.requests.push(Request {
            id: self.next_id,
            tool,
            input,
            suggestions,
            asked_at: SystemTime::now(),
            answers_mark,
            reply,
        });
    }

    pub fn answer(&mut self, id: u64, decision: Decision) -> bool {
        let Some(at) = self.requests.iter().position(|r| r.id == id) else {
            return false;
        };
        self.requests.remove(at).reply.send(decision);
        true
    }

    /// The tool ran or was refused, so its dialog was answered in the terminal.
    pub fn settle(&mut self, tool: &str, input: &Value) -> bool {
        let at = self
            .requests
            .iter()
            .position(|r| r.tool == tool && r.input == *input);
        at.is_some_and(|at| {
            self.requests.remove(at);
            true
        })
    }

    /// The turn ended (`at`), so nothing asked before it is still open.
    pub fn end_turn(&mut self, at: SystemTime) -> bool {
        let had = self.requests.len() + usize::from(self.stream.is_some());
        self.requests.retain(|r| r.asked_at > at);
        self.stream = None;
        had != self.requests.len()
    }

    pub fn poll_screen(&mut self, answers: u64, dialog_open: bool) -> bool {
        let answered = self
            .requests
            .first()
            .is_some_and(|r| answers != r.answers_mark);
        if !answered || dialog_open {
            self.gone_polls = 0;
            return false;
        }
        self.gone_polls += 1;
        if self.gone_polls < GONE_POLLS {
            return false;
        }
        self.requests.clear();
        true
    }

    pub fn write_stream(&mut self, message_id: String, delta: &str) {
        match &mut self.stream {
            Some(s) if s.message_id == message_id => s.text.push_str(delta),
            _ => {
                self.stream = Some(Stream {
                    message_id,
                    text: delta.to_string(),
                });
            }
        }
    }

    pub fn finish_stream(&mut self, message: &str) -> bool {
        let done = self
            .stream
            .as_ref()
            .is_some_and(|s| same_start(&s.text, message));
        if done {
            self.stream = None;
        }
        done
    }
}

fn same_start(streamed: &str, message: &str) -> bool {
    let start = |text: &str| -> String {
        text.chars()
            .filter(|c| !c.is_whitespace())
            .take(60)
            .collect()
    };
    let streamed = start(streamed);
    !streamed.is_empty() && start(message).starts_with(&streamed)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn stream_batches_join_until_the_message_is_written() {
        let mut live = Live::default();
        live.write_stream("a".into(), "One\n");
        live.write_stream("a".into(), "Two\n");
        assert_eq!(live.stream.as_ref().unwrap().text, "One\nTwo\n");
        assert!(!live.finish_stream("An earlier message"));
        assert!(live.finish_stream("One\nTwo\nThree"));
        assert!(live.stream.is_none());
    }

    #[test]
    fn a_card_leaves_only_after_an_answer_key_and_a_closed_dialog() {
        let mut live = Live::default();
        live.push("Bash".into(), Value::Null, Vec::new(), 1, Reply::detached());
        assert!(!live.poll_screen(1, false), "no key yet");
        assert!(!live.poll_screen(2, true), "dialog still open");
        assert!(!live.poll_screen(2, false), "one poll is not enough");
        assert!(live.poll_screen(2, false));
        assert!(live.requests.is_empty());
    }
}
