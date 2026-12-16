//! The channel the orchestrator session uses to drive the running app: a loopback socket that
//! answers only to the key issued to that session (see `adr/0034`). One JSON line each way.

use std::io::{BufRead as _, BufReader, Read as _, Write as _};
use std::net::{TcpListener, TcpStream};
use std::sync::mpsc;
use std::time::Duration;

use futures_channel::mpsc::{UnboundedReceiver, UnboundedSender, unbounded};
use serde::{Deserialize, Serialize};

pub const ADDR_ENV: &str = "AGENTORY_CONTROL";
pub const KEY_ENV: &str = "AGENTORY_CONTROL_KEY";

/// How long a confirmation waits for the user. Below `CLIENT_TIMEOUT`, so an action is never run
/// after the caller gave up, and below the 2 minute default of Claude Code's shell tool.
pub const CONFIRM_TIMEOUT: Duration = Duration::from_secs(90);
const CLIENT_TIMEOUT: Duration = Duration::from_secs(115);
const SERVER_TIMEOUT: Duration = Duration::from_secs(600);
const READ_TIMEOUT: Duration = Duration::from_secs(5);
const MAX_REQUEST: u64 = 64 * 1024;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Op {
    Run,
    /// A risky command of another area: the app asks the user, the CLI then runs it.
    Authorize,
}

#[derive(Serialize, Deserialize)]
struct Wire {
    key: String,
    op: Op,
    argv: Vec<String>,
}

pub type Response = Result<String, String>;

pub struct Reply(mpsc::Sender<Response>);

impl Reply {
    pub fn send(self, response: Response) {
        let _ = self.0.send(response);
    }
}

pub struct Request {
    pub op: Op,
    pub argv: Vec<String>,
    pub reply: Reply,
}

#[derive(Clone)]
pub struct Endpoint {
    pub addr: String,
    pub key: String,
}

fn new_key() -> std::io::Result<String> {
    let mut bytes = [0u8; 32];
    getrandom::fill(&mut bytes).map_err(|e| std::io::Error::other(e.to_string()))?;
    Ok(bytes.iter().map(|b| format!("{b:02x}")).collect())
}

pub fn serve() -> std::io::Result<(Endpoint, UnboundedReceiver<Request>)> {
    let listener = TcpListener::bind(("127.0.0.1", 0))?;
    let endpoint = Endpoint {
        addr: listener.local_addr()?.to_string(),
        key: new_key()?,
    };
    let (tx, rx) = unbounded();
    let key = endpoint.key.clone();
    std::thread::Builder::new()
        .name("agentory-control".into())
        .spawn(move || {
            for stream in listener.incoming().flatten() {
                let (key, tx) = (key.clone(), tx.clone());
                std::thread::spawn(move || {
                    if let Err(e) = connection(stream, &key, &tx) {
                        tracing::warn!("control request failed: {e}");
                    }
                });
            }
        })?;
    Ok((endpoint, rx))
}

fn connection(
    mut stream: TcpStream,
    key: &str,
    requests: &UnboundedSender<Request>,
) -> std::io::Result<()> {
    stream.set_read_timeout(Some(READ_TIMEOUT))?;
    let mut line = String::new();
    BufReader::new((&stream).take(MAX_REQUEST)).read_line(&mut line)?;
    let response = match serde_json::from_str::<Wire>(&line) {
        Ok(wire) if wire.key == key => {
            let (tx, rx) = mpsc::channel();
            let _ = requests.unbounded_send(Request {
                op: wire.op,
                argv: wire.argv,
                reply: Reply(tx),
            });
            rx.recv_timeout(SERVER_TIMEOUT)
                .unwrap_or_else(|_| Err("the app did not answer".into()))
        }
        _ => Err("refused: not the orchestrator's key".into()),
    };
    stream.write_all(serde_json::to_string(&response)?.as_bytes())
}

pub fn from_env() -> Option<Endpoint> {
    let var = |name| std::env::var(name).ok().filter(|v| !v.is_empty());
    Some(Endpoint {
        addr: var(ADDR_ENV)?,
        key: var(KEY_ENV)?,
    })
}

pub fn call(endpoint: &Endpoint, op: Op, argv: &[String]) -> std::io::Result<Response> {
    let mut stream = TcpStream::connect(&endpoint.addr)?;
    stream.set_read_timeout(Some(CLIENT_TIMEOUT))?;
    let mut line = serde_json::to_string(&Wire {
        key: endpoint.key.clone(),
        op,
        argv: argv.to_vec(),
    })?;
    line.push('\n');
    stream.write_all(line.as_bytes())?;
    let mut answer = String::new();
    stream.read_to_string(&mut answer)?;
    Ok(serde_json::from_str(&answer)?)
}

#[cfg(test)]
mod tests {
    use super::*;
    use futures_util::StreamExt as _;

    #[test]
    fn only_the_key_holder_reaches_the_app() {
        let (endpoint, mut requests) = serve().unwrap();
        let wrong = Endpoint {
            key: "nope".into(),
            ..endpoint.clone()
        };
        let refused = call(&wrong, Op::Run, &["state".into()]).unwrap();
        assert!(refused.is_err());

        let app = std::thread::spawn(move || {
            let request = futures_executor_next(&mut requests);
            assert_eq!(request.op, Op::Run);
            assert_eq!(request.argv, ["state"]);
            request.reply.send(Ok("done".into()));
        });
        let answer = call(&endpoint, Op::Run, &["state".into()]).unwrap();
        app.join().unwrap();
        assert_eq!(answer, Ok("done".into()));
        assert_eq!(endpoint.key.len(), 64);
    }

    fn futures_executor_next(rx: &mut UnboundedReceiver<Request>) -> Request {
        tokio::runtime::Builder::new_current_thread()
            .build()
            .unwrap()
            .block_on(rx.next())
            .unwrap()
    }
}
