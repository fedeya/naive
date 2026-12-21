//! One local Codex App Server over newline-delimited JSON. No process starts
//! until the client requests saved history or submits its first prompt.
mod protocol;
mod title;
pub use title::generate_title;

use std::{collections::BTreeMap, io, process::Stdio, time::Duration};

use naive_core::{Action, AgentEvent};
use protocol::{Output, Protocol};
use serde_json::{Value, json};
use tokio::{
    io::{AsyncBufReadExt, AsyncWriteExt, BufReader},
    process::{ChildStdin, ChildStdout, Command},
    sync::mpsc::{Receiver, Sender},
    time::{Instant, sleep_until, timeout},
};

const RPC_TIMEOUT: Duration = Duration::from_secs(60);

pub async fn run(mut actions: Receiver<Action>, events: Sender<AgentEvent>) -> io::Result<()> {
    let Some(first) = actions.recv().await else {
        return Ok(());
    };
    let mut child = Command::new("codex")
        .args(["app-server", "--stdio"])
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .kill_on_drop(true)
        .spawn()
        .map_err(|e| io::Error::new(e.kind(), format!("codex app-server · {e}")))?;
    let stdin = child.stdin.take().expect("piped stdin");
    let stdout = child.stdout.take().expect("piped stdout");
    let result = communicate(stdin, stdout, first, actions, &events).await;
    // EOF lets App Server shut down naturally. Also reap it if it stops responding.
    if timeout(Duration::from_secs(1), child.wait()).await.is_err() {
        let _ = child.kill().await;
    }
    result
}

async fn communicate(
    mut stdin: ChildStdin,
    stdout: ChildStdout,
    first: Action,
    mut actions: Receiver<Action>,
    events: &Sender<AgentEvent>,
) -> io::Result<()> {
    let mut lines = BufReader::new(stdout).lines();
    let mut protocol = Protocol::default();
    let mut first = Some(first);
    let mut pending = BTreeMap::new();
    let mut output = vec![Output::Send(json!({
        "id":0, "method":"initialize",
        "params":{"clientInfo":{"name":"naive","title":"Naive","version":env!("CARGO_PKG_VERSION")}}
    }))];
    loop {
        for item in output {
            match item {
                Output::Event(event) => {
                    if events.send(event).await.is_err() {
                        return Ok(());
                    }
                }
                Output::Send(message) => {
                    if let (Some(id), Some(method)) =
                        (message["id"].as_u64(), message["method"].as_str())
                    {
                        pending.insert(id, (Instant::now() + RPC_TIMEOUT, method.to_owned()));
                    }
                    let mut bytes = serde_json::to_vec(&message)?;
                    bytes.push(b'\n');
                    timeout(RPC_TIMEOUT, stdin.write_all(&bytes)).await??;
                }
            }
        }
        // Request IDs increase monotonically. Only RPC responses have a time
        // limit. A running turn may stream or wait for a user indefinitely.
        let deadline = pending.first_key_value().map(|(_, (when, _))| *when);
        output = tokio::select! {
            _ = events.closed() => return Ok(()),
            _ = sleep_until(deadline.unwrap_or_else(Instant::now)), if deadline.is_some() => {
                let (_, (_,method)) = pending.pop_first().unwrap();
                return Err(io::Error::new(io::ErrorKind::TimedOut,format!("Request timed out · {method}")));
            }
            action = actions.recv(), if first.is_none() => match action {
                Some(action) => protocol.command(action),
                None => return Ok(()),
            },
            line = lines.next_line() => {
                let line = line?.ok_or_else(|| io::Error::new(io::ErrorKind::UnexpectedEof,"Codex closed the connection"))?;
                let msg: Value = serde_json::from_str(&line)?;
                if msg.get("method").is_none() && let Some(id) = msg["id"].as_u64() {
                    pending.remove(&id);
                    if id == 0 && let Some(action) = first.take() {
                        if msg.get("result").is_none() {
                            return Err(io::Error::other(msg["error"]["message"].as_str().unwrap_or("Failed to start Codex").to_owned()));
                        }
                        output = vec![Output::Send(json!({"method":"initialized","params":{}}))];
                        output.extend(protocol.command(action));
                        continue;
                    }
                }
                protocol.receive(msg)
            }
        };
    }
}
