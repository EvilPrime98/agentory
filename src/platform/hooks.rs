//! The loopback endpoint Claude Code's HTTP hooks post to (see `adr/0035`). A session's key only
//! lets it submit: every answer comes from the app.

use std::collections::HashMap;
use std::io::{BufRead as _, BufReader, Read as _, Write as _};
use std::net::{TcpListener, TcpStream};
use std::sync::{Arc, Mutex, mpsc};
use std::time::Duration;

use futures_channel::mpsc::{UnboundedReceiver, UnboundedSender, unbounded};
use serde_json::{Value, json};

pub const HOOK_TIMEOUT_SECS: u64 = 600;
/// Below the hook timeout, so Claude Code always gets a reply first.
const ANSWER_TIMEOUT: Duration = Duration::from_secs(HOOK_TIMEOUT_SECS - 10);
const READ_TIMEOUT: Duration = Duration::from_secs(10);
const MAX_HEADERS: u64 = 16 * 1024;
const MAX_BODY: usize = 16 * 1024 * 1024;

#[derive(Debug, Clone, PartialEq)]
pub struct Target {
    pub url: String,
    pub key: String,
}

#[derive(Debug, Clone, PartialEq)]
pub enum Decision {
    Allow {
        /// Replaces the whole tool input (question answers, the approved plan).
        input: Option<Value>,
        /// "Always allow": entries of `permission_suggestions`.
        permissions: Vec<Value>,
    },
    Deny {
        message: String,
    },
}

impl Decision {
    pub fn allow() -> Self {
        Self::Allow {
            input: None,
            permissions: Vec::new(),
        }
    }

    fn output(&self) -> Value {
        let decision = match self {
            Self::Allow { input, permissions } => {
                let mut d = json!({ "behavior": "allow" });
                if let Some(input) = input {
                    d["updatedInput"] = input.clone();
                }
                if !permissions.is_empty() {
                    d["updatedPermissions"] = Value::Array(permissions.clone());
                }
                d
            }
            Self::Deny { message } => json!({ "behavior": "deny", "message": message }),
        };
        json!({ "hookSpecificOutput": {
            "hookEventName": "PermissionRequest",
            "decision": decision,
        }})
    }
}

/// Dropping it, or never sending, answers with no decision.
pub struct Reply(mpsc::Sender<Decision>);

impl Reply {
    #[cfg(test)]
    pub fn detached() -> Self {
        Self(mpsc::channel().0)
    }

    pub fn send(self, decision: Decision) {
        let _ = self.0.send(decision);
    }
}

pub enum Event {
    Permission {
        session: String,
        tool: String,
        input: Value,
        suggestions: Vec<Value>,
        context_window: Option<u64>,
        reply: Reply,
    },
    /// A batch of lines of the assistant message being written.
    Display {
        session: String,
        message_id: String,
        delta: String,
        context_window: Option<u64>,
    },
}

type Keys = Arc<Mutex<HashMap<String, String>>>;

#[derive(Clone)]
pub struct Server {
    url: String,
    keys: Keys,
}

impl Server {
    pub fn register(&self, session: &str) -> std::io::Result<Target> {
        let mut bytes = [0u8; 32];
        getrandom::fill(&mut bytes).map_err(|e| std::io::Error::other(e.to_string()))?;
        let key: String = bytes.iter().map(|b| format!("{b:02x}")).collect();
        let mut keys = lock(&self.keys);
        keys.retain(|_, owner| owner != session);
        keys.insert(key.clone(), session.to_string());
        Ok(Target {
            url: self.url.clone(),
            key,
        })
    }

    pub fn unregister(&self, session: &str) {
        lock(&self.keys).retain(|_, owner| owner != session);
    }
}

fn lock(keys: &Keys) -> std::sync::MutexGuard<'_, HashMap<String, String>> {
    keys.lock().unwrap_or_else(|e| e.into_inner())
}

pub fn serve() -> std::io::Result<(Server, UnboundedReceiver<Event>)> {
    serve_with(ANSWER_TIMEOUT)
}

fn serve_with(timeout: Duration) -> std::io::Result<(Server, UnboundedReceiver<Event>)> {
    let listener = TcpListener::bind(("127.0.0.1", 0))?;
    let server = Server {
        url: format!("http://{}/hook", listener.local_addr()?),
        keys: Keys::default(),
    };
    let (tx, rx) = unbounded();
    let keys = server.keys.clone();
    std::thread::Builder::new()
        .name("agentory-hooks".into())
        .spawn(move || {
            for stream in listener.incoming().flatten() {
                let (keys, tx) = (keys.clone(), tx.clone());
                std::thread::spawn(move || {
                    if let Err(e) = connection(stream, &keys, &tx, timeout) {
                        tracing::warn!("hook request failed: {e}");
                    }
                });
            }
        })?;
    Ok((server, rx))
}

struct Request {
    key: String,
    body: Vec<u8>,
}

fn read_request(stream: &TcpStream) -> std::io::Result<Request> {
    let mut reader = BufReader::new(stream);
    let mut head = (&mut reader).take(MAX_HEADERS);
    let (mut key, mut length) = (String::new(), 0usize);
    let mut line = String::new();
    loop {
        line.clear();
        if head.read_line(&mut line)? == 0 {
            return Err(std::io::Error::other("incomplete request"));
        }
        let header = line.trim_end();
        if header.is_empty() {
            break;
        }
        if let Some((name, value)) = header.split_once(':') {
            let value = value.trim();
            if name.eq_ignore_ascii_case("authorization") {
                key = value.strip_prefix("Bearer ").unwrap_or_default().into();
            } else if name.eq_ignore_ascii_case("content-length") {
                length = value.parse().map_err(std::io::Error::other)?;
            }
        }
    }
    if length > MAX_BODY {
        return Err(std::io::Error::other("request too large"));
    }
    let mut body = vec![0; length];
    reader.read_exact(&mut body)?;
    Ok(Request { key, body })
}

fn respond(mut stream: &TcpStream, status: &str, body: &str) -> std::io::Result<()> {
    write!(
        stream,
        "HTTP/1.1 {status}\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
        body.len()
    )
}

fn connection(
    stream: TcpStream,
    keys: &Keys,
    events: &UnboundedSender<Event>,
    timeout: Duration,
) -> std::io::Result<()> {
    stream.set_read_timeout(Some(READ_TIMEOUT))?;
    let request = read_request(&stream)?;
    let Some(session) = lock(keys).get(&request.key).cloned() else {
        return respond(&stream, "403 Forbidden", "{}");
    };
    let input: Value = serde_json::from_slice(&request.body)?;
    let context_window = input["context_window"]["context_window_size"].as_u64();
    // Subagents write their own messages; they are not part of the conversation shown.
    let subagent = input.get("agent_id").is_some();
    let text = |key: &str| input[key].as_str().unwrap_or_default().to_string();
    let mut output = json!({});
    match input["hook_event_name"].as_str() {
        Some("PermissionRequest") => {
            let (tx, rx) = mpsc::channel();
            let _ = events.unbounded_send(Event::Permission {
                session,
                tool: text("tool_name"),
                input: input["tool_input"].clone(),
                suggestions: input["permission_suggestions"]
                    .as_array()
                    .cloned()
                    .unwrap_or_default(),
                context_window,
                reply: Reply(tx),
            });
            if let Ok(decision) = rx.recv_timeout(timeout) {
                output = decision.output();
            }
        }
        Some("MessageDisplay") if !subagent => {
            let _ = events.unbounded_send(Event::Display {
                session,
                message_id: text("message_id"),
                delta: text("delta"),
                context_window,
            });
        }
        _ => {}
    }
    respond(&stream, "200 OK", &output.to_string())
}

#[cfg(test)]
mod tests {
    use super::*;
    use futures_util::StreamExt as _;

    fn post(target: &Target, key: &str, body: &str) -> (String, Value) {
        let addr = target.url.trim_start_matches("http://");
        let addr = addr.trim_end_matches("/hook");
        let mut stream = TcpStream::connect(addr).unwrap();
        write!(
            stream,
            "POST /hook HTTP/1.1\r\nHost: x\r\nauthorization: Bearer {key}\r\nContent-Length: {}\r\n\r\n{body}",
            body.len()
        )
        .unwrap();
        let mut answer = String::new();
        stream.read_to_string(&mut answer).unwrap();
        let (head, body) = answer.split_once("\r\n\r\n").unwrap();
        (
            head.lines().next().unwrap().to_string(),
            serde_json::from_str(body).unwrap(),
        )
    }

    fn next(rx: &mut UnboundedReceiver<Event>) -> Event {
        tokio::runtime::Builder::new_current_thread()
            .build()
            .unwrap()
            .block_on(rx.next())
            .unwrap()
    }

    const ASK: &str = r#"{"hook_event_name":"PermissionRequest","tool_name":"Bash","tool_input":{"command":"ls"}}"#;

    #[test]
    fn the_app_answers_a_permission_request() {
        let (server, mut events) = serve().unwrap();
        let target = server.register("s1").unwrap();
        let app = std::thread::spawn(move || {
            let Event::Permission {
                session,
                tool,
                reply,
                ..
            } = next(&mut events)
            else {
                panic!("not a permission request");
            };
            assert_eq!((session.as_str(), tool.as_str()), ("s1", "Bash"));
            reply.send(Decision::Deny {
                message: "no".into(),
            });
        });
        let (status, body) = post(&target, &target.key, ASK);
        app.join().unwrap();
        assert!(status.contains("200"));
        let decision = &body["hookSpecificOutput"]["decision"];
        assert_eq!(decision["behavior"], "deny");
        assert_eq!(decision["message"], "no");
    }

    #[test]
    fn a_wrong_or_revoked_key_never_reaches_the_app() {
        let (server, mut events) = serve().unwrap();
        let target = server.register("s1").unwrap();
        assert!(post(&target, "nope", ASK).0.contains("403"));
        server.unregister("s1");
        assert!(post(&target, &target.key, ASK).0.contains("403"));
        assert!(events.try_recv().is_err());
    }

    #[test]
    fn no_answer_means_no_decision() {
        let (server, events) = serve_with(Duration::from_millis(50)).unwrap();
        let target = server.register("s1").unwrap();
        assert_eq!(post(&target, &target.key, ASK).1, json!({}));
        drop(events);
        assert_eq!(post(&target, &target.key, ASK).1, json!({}));
    }

    #[test]
    fn allow_carries_the_input_and_rules() {
        let out = Decision::Allow {
            input: Some(json!({ "a": 1 })),
            permissions: vec![json!({ "type": "setMode" })],
        }
        .output();
        let decision = &out["hookSpecificOutput"]["decision"];
        assert_eq!(decision["updatedInput"]["a"], 1);
        assert_eq!(decision["updatedPermissions"][0]["type"], "setMode");
        let plain = Decision::allow().output();
        assert_eq!(
            plain["hookSpecificOutput"]["decision"],
            json!({ "behavior": "allow" })
        );
    }
}
