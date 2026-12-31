use super::{
    App, Command, ConversationRef, Effect, Mode, Session, SessionId, SessionMeta, Settings,
    TerminalPlacement, TerminalSpec, Uuid, WorkspaceCommand, state,
};
use naive_core::{Record, Workspace};
use std::path::PathBuf;

#[derive(Default)]
pub struct ChildOptions {
    pub native_id: Option<String>,
    pub title: Option<String>,
    pub links: std::collections::BTreeMap<String, String>,
    pub backend: Option<String>,
    /// Choices that replace the inherited ones.
    pub options: Settings,
    pub prompt: Option<String>,
    pub consume: Option<String>,
    pub background: bool,
    /// Wait for Lua to choose a directory instead of sharing the parent's.
    pub prepare: bool,
    /// Take the parent's directory and options without staying linked to it.
    pub detached: bool,
}

/// A session with a directory of its own.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct NewSession {
    pub host: Option<String>,
    /// One that an agent already has, to continue here.
    pub conversation: Option<ConversationRef>,
    pub stage: Option<String>,
    pub title: Option<String>,
    pub links: std::collections::BTreeMap<String, String>,
    pub parent: Option<SessionId>,
    /// What the session belongs to, when it runs somewhere else.
    pub project: Option<PathBuf>,
    /// Use the default backend unless another one is named.
    pub backend: Option<String>,
    pub options: Settings,
    pub prompt: Option<String>,
    /// Leave the working directory for Lua to assign.
    pub prepare: bool,
    pub background: bool,
}

pub enum SessionStart {
    Connect,
    Terminal(Vec<String>),
    Idle,
}
/// Whether a move also changes the session's project.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum MoveProject {
    Keep,
    Directory,
    Path(PathBuf),
}

/// A session that now works in another directory or project.
pub struct Move {
    pub session: SessionId,
    pub from: PathBuf,
    pub from_root: PathBuf,
    /// Its agent was already there.
    pub followed: bool,
}

/// Events for sessions still waiting for a working directory.
pub enum SetupEvent {
    Created(SessionId),
    Submitted(SessionId),
}

impl App {
    /// Every slot by index, including those of deleted sessions.
    pub fn sessions(&self) -> &[Session] {
        self.projection.workspace.sessions()
    }

    pub fn live_sessions(&self) -> impl DoubleEndedIterator<Item = &Session> {
        self.sessions().iter().filter(|s| !s.deleted)
    }

    fn focus_new(&mut self, id: SessionId) -> Effect {
        let effect = self.focus(id);
        self.focus_panel(self.panels.prompt());
        self.view.mode = Mode::Insert;
        effect
    }

    /// A thread belongs to one session, even after a backend switch.
    fn unowned(&self, reference: &ConversationRef, host: Option<&str>) -> Result<(), String> {
        let id = &reference.native_id;
        if id.trim().is_empty() || id.contains(char::is_control) {
            return Err("Expected a conversation ID".into());
        }
        let owned = self
            .live_sessions()
            .filter(|s| s.host.as_deref() == host)
            .any(|s| {
                s.meta.conversation.as_ref() == Some(reference)
                    || s.previous_conversations
                        .iter()
                        .any(|old| &old.conversation == reference)
            });
        if owned {
            return Err("Conversation already belongs to a session".into());
        }
        Ok(())
    }

    /// Create a session that further input cannot cancel. The result arrives
    /// through `take_launched` under the returned token.
    pub fn launch(&mut self, path: PathBuf, new: NewSession) -> Result<(u64, Effect), String> {
        if let Some(reference) = &new.conversation {
            self.unowned(reference, new.host.as_deref())?;
        }
        self.serial += 1;
        self.launching.insert(self.serial, new);
        Ok((self.serial, Effect::Open(self.serial, path)))
    }

    pub fn take_launched(&mut self) -> Vec<(u64, Result<SessionId, String>)> {
        std::mem::take(&mut self.launched)
    }
    pub fn workspace(&self) -> &Workspace {
        &self.projection.workspace
    }
    /// For host state and incoming projections. UI actions go through App to record intent.
    pub fn workspace_mut(&mut self) -> &mut Workspace {
        &mut self.projection.workspace
    }
    pub(super) fn create_at(
        &mut self,
        directory: PathBuf,
        new: NewSession,
    ) -> Result<(SessionId, Effect), String> {
        self.create_shared(directory, new, None)
    }
    pub fn create_shared(
        &mut self,
        directory: PathBuf,
        new: NewSession,
        uuid: Option<Uuid>,
    ) -> Result<(SessionId, Effect), String> {
        if let Some(reference) = &new.conversation {
            self.unowned(reference, new.host.as_deref())?;
        }
        let backend = new
            .backend
            .as_deref()
            .unwrap_or_else(|| self.default_for(new.host.as_deref()));
        if !self.valid_options(
            self.catalog(new.host.as_deref()),
            backend,
            None,
            &new.options,
        ) {
            return Err("These options are no longer available".into());
        }
        let draft = new.prompt.unwrap_or_default();
        if !draft.trim().is_empty()
            && let Some(reason) = self.catalog(new.host.as_deref()).offline.get(backend)
        {
            return Err(reason.clone());
        }
        let existing_thread = new.conversation.is_some();
        if let Some(parent) = new.parent
            && self
                .workspace()
                .get(parent)
                .is_none_or(|s| s.host != new.host)
        {
            return Err("Parent belongs to another host".into());
        }
        let id = self.projection.workspace.restore_on_host(
            new.host,
            directory.clone(),
            Record {
                uuid,
                meta: SessionMeta {
                    project: new.project.filter(|project| *project != directory),
                    title: new.title,
                    stage: new.stage,
                    links: new.links,
                    backend: new.backend,
                    options: new.options,
                    conversation: new.conversation,
                },
                parent: new.parent,
                pending: new.prepare,
                draft,
                ..Record::new()
            },
        );
        self.record_creation(id);
        if new.prepare {
            self.setup_events.push(SetupEvent::Created(id));
        }
        let effect = match (existing_thread, new.background) {
            (true, true) => Effect::None,
            (true, false) => self.focus(id),
            (false, background) => self.start(id, background),
        };
        Ok((id, effect))
    }

    /// Show a new session unless it belongs in the background, and send its prompt.
    fn start(&mut self, id: SessionId, background: bool) -> Effect {
        let session = &self.projection.workspace.sessions()[id.index()];
        let (send, prepare) = (!session.draft.trim().is_empty(), session.setup.is_some());
        if !background {
            let effect = self.focus_new(id);
            return if send {
                self.dispatch(Command::SubmitDraft(id))
            } else {
                effect
            };
        }
        if !send || !self.claim(id) {
            return Effect::None;
        }
        if !prepare {
            return self.send(id);
        }
        self.queue_prompt(id, None);
        Effect::None
    }

    /// Reuse a resolved checkout. Only consume the exact draft that invoked
    /// the action, and only once creation is certain to succeed.
    pub fn create_child(
        &mut self,
        parent: SessionId,
        opts: ChildOptions,
    ) -> Result<(SessionId, Effect), SessionError> {
        let source = self
            .projection
            .workspace
            .get(parent)
            .ok_or("Unknown session")?;
        if source.setup.is_some() {
            return Err(SessionError::PendingCheckout);
        }
        let backend = opts
            .backend
            .as_deref()
            .unwrap_or_else(|| self.backend(parent));
        let conversation = opts.native_id.map(|native_id| ConversationRef {
            provider: backend.to_owned(),
            native_id,
        });
        if let Some(reference) = &conversation {
            if opts.prompt.is_some() || opts.consume.is_some() || opts.prepare {
                return Err("Open an existing conversation without a new prompt".into());
            }
            self.unowned(reference, source.host.as_deref())?;
        }
        let draft = opts.prompt.unwrap_or_default();
        if !draft.trim().is_empty()
            && let Some(reason) = self.catalog_for(parent).offline.get(backend)
        {
            return Err(reason.clone().into());
        }
        let mut options = if backend == self.backend(parent) {
            source.meta.options.clone()
        } else {
            Settings::default()
        };
        options.extend(opts.options.clone());
        let resolved = self.preview_in(self.catalog_for(parent), backend, None, &options);
        if opts.options.iter().any(|(key, value)| {
            !resolved
                .iter()
                .any(|(spec, choice)| &spec.id == key && &choice.id == value)
        }) {
            return Err("These options are no longer available".into());
        }
        let (directory, project) = if opts.prepare {
            (source.project().to_owned(), None)
        } else {
            (source.directory.clone(), source.meta.project.clone())
        };
        let host = source.host.clone();
        let existing_thread = conversation.is_some();
        let record = Record {
            meta: SessionMeta {
                project,
                title: opts.title,
                links: opts.links,
                backend: Some(backend.to_owned()),
                options,
                conversation,
                ..Default::default()
            },
            parent: (!opts.detached).then_some(parent),
            pending: opts.prepare,
            draft,
            ..Record::new()
        };
        if let Some(text) = opts.consume {
            if self.view.active != Some(parent) || source.draft != text {
                return Err("Session changed · draft preserved".into());
            }
            if !self.claim(parent) {
                return Err(self.view.notice.clone().unwrap_or_default().into());
            }
            self.projection.workspace.set_draft(parent, String::new());
        }
        let child = self
            .projection
            .workspace
            .restore_on_host(host, directory, record);
        self.record_creation(child);
        if opts.prepare {
            self.setup_events.push(SetupEvent::Created(child));
        }
        if existing_thread {
            let effect = if opts.background {
                self.follow_history(child)
            } else {
                self.focus_live(child)
            };
            return Ok((child, effect));
        }
        let effect = self.start(child, opts.background);
        Ok((child, effect))
    }
    pub fn promote(&mut self, id: SessionId) -> bool {
        if self.projection.workspace.get(id).is_none() || !self.claim(id) {
            return false;
        }
        self.projection.workspace.promote(id);
        self.record(id, |s| WorkspaceCommand::PromoteSession { session: s.uuid });
        self.projection.organized += 1;
        true
    }

    pub fn set_read_only(&mut self, id: SessionId, locked: bool) {
        if locked {
            self.projection.read_only.insert(id);
            if self.current().is_some_and(|s| s.id == id) {
                self.notify(state::IN_USE.into());
            }
        } else {
            self.projection.read_only.remove(&id);
        }
    }
    pub fn clear_title(&mut self, id: SessionId) -> bool {
        if self.claim(id) {
            self.projection.workspace.clear_title(id);
            self.record(id, |s| WorkspaceCommand::SetTitle {
                session: s.uuid,
                title: None,
            });
            self.projection.organized += 1;
            return true;
        }
        false
    }
    pub fn read_only(&self, id: SessionId) -> bool {
        self.reserved(id)
    }

    pub fn has_external_locks(&self) -> bool {
        self.locks
            .as_ref()
            .is_some_and(|locks| locks.has_reserved())
    }

    pub fn refresh_external_locks(&self) {
        if let Some(locks) = &self.locks {
            locks.refresh_reserved();
        }
    }

    pub fn set_link(&mut self, id: SessionId, key: String, state: Option<String>) -> bool {
        if self.projection.workspace.get(id).is_none() || !self.claim(id) {
            return false;
        }
        self.record(id, |s| WorkspaceCommand::SetLink {
            session: s.uuid,
            key: key.clone(),
            value: state.clone(),
        });
        self.projection.workspace.set_link(id, key, state);
        self.projection.organized += 1;
        true
    }

    /// Return false and explain why if another client owns the session.
    pub fn set_stage(&mut self, id: SessionId, stage: Option<String>) -> bool {
        if self.projection.workspace.get(id).is_none() || !self.claim(id) {
            return false;
        }
        self.projection.workspace.set_stage(id, stage);
        self.record(id, |s| WorkspaceCommand::SetStage {
            session: s.uuid,
            stage: s.meta.stage.clone(),
        });
        self.projection.organized += 1;
        true
    }

    /// Rename a session. The caller checks the title first.
    pub fn set_title(&mut self, id: SessionId, title: String) -> bool {
        if self.projection.workspace.get(id).is_none() || !self.claim(id) {
            return false;
        }
        self.projection.workspace.set_title(id, title);
        self.record(id, |s| WorkspaceCommand::SetTitle {
            session: s.uuid,
            title: s.meta.title.clone(),
        });
        self.projection.organized += 1;
        true
    }

    /// Return false and explain why if the session has to stay. The caller
    /// decides where the focus goes next.
    pub fn delete(&mut self, id: SessionId) -> bool {
        let Some(session) = self.projection.workspace.get(id) else {
            return false;
        };
        if session.busy() || session.advertised.is_some() {
            self.notify("Session in progress · interrupt it before deleting".into());
            return false;
        }
        if !self.claim(id) {
            return false;
        }
        self.record(id, |s| WorkspaceCommand::DeleteSession { session: s.uuid });
        self.forget(id);
        self.projection.organized += 1;
        true
    }

    /// Changes with every stage, promotion or deletion that needs saving.
    pub fn organized(&self) -> u64 {
        self.projection.organized
    }

    pub fn forget(&mut self, id: SessionId) {
        if self.view.prefetching == Some(id) {
            self.view.prefetching = None;
        }
        if self.view.picker_target == Some(id) {
            self.view.picker_target = None;
        }
        if self.view.prefetch == Some(id) {
            self.view.prefetch = None;
        }
        if matches!(self.view.pending_terminal,Some((s,_)) if s==id) {
            self.view.pending_terminal = None;
        }
        self.projection.workspace.delete(id);
        self.close_windows(id);
        self.view.history_cache.retain(|&key| key != id);
        self.view.anchors.remove(&id);
        self.view.pending_anchor_ids.remove(&id);
        self.view.visits.remove(&id);
        self.view.last_focused.retain(|_, last| *last != id);
        self.view.previous = self.view.previous.filter(|previous| *previous != id);
        if self.view.active == Some(id) {
            self.view.active = None;
            self.view.mode = Mode::Normal;
        }
    }
    pub fn take_setup_events(&mut self) -> Vec<SetupEvent> {
        std::mem::take(&mut self.setup_events)
    }

    pub fn begin_setup(&mut self, id: SessionId) -> bool {
        self.projection
            .workspace
            .get(id)
            .is_some_and(|s| s.setup.is_some())
            && self.claim(id)
            && self.projection.workspace.begin_setup(id)
    }

    pub fn report_setup(&mut self, id: SessionId, step: String) {
        self.projection.workspace.report_setup(id, step);
    }

    /// The session stays open, so its draft survives and the setup can run again.
    pub fn fail_setup(&mut self, id: SessionId, reason: String) {
        self.projection.workspace.fail_setup(id, reason);
    }

    /// Give a session the directory it waits for. Late results change nothing.
    pub fn place(
        &mut self,
        id: SessionId,
        path: PathBuf,
        project: Option<PathBuf>,
    ) -> Result<Effect, SessionError> {
        if self.is_client() {
            return Err(SessionError::DaemonRequired);
        }
        if self
            .projection
            .workspace
            .get(id)
            .is_none_or(|s| s.setup.is_none())
        {
            return Ok(Effect::None);
        }
        self.serial += 1;
        self.placing.insert(self.serial, (id, project));
        Ok(Effect::Open(self.serial, path))
    }

    /// Move a session that is already working somewhere. A running turn keeps
    /// the directory it started in. The result arrives in `take_moves` under
    /// the returned token.
    pub fn relocate(
        &mut self,
        id: SessionId,
        path: PathBuf,
        project: MoveProject,
        followed: bool,
    ) -> Result<(u64, Effect), String> {
        if self
            .projection
            .workspace
            .get(id)
            .is_none_or(|s| s.deleted || s.setup.is_some())
        {
            return Err("This session has no directory yet".into());
        }
        if !self.claim(id) {
            return Err("This session is in use elsewhere".into());
        }
        self.serial += 1;
        self.moving.insert(self.serial, (id, project, followed));
        Ok((self.serial, Effect::Open(self.serial, path)))
    }

    /// Finished moves. A session that was already there has nothing to tell.
    pub fn take_moves(&mut self) -> Vec<(u64, Result<Option<Move>, String>)> {
        std::mem::take(&mut self.moves)
    }
    pub fn awaiting_terminal(&self, id: SessionId) -> bool {
        self.view
            .pending_terminal
            .as_ref()
            .is_some_and(|(owner, _)| *owner == id)
    }

    pub fn start_terminal(&mut self, id: SessionId) -> Effect {
        let Some(session) = self.projection.workspace.get(id) else {
            return Effect::None;
        };
        if session.setup.is_some() {
            return Effect::None;
        }
        let Some((_, argv)) = self
            .view
            .pending_terminal
            .take_if(|(owner, _)| *owner == id)
        else {
            return Effect::None;
        };
        Effect::Terminal(
            TerminalSpec {
                host: session.host.clone(),
                cwd: session.directory.clone(),
                argv,
            },
            TerminalPlacement::Startup,
        )
    }

    pub fn connect_agent(&mut self, id: SessionId) -> Effect {
        if self.can_read_history(id)
            && let Some(action) = self.projection.workspace.load_history(id)
        {
            return Effect::Agent(action);
        }
        if let Some(error) = self.catalog_for(id).offline.get(self.backend(id)) {
            self.view.notice = Some(error.clone());
            return Effect::None;
        }
        if self.capabilities(id).is_none()
            && let Some(session) = self.sessions().get(id.index())
        {
            return Effect::Connect(self.backend(id).to_owned(), session.host.clone());
        }
        Effect::None
    }
}

#[derive(Debug, PartialEq, Eq)]
pub enum SessionError {
    PendingCheckout,
    DaemonRequired,
    Other(String),
}
impl From<String> for SessionError {
    fn from(s: String) -> Self {
        Self::Other(s)
    }
}
impl From<&str> for SessionError {
    fn from(s: &str) -> Self {
        Self::Other(s.into())
    }
}
