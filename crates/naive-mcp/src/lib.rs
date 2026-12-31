//! The process that hosts the agents serves MCP on authenticated Unix streams. The adapter process
//! forwards stdio so it never has to load Lua, open SQLite or look up focus.
#![cfg(unix)]

use std::{
    collections::HashMap,
    io::{self, Read, Write},
    net::Shutdown,
    path::{Path, PathBuf},
    sync::{Arc, Mutex},
    time::Duration,
};

use naive_core::SessionId;
use rmcp::{ErrorData, RoleServer, ServerHandler, ServiceExt, model::*, service::RequestContext};
use serde_json::{Value, json};
use tokio::{
    io::AsyncReadExt,
    net::{UnixListener, UnixStream},
    sync::{mpsc, oneshot},
    task::JoinSet,
    time::timeout,
};

const SOCKET: &str = "NAIVE_MCP_SOCKET";
const TOKEN: &str = "NAIVE_MCP_TOKEN";

pub fn proxy() -> io::Result<()> {
    let missing = || io::Error::other("Start this MCP server from a Naive agent session");
    let path = std::env::var_os(SOCKET).ok_or_else(missing)?;
    let token = std::env::var(TOKEN).map_err(|_| missing())?;
    if token.len() != 64 {
        return Err(missing());
    }
    let mut socket = std::os::unix::net::UnixStream::connect(path)?;
    socket.write_all(token.as_bytes())?;
    let input = socket.try_clone()?;
    std::thread::spawn(move || {
        let _ = forward(io::stdin().lock(), &input);
        let _ = input.shutdown(Shutdown::Write);
    });
    forward(socket, io::stdout().lock())
}

fn forward(mut from: impl Read, mut to: impl Write) -> io::Result<()> {
    let mut buf = [0; 8192];
    loop {
        match from.read(&mut buf) {
            Ok(0) => return Ok(()),
            Ok(n) => to.write_all(&buf[..n])?,
            Err(err) if err.kind() == io::ErrorKind::Interrupted => continue,
            Err(err) => return Err(err),
        }
    }
}

pub struct Call {
    pub session: SessionId,
    pub name: String,
    pub args: Value,
    pub reply: oneshot::Sender<Result<Value, String>>,
}

#[derive(Clone)]
struct Grant {
    session: SessionId,
    tools: Vec<Tool>,
}

pub struct Configuration {
    pub server: Value,
    pub changed: bool,
}

type Grants = Arc<Mutex<HashMap<String, Grant>>>;

pub struct Server {
    path: PathBuf,
    executable: PathBuf,
    grants: Grants,
}

impl Server {
    /// The workspace owns the private directory and removes it on shutdown.
    pub fn start(dir: &Path) -> io::Result<(Self, mpsc::Receiver<Call>)> {
        let path = dir.join("mcp.sock");
        let listener = UnixListener::bind(&path)?;
        let (tx, calls) = mpsc::channel(32);
        let grants = Grants::default();
        let active = grants.clone();
        tokio::spawn(async move {
            let mut clients = JoinSet::new();
            loop {
                tokio::select! {
                    _ = tx.closed() => break,
                    Some(_) = clients.join_next(), if !clients.is_empty() => {}
                    next = listener.accept(), if clients.len() < 256 => {
                        let Ok((stream, _)) = next else { break };
                        clients.spawn(serve(stream, active.clone(), tx.clone()));
                    }
                }
            }
        });
        let server = Self {
            path,
            executable: std::env::current_exe()?,
            grants,
        };
        Ok((server, calls))
    }

    /// Keep the same credential across turns of a long-lived provider process.
    pub fn configuration(
        &self,
        session: SessionId,
        tools: Vec<Value>,
    ) -> io::Result<Configuration> {
        let tools: Vec<Tool> = serde_json::from_value(Value::Array(tools))?;
        let mut grants = self.grants.lock().unwrap_or_else(|e| e.into_inner());
        let (token, changed) =
            if let Some((token, grant)) = grants.iter().find(|(_, g)| g.session == session) {
                (token.clone(), grant.tools != tools)
            } else {
                let mut bytes = [0u8; 32];
                getrandom::fill(&mut bytes).map_err(|e| io::Error::other(e.to_string()))?;
                (bytes.iter().map(|b| format!("{b:02x}")).collect(), false)
            };
        grants.insert(token.clone(), Grant { session, tools });
        Ok(Configuration {
            server: json!({
                "command":self.executable,
                "args":["mcp"],
                "env":{(SOCKET):self.path,(TOKEN):token}
            }),
            changed,
        })
    }

    pub fn retain(&self, live: impl Fn(SessionId) -> bool) {
        self.grants
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .retain(|_, grant| live(grant.session));
    }
}

struct Bridge {
    token: String,
    session: SessionId,
    grants: Grants,
    tx: mpsc::Sender<Call>,
}

async fn serve(mut stream: UnixStream, grants: Grants, tx: mpsc::Sender<Call>) {
    let mut token = [0; 64];
    let Ok(Ok(_)) = timeout(Duration::from_secs(5), stream.read_exact(&mut token)).await else {
        return;
    };
    let Ok(key) = std::str::from_utf8(&token) else {
        return;
    };
    let session = grants
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .get(key)
        .map(|g| g.session);
    let Some(session) = session else { return };
    let bridge = Bridge {
        token: key.to_owned(),
        session,
        grants,
        tx,
    };
    if let Ok(Ok(service)) =
        timeout(Duration::from_secs(15), bridge.serve(stream.into_split())).await
    {
        let _ = service.waiting().await;
    }
}

impl ServerHandler for Bridge {
    fn get_info(&self) -> ServerConfig {
        ServerConfig::new(ServerCapabilities::builder().enable_tools().build())
            .with_server_info(Implementation::new("naive", env!("CARGO_PKG_VERSION")))
    }

    async fn list_tools(
        &self,
        _: Option<PaginatedRequestParams>,
        _: RequestContext<RoleServer>,
    ) -> Result<ListToolsResult, ErrorData> {
        let tools = self
            .grants
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .get(&self.token)
            .map(|g| g.tools.clone())
            .unwrap_or_default();
        Ok(ListToolsResult::with_all_items(tools))
    }

    fn get_tool(&self, name: &str) -> Option<Tool> {
        self.grants
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .get(&self.token)
            .and_then(|g| g.tools.iter().find(|tool| tool.name == name).cloned())
    }

    async fn call_tool(
        &self,
        request: CallToolRequestParams,
        _: RequestContext<RoleServer>,
    ) -> Result<CallToolResponse, ErrorData> {
        if self.get_tool(&request.name).is_none() {
            return Err(ErrorData::invalid_params("Unknown Naive tool", None));
        }
        let (reply, result) = oneshot::channel();
        let call = Call {
            session: self.session,
            name: request.name.into_owned(),
            args: Value::Object(request.arguments.unwrap_or_default()),
            reply,
        };
        self.enqueue(call).await?;
        let response = timeout(Duration::from_secs(50), result)
            .await
            .map_err(|_| ErrorData::internal_error("Naive tool timed out", None))?
            .map_err(|_| ErrorData::internal_error("Naive tool cancelled", None))?;
        Ok(match response {
            Ok(value) if value.is_object() => CallToolResult::structured(value),
            Ok(value) => CallToolResult::success(vec![ContentBlock::text(
                value
                    .as_str()
                    .map(str::to_owned)
                    .unwrap_or_else(|| value.to_string()),
            )]),
            Err(message) => CallToolResult::error(vec![ContentBlock::text(message)]),
        }
        .into())
    }
}

impl Bridge {
    async fn enqueue(&self, call: Call) -> Result<(), ErrorData> {
        self.tx
            .send_timeout(call, Duration::from_secs(1))
            .await
            .map_err(|error| {
                let message = match error {
                    mpsc::error::SendTimeoutError::Timeout(_) => "Workspace busy, try again",
                    mpsc::error::SendTimeoutError::Closed(_) => "Workspace unavailable",
                };
                ErrorData::internal_error(message, None)
            })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test(start_paused = true)]
    async fn a_burst_waits_for_workspace_capacity() {
        let (tx, mut rx) = mpsc::channel(1);
        let session = serde_json::from_value(json!(0)).unwrap();
        let bridge = Bridge {
            token: String::new(),
            session,
            grants: Grants::default(),
            tx,
        };
        let call = |name: &str| Call {
            session,
            name: name.into(),
            args: Value::Null,
            reply: oneshot::channel().0,
        };
        bridge.enqueue(call("first")).await.unwrap();
        let next = bridge.enqueue(call("next"));
        tokio::pin!(next);
        tokio::select! {
            biased;
            result = &mut next => panic!("full queue returned {result:?}"),
            _ = tokio::task::yield_now() => {}
        }
        assert_eq!(rx.recv().await.unwrap().name, "first");
        next.await.unwrap();
        assert_eq!(rx.recv().await.unwrap().name, "next");

        bridge.enqueue(call("held")).await.unwrap();
        let busy = bridge.enqueue(call("timeout")).await.unwrap_err();
        assert_eq!(busy.message, "Workspace busy, try again");
        assert_eq!(rx.recv().await.unwrap().name, "held");
        assert!(rx.try_recv().is_err());
        drop(rx);
        let closed = bridge.enqueue(call("closed")).await.unwrap_err();
        assert_eq!(closed.message, "Workspace unavailable");
    }
}
