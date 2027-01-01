//! Where agents run. A shared workspace keeps them in a process of their own,
//! so a restart or an update replaces everything else around a running turn.
//! A standalone workspace ends with its terminal and hosts them itself.
#[cfg(unix)]
mod host;
#[cfg(unix)]
mod link;
#[cfg(unix)]
mod wire;

use std::{io, path::Path};

use naive_backend::{Event, Host, Registry};
use naive_client::{Action, AgentEvent, App, Msg, RunId};
use tokio::{
    sync::mpsc,
    time::{Duration, timeout},
};

#[cfg(unix)]
pub use host::serve;
#[cfg(unix)]
pub use link::stop;
#[cfg(unix)]
pub use naive_mcp::Call;
#[cfg(not(unix))]
pub enum Call {}

/// How long agents have to exit before their processes are killed.
const SHUTDOWN: Duration = Duration::from_secs(2);

pub struct Agents {
    place: Place,
}

enum Place {
    Local(Box<Local>),
    #[cfg(unix)]
    Shared(link::Links),
}

struct Local {
    host: Host,
    #[cfg(unix)]
    mcp: naive_mcp::Server,
    #[cfg(not(unix))]
    _calls: mpsc::Sender<Call>,
}

type Opened = (Agents, mpsc::Receiver<Event>, mpsc::Receiver<Call>);

#[cfg(unix)]
fn raise_file_limit() {
    use rustix::process::{Resource, getrlimit, setrlimit};

    let mut limit = getrlimit(Resource::Nofile);
    let target = limit.maximum.unwrap_or(4096).min(4096);
    if limit.current.is_some_and(|current| current < target) {
        limit.current = Some(target);
        if let Err(error) = setrlimit(Resource::Nofile, limit) {
            eprintln!("Could not raise the agent file limit to {target}: {error}");
        }
    }
}

impl Agents {
    /// `dir` is private to this workspace.
    #[cfg_attr(
        not(unix),
        allow(
            unused_variables,
            reason = "Only the Unix session transport uses this binding"
        )
    )]
    pub fn local(registry: Registry, dir: &Path) -> io::Result<Opened> {
        #[cfg(unix)]
        raise_file_limit();
        let (host, events) = Host::new(registry);
        #[cfg(unix)]
        let (mcp, calls) = naive_mcp::Server::start(dir)?;
        #[cfg(not(unix))]
        let (_calls, calls) = mpsc::channel(1);
        let local = Local {
            host,
            #[cfg(unix)]
            mcp,
            #[cfg(not(unix))]
            _calls,
        };
        let agents = Self {
            place: Place::Local(Box::new(local)),
        };
        Ok((agents, events, calls))
    }

    /// Find or start a process for new turns and continue outstanding ones.
    #[cfg(unix)]
    pub async fn shared(
        registry: Registry,
        prefix: &Path,
        data: &Path,
        app: &mut App,
    ) -> io::Result<Opened> {
        let (links, events, calls) = link::Links::open(&registry, prefix, data, app).await?;
        let agents = Self {
            place: Place::Shared(links),
        };
        Ok((agents, events, calls))
    }

    /// Whether running turns continue after this process exits.
    pub fn persistent(&self) -> bool {
        !matches!(self.place, Place::Local(_))
    }

    pub fn unavailable(&self) -> bool {
        match &self.place {
            Place::Local(_) => false,
            #[cfg(unix)]
            Place::Shared(links) => links.unavailable,
        }
    }

    pub fn message(&self, app: &mut App, event: Event) -> Msg {
        match event {
            Event::Capabilities(name, caps) => Msg::BackendCapabilities(name, caps),
            Event::Options(name, options) => Msg::BackendOptions(name, options),
            Event::Agent(mut event) => {
                if let AgentEvent::Turn { run, .. }
                | AgentEvent::Background { run, .. }
                | AgentEvent::Context { run, .. }
                | AgentEvent::Options { run, .. }
                | AgentEvent::Directory { run, .. }
                | AgentEvent::Signal { run, .. } = &mut event
                    && let Some(s) = app.workspace().get(run.session)
                {
                    *run = s.local_run(*run);
                }
                Msg::Agent(event)
            }
            Event::Disconnected(_, reason) if self.persistent() => {
                app.notify(reason);
                Msg::Wake
            }
            Event::Disconnected(provider, reason) => Msg::Disconnected(provider, reason),
        }
    }

    pub fn connect(&mut self, provider: &str) {
        match &mut self.place {
            Place::Local(local) => drop(local.host.connect(provider)),
            #[cfg(unix)]
            Place::Shared(links) => links.connect(provider),
        }
    }

    /// Never wait for a full or disconnected transport.
    pub fn send(&mut self, app: &App, mut action: Action) -> Result<(), Box<AgentEvent>> {
        if let Some(run) = action.run()
            && let Some(s) = app.workspace().get(run.session)
        {
            action.readdress(s.provider_run(run));
        }
        let provider = match &action {
            Action::LoadHistory { conversation, .. } => conversation.provider.clone(),
            _ => app.backend(action.session()).to_owned(),
        };
        match &mut self.place {
            Place::Local(local) => {
                #[cfg(unix)]
                if let Err(error) = integrate(&local.mcp, &mut action) {
                    return Err(naive_backend::failure(action, error));
                }
                local.host.send(&provider, action)
            }
            #[cfg(unix)]
            Place::Shared(links) => links.send(app, provider, action),
        }
    }

    /// Release a turn once the workspace has recorded how it ended.
    #[cfg_attr(
        not(unix),
        allow(
            unused_variables,
            reason = "Only the Unix session transport uses this binding"
        )
    )]
    pub fn settle(&mut self, app: &App, run: RunId, revision: u64) {
        #[cfg(unix)]
        if let Place::Shared(links) = &mut self.place {
            links.settle(app, run, revision);
        }
    }

    #[cfg_attr(
        not(unix),
        allow(
            unused_variables,
            reason = "Only the Unix session transport uses this binding"
        )
    )]
    pub fn committed(&mut self, app: &App, revision: u64) {
        #[cfg(unix)]
        if let Place::Shared(links) = &mut self.place {
            links.committed(app, revision);
        }
    }

    /// Revoke the tools of deleted sessions.
    #[cfg_attr(
        not(unix),
        allow(
            unused_variables,
            reason = "Only the Unix session transport uses this binding"
        )
    )]
    pub fn retain(&self, app: &App) {
        #[cfg(unix)]
        match &self.place {
            Place::Local(local) => {
                let live = |id: naive_client::SessionId| {
                    app.sessions().get(id.index()).is_some_and(|s| !s.deleted)
                };
                local.mcp.retain(live);
            }
            Place::Shared(links) => links.retain(app),
        }
    }

    /// `keep` leaves running turns for the next server.
    #[cfg_attr(
        not(unix),
        allow(
            unused_variables,
            reason = "Only the Unix session transport uses this binding"
        )
    )]
    pub async fn close(self, keep: bool) {
        match self.place {
            Place::Local(local) => drop(timeout(SHUTDOWN, local.host.shutdown()).await),
            #[cfg(unix)]
            Place::Shared(links) => links.close(keep).await,
        }
    }
}

/// Exchange the tools a prompt offers for a server the agent can start.
#[cfg(unix)]
fn integrate(mcp: &naive_mcp::Server, action: &mut Action) -> Result<(), String> {
    if let Action::Submit(submit) = action
        && let Some(config) = &mut submit.integration
        && let Some(serde_json::Value::Array(tools)) =
            config.as_object_mut().and_then(|c| c.remove("tools"))
    {
        let server = mcp
            .configuration(submit.run.session, tools)
            .map_err(|e| format!("Agent configuration · {e}"))?;
        config["server"] = server.server;
        if server.changed {
            config["refresh"] = true.into();
        }
    }
    Ok(())
}
