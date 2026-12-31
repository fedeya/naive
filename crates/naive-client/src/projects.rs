use super::{App, Effect, NewSession, Session, TerminalPlacement, TerminalSpec};
use std::collections::HashMap;
use std::path::PathBuf;

/// Names of the open projects by host and path.
pub type ProjectLabels<'a> =
    HashMap<(Option<&'a str>, &'a std::path::Path), std::borrow::Cow<'a, str>>;
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum OpenIntent {
    Resume,
    Create(NewSession),
    Terminal(Vec<String>, TerminalPlacement),
}

impl App {
    /// Index suffixes once when naming an entire workspace. Repeated sessions
    /// in one project must not make that project's own suffix ambiguous. Every
    /// host has its own names.
    pub fn project_labels(&self) -> ProjectLabels<'_> {
        let mut labels = HashMap::new();
        let mut counts = HashMap::new();
        for session in self.live_sessions() {
            let (host, path) = (session.host.as_deref(), session.project());
            if labels
                .insert((host, path), path.to_string_lossy())
                .is_none()
            {
                for base in path.ancestors().skip(1) {
                    if let Ok(suffix) = path.strip_prefix(base) {
                        *counts.entry((host, suffix)).or_insert(0usize) += 1;
                    }
                }
            }
        }
        for (&(host, path), label) in &mut labels {
            for base in path.ancestors().skip(1) {
                if let Ok(suffix) = path.strip_prefix(base)
                    && counts.get(&(host, suffix)) == Some(&1)
                {
                    *label = suffix.to_string_lossy();
                    break;
                }
            }
        }
        labels
    }

    /// Use the shortest distinct suffix on its host, e.g. "client/app" and "server/app".
    pub fn label<'a>(&self, session: &'a Session) -> std::borrow::Cow<'a, str> {
        let path = session.project();
        for base in path.ancestors().skip(1) {
            if let Ok(suffix) = path.strip_prefix(base)
                && !self
                    .live_sessions()
                    .filter(|other| other.host == session.host)
                    .any(|other| other.project() != path && other.project().ends_with(suffix))
            {
                return suffix.to_string_lossy();
            }
        }
        path.to_string_lossy()
    }
    /// Only the latest discovery reports its projects.
    pub fn discover(&mut self) -> Effect {
        self.serial += 1;
        self.view.scan = Some(self.serial);
        Effect::Discover(self.serial)
    }

    pub fn scan_host(&self, id: u64) -> Option<&str> {
        self.view.scans.get(&id).map(String::as_str)
    }
    pub fn discover_on(&mut self, host: String) -> (u64, Effect) {
        self.serial += 1;
        self.view.scans.insert(self.serial, host);
        (self.serial, Effect::Discover(self.serial))
    }
    pub fn open_host(&self, token: u64) -> Option<&str> {
        if let Some(new) = self.launching.get(&token) {
            return new.host.as_deref();
        }
        if let Some((id, ..)) = self.moving.get(&token) {
            return self.sessions()[id.index()].host.as_deref();
        }
        self.view
            .opening
            .as_ref()
            .filter(|(id, ..)| *id == token)
            .and_then(|(_, _, host)| host.as_deref())
    }
    pub fn resolve(&mut self, path: PathBuf, intent: OpenIntent) -> Effect {
        let host = match &intent {
            OpenIntent::Create(new) => new.host.clone(),
            OpenIntent::Terminal(..) => self.current().and_then(|s| s.host.clone()),
            _ => None,
        };
        self.resolve_on_host(path, intent, host)
    }
    pub fn resolve_on_host(
        &mut self,
        path: PathBuf,
        intent: OpenIntent,
        host: Option<String>,
    ) -> Effect {
        if let OpenIntent::Terminal(argv, placement) = &intent
            && placement.fresh()
            && self
                .current()
                .is_some_and(|s| s.host == host && s.directory == path && s.setup.is_none())
        {
            return Effect::Terminal(
                TerminalSpec {
                    host,
                    cwd: path,
                    argv: argv.clone(),
                },
                *placement,
            );
        }
        if let OpenIntent::Terminal(argv, split) = &intent
            && !split.fresh()
            && let Some(live) = self
                .terminals
                .iter()
                .find(|t| t.spec.host == host && t.spec.cwd == path && &t.spec.argv == argv)
        {
            return Effect::Terminal(live.spec.clone(), *split);
        }
        self.serial += 1;
        self.view.opening = Some((self.serial, intent, host));
        Effect::Open(self.serial, path)
    }
    /// Only resolved directories enter the workspace. Never change the process cwd.
    pub fn open(&mut self, directory: PathBuf) -> Effect {
        let id = self
            .view
            .last_focused
            .get(&directory)
            .copied()
            .unwrap_or_else(|| {
                let count = self.sessions().len();
                let id = self.projection.workspace.open(directory);
                if id.index() == count {
                    self.record_creation(id);
                }
                id
            });
        self.focus(id)
    }
}
