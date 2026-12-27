use super::*;

#[derive(Default)]
pub(super) struct TerminalIds {
    pub(super) wire: HashMap<u64, u64>,
    local: HashMap<u64, u64>,
}
impl TerminalIds {
    fn assign(&mut self, wire: u64, next: &mut u64) -> u64 {
        *self.local.entry(wire).or_insert_with(|| {
            *next += 1;
            self.wire.insert(*next, wire);
            *next
        })
    }
    fn translate(&mut self, event: &mut E, next: &mut u64) -> bool {
        let exit = matches!(event, E::TerminalExited { .. });
        let id = match event {
            E::TerminalOpened(t)
            | E::Reply {
                result:
                    Ok(R::TerminalOpened(naive_protocol::TerminalSnapshot {
                        terminal: t,
                        exited: false,
                        ..
                    })),
                ..
            } => {
                t.id = self.assign(t.id, next);
                return true;
            }
            E::TerminalReset(t) => &mut t.terminal.id,
            E::TerminalOutput { id, .. }
            | E::TerminalTitle { id, .. }
            | E::TerminalResized { id, .. }
            | E::TerminalAlert(id, _)
            | E::TerminalExited { id, .. } => id,
            _ => return true,
        };
        let Some(&local) = self.local.get(id) else {
            return false;
        };
        if exit {
            self.local.remove(id);
            self.wire.remove(&local);
        }
        *id = local;
        true
    }
}

impl Client {
    pub(super) fn provider(&self, runtime: &mut Runtime, app: &mut App, p: Provider) {
        if let Some(host) = &self.host {
            app.remote_provider(host, p.name, p.capabilities, p.options, p.offline)
        } else {
            provider(runtime, app, p)
        }
    }
}

/// A connection generation. Reusing a name never reuses a key.
type HostKey = u64;
const PRIMARY: HostKey = 0;
pub(super) struct Pool {
    clients: HashMap<HostKey, Client>,
    names: HashMap<String, HostKey>,
    tasks: HashMap<HostKey, tokio::task::JoinHandle<()>>,
    ready: HashSet<HostKey>,
    session_host: HashMap<Uuid, HostKey>,
    next: HostKey,
    terminal: u64,
}
impl Drop for Pool {
    fn drop(&mut self) {
        for task in self.tasks.values() {
            task.abort()
        }
    }
}

impl Pool {
    pub(super) fn new(primary: Client, app: &App) -> Self {
        Self {
            names: HashMap::new(),
            clients: HashMap::from([(PRIMARY, primary)]),
            tasks: HashMap::new(),
            ready: HashSet::from([PRIMARY]),
            session_host: app.live_sessions().map(|s| (s.uuid, PRIMARY)).collect(),
            next: 0,
            terminal: 0,
        }
    }
    pub(super) fn primary(&mut self) -> &mut Client {
        self.clients.get_mut(&PRIMARY).unwrap()
    }
    pub(super) fn contains(&self, id: HostKey) -> bool {
        self.clients.contains_key(&id)
    }
    pub(super) fn id(&self, host: Option<&str>) -> Option<HostKey> {
        match host {
            None => Some(PRIMARY),
            Some(host) => self.names.get(host).copied(),
        }
    }
    pub(super) fn get(&mut self, host: Option<&str>) -> Option<&mut Client> {
        let id = self.id(host)?;
        if !self.ready.contains(&id) {
            return None;
        }
        self.clients.get_mut(&id)
    }
    pub(super) fn connect(
        &mut self,
        name: String,
        target: serde_json::Value,
        incoming: stream::Sender,
    ) {
        self.next += 1;
        let id = self.next;
        let (mut client, rx) = Client::new(self.primary().terminals.clone());
        self.names.insert(name.clone(), id);
        client.host = Some(name);
        self.clients.insert(id, client);
        self.tasks.insert(
            id,
            tokio::spawn(async move {
                let result = stream::mount(target, id, &incoming, rx).await;
                let _ = incoming
                    .send((
                        id,
                        Incoming::Lost(result.err().unwrap_or_else(|| other("Disconnected"))),
                    ))
                    .await;
            }),
        );
    }
    pub(super) fn register(&mut self, id: HostKey, app: &mut App, tui: &mut Tui, mut t: Terminal) {
        let client = self.clients.get_mut(&id).unwrap();
        t.id = client.ids.assign(t.id, &mut self.terminal);
        register(app, tui, t, client.host.clone());
    }
    pub(super) fn mount(
        &mut self,
        id: HostKey,
        welcome: R,
        app: &mut App,
        runtime: &mut Runtime,
        tui: &mut Tui,
    ) -> io::Result<Msg> {
        let R::Welcome {
            sessions,
            terminals,
            providers,
            host_label,
            default_backend,
            storage_failed,
            ..
        } = welcome
        else {
            return Err(other("Missing workspace"));
        };
        if sessions
            .iter()
            .any(|s| self.session_host.contains_key(&s.uuid))
        {
            return Err(other("Duplicate session UUID"));
        }
        let client = self.clients.get_mut(&id).unwrap();
        app.remote_default(client.host.as_deref().unwrap(), default_backend);
        for p in providers {
            client.provider(runtime, app, p)
        }
        for s in sessions {
            self.session_host.insert(s.uuid, id);
            client.summary(app, s);
        }
        if storage_failed {
            app.notify("Remote workspace storage failed".into())
        }
        for t in terminals {
            self.register(id, app, tui, t)
        }
        self.ready.insert(id);
        runtime.projection_changed();
        runtime
            .host_changed(
                self.clients[&id].host.as_deref().unwrap(),
                Some(&host_label),
                None,
            )
            .map_err(other)?;
        Ok(Msg::Timer)
    }
    pub(super) fn detach(
        &mut self,
        id: HostKey,
        app: &mut App,
        runtime: &mut Runtime,
        tui: &mut Tui,
        queued: &mut VecDeque<Msg>,
        reason: Option<String>,
    ) -> io::Result<()> {
        if id == PRIMARY {
            return Err(other("Cannot unmount the primary daemon"));
        }
        let Some(client) = self.clients.remove(&id) else {
            return Ok(());
        };
        if let Some(task) = self.tasks.remove(&id) {
            task.abort()
        }
        self.ready.remove(&id);
        let name = client.host.unwrap();
        self.names.remove(&name);
        let focused = app
            .current()
            .is_some_and(|s| s.host.as_ref() == Some(&name));
        for &tid in client.ids.wire.keys() {
            tui.feed_terminal(app, tid, vec![]);
        }
        let sessions = app
            .live_sessions()
            .filter(|s| s.host.as_ref() == Some(&name))
            .map(|s| s.id)
            .collect::<Vec<_>>();
        for session in sessions {
            app.forget(session)
        }
        self.session_host.retain(|_, owner| *owner != id);
        app.remove_providers(&name);
        if focused {
            runtime.enqueue(app.focus_recent());
        }
        for pending in client.pending.into_values() {
            match pending {
                Pending::Discover(token) => queued.push_back(Msg::Discovered(token, vec![])),
                Pending::Open(token) => {
                    queued.push_back(Msg::Resolved(token, Err(format!("{name} disconnected"))))
                }
                _ => {}
            }
        }
        if let Some(error) = &reason {
            app.notify(format!("{name} · {error}"))
        }
        runtime.projection_changed();
        runtime
            .host_changed(
                &name,
                None,
                Some(reason.as_deref().unwrap_or("Disconnected")),
            )
            .map_err(other)?;
        queued.push_back(Msg::Timer);
        Ok(())
    }
    pub(super) fn event(
        &mut self,
        id: HostKey,
        app: &mut App,
        runtime: &mut Runtime,
        tui: &mut Tui,
        mut event: E,
        bytes: Vec<u8>,
    ) -> io::Result<Msg> {
        let session = match &event {
            E::SessionUpdated(s) => Some(s.uuid),
            E::ReadOnly(u, _)
            | E::SessionDeleted(u)
            | E::TurnStarted(u, _)
            | E::TurnSteered { session: u, .. }
            | E::AgentEvent(u, _) => Some(*u),
            E::SessionReset(s) => Some(s.session),
            E::Reply {
                result: Ok(R::SessionSnapshot(s)),
                ..
            } => Some(s.session),
            E::Reply {
                result: Ok(R::Older { session, .. }),
                ..
            } => Some(*session),
            _ => None,
        };
        if let Some(uuid) = session {
            if let Some(&owner) = self.session_host.get(&uuid)
                && owner != id
            {
                if id != PRIMARY {
                    return Err(other("Session belongs to another host"));
                }
                return Ok(Msg::Wake);
            }
            match event {
                E::SessionUpdated(_) => {
                    self.session_host.insert(uuid, id);
                }
                E::SessionDeleted(_) => {
                    self.session_host.remove(&uuid);
                }
                _ => {}
            }
        }
        let client = self.clients.get_mut(&id).unwrap();
        if !client.ids.translate(&mut event, &mut self.terminal) {
            return Ok(Msg::Wake);
        }
        client.event(app, runtime, tui, event, bytes)
    }
    pub(super) fn sync(
        &mut self,
        app: &mut App,
        effect: &Effect,
        colors: [Option<[u8; 3]>; 2],
    ) -> io::Result<()> {
        app.mark_focused_read();
        for command in app.take_workspace_commands() {
            use WorkspaceCommand as W;
            let id = match &command {
                W::CreateSession { host, uuid, .. } => {
                    let Some(id) = self.id(host.as_deref()) else {
                        continue;
                    };
                    if self
                        .session_host
                        .get(uuid)
                        .is_some_and(|owner| *owner != id)
                    {
                        return Err(other("Duplicate session UUID"));
                    }
                    self.session_host.insert(*uuid, id);
                    id
                }
                W::PrepareCheckout { session }
                | W::DeleteSession { session }
                | W::SetTitle { session, .. }
                | W::PromoteSession { session }
                | W::SetStage { session, .. }
                | W::SetBackend { session, .. }
                | W::MoveSession { session, .. }
                | W::SetLink { session, .. }
                | W::MarkRead { session, .. }
                | W::Submit { session, .. } => {
                    let Some(&id) = self.session_host.get(session) else {
                        continue;
                    };
                    id
                }
            };
            self.clients.get_mut(&id).unwrap().command(command)?;
        }
        for &id in &self.ready {
            let client = self.clients.get_mut(&id).unwrap();
            if client.colors != Some(colors) {
                client.colors = Some(colors);
                client.request(C::TerminalColors(colors), None)?;
            }
            client.sync_view(app, effect)?;
        }
        Ok(())
    }
    pub(super) fn effect(
        &mut self,
        app: &mut App,
        tui: &mut Tui,
        effect: Effect,
        queued: &mut VecDeque<Msg>,
    ) -> io::Result<()> {
        let host = match &effect {
            Effect::Agent(action) => app.sessions()[action.session().index()].host.as_deref(),
            Effect::Open(token, _) => app.open_host(*token),
            Effect::Discover(token) => app.scan_host(*token),
            Effect::Terminal(spec, _) => spec.host.as_deref(),
            Effect::Connect(_, host) => host.as_deref(),
            _ => None,
        };
        if let Some(client) = self.get(host) {
            return client.effect(app, tui, effect);
        }
        let error = "Host is not connected".to_owned();
        match effect {
            Effect::Open(token, _) => queued.push_back(Msg::Resolved(token, Err(error))),
            Effect::Discover(token) => queued.push_back(Msg::Discovered(token, vec![])),
            _ => app.notify(error),
        }
        Ok(())
    }
    pub(super) fn sync_terminals(&mut self, app: &App, tui: &mut Tui) -> io::Result<()> {
        for client in self.clients.values_mut() {
            client.sync_terminals(app, tui)?
        }
        Ok(())
    }
    pub(super) fn input(&mut self, batch: &mut Vec<TerminalCommand>) -> io::Result<()> {
        let mut groups = HashMap::<HostKey, Vec<TerminalCommand>>::new();
        for mut command in batch.drain(..) {
            let (TerminalCommand::Write(tid, _) | TerminalCommand::Resize(tid, _)) = &mut command;
            if let Some((id, wire)) = self
                .clients
                .iter()
                .find_map(|(&id, c)| Some((id, *c.ids.wire.get(tid)?)))
            {
                *tid = wire;
                groups.entry(id).or_default().push(command);
            }
        }
        for (id, mut group) in groups {
            self.clients
                .get_mut(&id)
                .unwrap()
                .terminal_batch(&mut group)?
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn terminal_numbers_are_private_even_after_exit() {
        let mut next = 0;
        let mut a = TerminalIds::default();
        let mut b = TerminalIds::default();
        let first = a.assign(1, &mut next);
        let second = b.assign(1, &mut next);
        assert_ne!(first, second);
        assert_eq!(b.assign(1, &mut next), second);
        assert_eq!(a.wire[&first], 1);
        assert_eq!(b.wire[&second], 1);
        let mut exit = E::TerminalExited {
            id: 1,
            seq: 1,
            status: None,
        };
        assert!(b.translate(&mut exit, &mut next));
        assert!(matches!(exit,E::TerminalExited{id,..} if id==second));
        assert!(b.wire.is_empty() && b.local.is_empty());
        assert_ne!(b.assign(1, &mut next), second);
        assert_eq!(a.assign(1, &mut next), first);
    }

    #[test]
    fn focus_subscriptions_and_pending_replies_belong_to_one_connection() {
        let mut runtime = config::Source::Bundled
            .load_as(naive_runtime::Role::Client)
            .unwrap()
            .runtime;
        runtime.attach_bridge().unwrap();
        let mut tui = Tui::new(mpsc::channel(1).1);
        let mut app = App::default();
        app.open("/here".into());
        let local = app.current().unwrap().uuid;
        let (primary, _local_rx) = Client::new(mpsc::unbounded_channel().0);
        let mut pool = Pool::new(primary, &app);
        let (mut remote, _remote_rx) = Client::new(mpsc::unbounded_channel().0);
        remote.host = Some("studio".into());
        pool.names.insert("studio".into(), 1);
        pool.clients.insert(1, remote);
        pool.ready.insert(1);
        pool.sync(&mut app, &Effect::None, [None; 2]).unwrap();
        assert_eq!(pool.primary().focus, Some(local));
        let mut daemon = App::default();
        daemon.open("/there".into());
        let summary = SessionSummary::from_session(daemon.workspace(), daemon.current().unwrap());
        let far = summary.uuid;
        pool.event(
            1,
            &mut app,
            &mut runtime,
            &mut tui,
            E::SessionUpdated(Box::new(summary)),
            vec![],
        )
        .unwrap();
        let id = app.session_by_uuid(far).unwrap();
        app.dispatch(Command::Focus(id));
        pool.sync(&mut app, &Effect::None, [None; 2]).unwrap();
        assert_eq!(pool.primary().focus, None);
        assert_eq!(pool.clients[&1].focus, Some(far));
        assert!(!pool.primary().subscriptions.contains(&far));
        assert_eq!(pool.clients[&1].subscriptions, HashSet::from([far]));
        assert!(
            pool.event(
                1,
                &mut app,
                &mut runtime,
                &mut tui,
                E::SessionDeleted(local),
                vec![]
            )
            .is_err()
        );
        let spoof = SessionSummary::from_session(
            app.workspace(),
            app.workspace()
                .get(app.session_by_uuid(local).unwrap())
                .unwrap(),
        );
        assert!(
            pool.event(
                1,
                &mut app,
                &mut runtime,
                &mut tui,
                E::SessionUpdated(Box::new(spoof)),
                vec![]
            )
            .is_err()
        );
        let mut queue = VecDeque::new();
        pool.primary().pending.insert(51, Pending::Open(11));
        let remote = pool.get(Some("studio")).unwrap();
        remote.pending.insert(51, Pending::Open(12));
        remote.pending.insert(52, Pending::Discover(13));
        pool.detach(1, &mut app, &mut runtime, &mut tui, &mut queue, None)
            .unwrap();
        assert!(
            queue
                .iter()
                .any(|msg| matches!(msg, Msg::Resolved(12, Err(_))))
        );
        assert!(
            queue
                .iter()
                .any(|msg| matches!(msg,Msg::Discovered(13,paths) if paths.is_empty()))
        );
        assert!(matches!(pool.primary().pending[&51], Pending::Open(11)));
        assert_eq!(app.current().unwrap().uuid, local);
        assert!(app.session_by_uuid(far).is_none());
    }
}
