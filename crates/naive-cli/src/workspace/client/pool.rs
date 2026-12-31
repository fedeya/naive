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
            E::Window { message, .. } => {
                let Some(id) = message.get_mut("terminal") else {
                    return false;
                };
                let Some(local) = id.as_u64().and_then(|wire| self.local.get(&wire)) else {
                    return false;
                };
                *id = (*local).into();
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
struct RemoteClient {
    name: String,
    client: Client,
    ready: bool,
}

pub(super) struct Pool {
    primary: Client,
    remotes: HashMap<HostKey, RemoteClient>,
    names: HashMap<String, HostKey>,
    tasks: HashMap<HostKey, tokio::task::JoinHandle<()>>,
    session_host: HashMap<Uuid, HostKey>,
    drafts: HashMap<String, HashMap<Uuid, String>>,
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
            drafts: HashMap::new(),
            primary,
            remotes: HashMap::new(),
            tasks: HashMap::new(),
            session_host: app.live_sessions().map(|s| (s.uuid, PRIMARY)).collect(),
            next: 0,
            terminal: 0,
        }
    }
    pub(super) fn primary(&mut self) -> &mut Client {
        &mut self.primary
    }
    pub(super) fn contains(&self, id: HostKey) -> bool {
        id == PRIMARY || self.remotes.contains_key(&id)
    }
    pub(super) fn id(&self, host: Option<&str>) -> Option<HostKey> {
        match host {
            None => Some(PRIMARY),
            Some(host) => self.names.get(host).copied(),
        }
    }
    pub(super) fn get(&mut self, host: Option<&str>) -> Option<&mut Client> {
        let Some(name) = host else {
            return Some(&mut self.primary);
        };
        let remote = self.remotes.get_mut(self.names.get(name)?)?;
        remote.ready.then_some(&mut remote.client)
    }

    fn connection(&mut self, id: HostKey) -> io::Result<(&mut Client, &mut u64)> {
        let client = if id == PRIMARY {
            &mut self.primary
        } else {
            &mut self
                .remotes
                .get_mut(&id)
                .ok_or_else(|| other("Host is not connected"))?
                .client
        };
        Ok((client, &mut self.terminal))
    }

    pub(super) fn connect(
        &mut self,
        name: String,
        target: serde_json::Value,
        incoming: stream::Sender,
    ) {
        if self.names.contains_key(&name) {
            return;
        }
        self.next += 1;
        let id = self.next;
        let (mut client, rx) = Client::new(self.primary().terminals.clone());
        self.names.insert(name.clone(), id);
        client.host = Some(name.clone());
        self.remotes.insert(
            id,
            RemoteClient {
                name,
                client,
                ready: false,
            },
        );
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
        let Ok((client, next)) = self.connection(id) else {
            return;
        };
        t.id = client.ids.assign(t.id, next);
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
            mut backends,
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
        let remote = self
            .remotes
            .get_mut(&id)
            .ok_or_else(|| other("Unknown remote host"))?;
        let host = &remote.name;
        let client = &mut remote.client;
        backends.extend(default_backend.iter().cloned());
        backends.extend(providers.iter().map(|p| p.name.clone()));
        runtime.host_providers(host, backends).map_err(other)?;
        app.remote_default(host, default_backend);
        for p in providers {
            client.provider(runtime, app, p)
        }
        client.drafts = self.drafts.remove(host).unwrap_or_default();
        for s in sessions {
            self.session_host.insert(s.uuid, id);
            client.summary(app, s);
        }
        if storage_failed {
            app.notify("Remote workspace storage failed".into())
        }
        remote.ready = true;
        for mut t in terminals {
            t.id = client.ids.assign(t.id, &mut self.terminal);
            register(app, tui, t, Some(host.clone()));
        }
        runtime.projection_changed();
        runtime
            .host_changed(host, Some(&host_label), None)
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
        let Some(RemoteClient { client, name, .. }) = self.remotes.remove(&id) else {
            return Ok(());
        };
        if let Some(task) = self.tasks.remove(&id) {
            task.abort()
        }
        if self.names.get(&name) == Some(&id) {
            self.names.remove(&name);
        }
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

        self.session_host.retain(|_, owner| *owner != id);
        app.remove_providers(&name);

        for pending in client.pending.into_values() {
            match pending {
                Pending::Submit(run) => app.workspace_mut().withdraw_submission(run),
                Pending::Steer(run, saved) => {
                    let ws = app.workspace_mut();
                    if let Some(item) = saved.map(|p| *p).or_else(|| ws.take_steer(run)) {
                        ws.resolve_steer(run, item, false)
                    }
                }
                Pending::Discover(token) => queued.push_back(Msg::Discovered(token, vec![])),
                Pending::Open(token) => {
                    queued.push_back(Msg::Resolved(token, Err(format!("{name} disconnected"))))
                }
                _ => {}
            }
        }
        let mut drafts = client.drafts;
        for session in sessions {
            let s = &app.sessions()[session.index()];
            if !s.draft.is_empty() {
                drafts.insert(s.uuid, s.draft.clone());
            }
            app.forget(session);
        }
        if !drafts.is_empty() {
            self.drafts.insert(name.clone(), drafts);
        }
        if focused {
            runtime.enqueue(app.focus_recent());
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
        let (client, next) = self.connection(id)?;
        if !client.ids.translate(&mut event, next) {
            if let E::Window { token, .. } = event {
                client.request(
                    C::WindowResult {
                        token,
                        accepted: false,
                    },
                    None,
                )?;
            }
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
            self.connection(id)?.0.command(command)?;
        }
        for client in std::iter::once(&mut self.primary).chain(
            self.remotes
                .values_mut()
                .filter(|r| r.ready)
                .map(|r| &mut r.client),
        ) {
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
            Effect::CloseTerminal(id) => {
                let Some(term) = app
                    .terminals()
                    .iter()
                    .find(|t| t.resource == ResourceId::Terminal(*id))
                else {
                    return Ok(());
                };
                term.spec.host.as_deref()
            }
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
        for client in std::iter::once(&mut self.primary)
            .chain(self.remotes.values_mut().map(|r| &mut r.client))
        {
            client.sync_terminals(app, tui)?
        }
        Ok(())
    }
    pub(super) fn input(&mut self, batch: &mut Vec<TerminalCommand>) -> io::Result<()> {
        let mut groups = HashMap::<HostKey, Vec<TerminalCommand>>::new();
        for mut command in batch.drain(..) {
            let (TerminalCommand::Write(tid, _) | TerminalCommand::Resize(tid, _)) = &mut command;
            if let Some((id, wire)) = self
                .primary
                .ids
                .wire
                .get(tid)
                .map(|&wire| (PRIMARY, wire))
                .or_else(|| {
                    self.remotes
                        .iter()
                        .find_map(|(&id, r)| Some((id, *r.client.ids.wire.get(tid)?)))
                })
            {
                *tid = wire;
                groups.entry(id).or_default().push(command);
            }
        }
        for (id, mut group) in groups {
            self.connection(id)?.0.terminal_batch(&mut group)?
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[tokio::test]
    async fn duplicate_connect_preserves_the_active_generation() {
        let mut app = App::default();
        let (primary, _) = Client::new(mpsc::unbounded_channel().0);
        let mut pool = Pool::new(primary, &app);
        let (tx, _rx) = mpsc::channel(4);
        let connect =
            |pool: &mut Pool| pool.connect("studio".into(), serde_json::Value::Null, tx.clone());
        connect(&mut pool);
        let first = pool.id(Some("studio")).unwrap();
        connect(&mut pool);
        assert_eq!(pool.id(Some("studio")), Some(first));
        let mut runtime = config::Source::Bundled
            .load_as(naive_runtime::Role::Client)
            .unwrap()
            .runtime;
        runtime.attach_bridge().unwrap();
        let mut tui = Tui::new(mpsc::channel(1).1);
        let mut queue = VecDeque::new();
        pool.detach(first, &mut app, &mut runtime, &mut tui, &mut queue, None)
            .unwrap();
        connect(&mut pool);
        let second = pool.id(Some("studio")).unwrap();
        assert_ne!(first, second);
        pool.detach(first, &mut app, &mut runtime, &mut tui, &mut queue, None)
            .unwrap();
        assert_eq!(pool.id(Some("studio")), Some(second));
    }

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
        pool.remotes.insert(
            1,
            RemoteClient {
                name: "studio".into(),
                client: remote,
                ready: true,
            },
        );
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
        assert_eq!(pool.remotes[&1].client.focus, Some(far));
        assert!(!pool.primary().subscriptions.contains(&far));
        assert_eq!(pool.remotes[&1].client.subscriptions, HashSet::from([far]));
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

    #[test]
    fn forwarded_window_targets_the_mapped_primary_terminal() {
        let mut next = 0;
        let mut remote = TerminalIds::default();
        let mut primary = TerminalIds::default();
        remote.assign(1, &mut next);
        let local = primary.assign(1, &mut next);
        let mut event = E::Window {
            token: 7,
            message: serde_json::json!({"terminal":1,"window":{"action":"zoom"}}),
        };
        assert!(primary.translate(&mut event, &mut next));
        let E::Window { message, .. } = event else {
            panic!()
        };
        assert_eq!(message["terminal"], local);
    }

    #[test]
    fn reconnect_restores_private_drafts_and_unacknowledged_prompts_only_on_the_same_host() {
        let mut runtime = config::Source::Bundled
            .load_as(naive_runtime::Role::Client)
            .unwrap()
            .runtime;
        runtime.attach_bridge().unwrap();
        let mut tui = Tui::new(mpsc::channel(1).1);
        let mut app = App::default();
        app.record_workspace_commands(true);
        let (primary, _rx) = Client::new(mpsc::unbounded_channel().0);
        let mut pool = Pool::new(primary, &app);
        let mut daemon = App::default();
        daemon.open("/one".into());
        let first = daemon.current().unwrap().uuid;
        daemon.open("/two".into());
        let second = daemon.current().unwrap().uuid;
        let mut queue = VecDeque::new();
        for (id, host) in [(1, "studio"), (2, "other"), (3, "studio")] {
            let (mut remote, _remote_rx) = Client::new(mpsc::unbounded_channel().0);
            remote.host = Some(host.into());
            pool.names.insert(host.into(), id);
            pool.remotes.insert(
                id,
                RemoteClient {
                    name: host.into(),
                    client: remote,
                    ready: false,
                },
            );
            let welcome = R::Welcome {
                sessions: daemon
                    .live_sessions()
                    .map(|s| SessionSummary::from_session(daemon.workspace(), s))
                    .collect(),
                terminals: vec![],
                providers: vec![],
                host_label: host.into(),
                default_backend: None,
                backends: vec![],
                storage_failed: false,
                version: naive_protocol::VERSION,
                daemon_id: Uuid::now_v7(),
                capabilities: naive_protocol::WorkspaceCapabilities {
                    remote: true,
                    ..Default::default()
                },
            };
            pool.mount(id, welcome, &mut app, &mut runtime, &mut tui)
                .unwrap();
            let a = app.session_by_uuid(first).unwrap();
            let b = app.session_by_uuid(second).unwrap();
            if id == 1 {
                app.edit_draft(a, "private".into());
                let effect = app.submit_shared(b, "pending".into(), None);
                pool.sync(&mut app, &effect, [None; 2]).unwrap();
                assert!(
                    pool.remotes[&id]
                        .client
                        .pending
                        .values()
                        .any(|p| matches!(p, Pending::Submit(_)))
                );
                app.edit_draft(b, "next".into());
            } else {
                assert_eq!(
                    app.sessions()[a.index()].draft,
                    if id == 2 { "" } else { "private" }
                );
                assert_eq!(
                    app.sessions()[b.index()].draft,
                    if id == 2 { "" } else { "pending\n\nnext" }
                );
                assert!(app.take_workspace_commands().is_empty());
            }
            pool.detach(id, &mut app, &mut runtime, &mut tui, &mut queue, None)
                .unwrap();
        }
    }

    #[test]
    fn failed_attach_can_be_retried_after_hiding_the_window() {
        let mut runtime = config::Source::Bundled
            .load_as(naive_runtime::Role::Client)
            .unwrap()
            .runtime;
        let mut tui = Tui::new(mpsc::channel(1).1);
        let mut app = App::default();
        app.open("/one".into());
        let (mut client, mut rx) = Client::new(mpsc::unbounded_channel().0);
        client.host = Some("studio".into());
        let id = client.ids.assign(7, &mut 0);
        app.register_terminal(
            id,
            TerminalSpec {
                host: client.host.clone(),
                cwd: "/one".into(),
                argv: vec![],
            },
        );
        let layout = app
            .mount_group(
                ResourceId::Terminal(id),
                "shell".into(),
                String::new(),
                None,
                naive_client::Bounds {
                    width: 80,
                    height: 24,
                    ..Default::default()
                },
                Default::default(),
            )
            .unwrap();
        let show = |app: &mut App| app.reconcile_focus(std::iter::once(layout));
        show(&mut app);
        client.sync_terminals(&app, &mut tui).unwrap();
        rx.try_recv().unwrap();
        client
            .event(
                &mut app,
                &mut runtime,
                &mut tui,
                E::Reply {
                    id: client.next,
                    result: Err("gone".into()),
                },
                vec![],
            )
            .unwrap();
        assert!(!client.viewing.contains(&id));
        client.sync_terminals(&app, &mut tui).unwrap();
        assert!(rx.is_empty());
        app.reconcile_focus(std::iter::empty());
        client.sync_terminals(&app, &mut tui).unwrap();
        show(&mut app);
        client.sync_terminals(&app, &mut tui).unwrap();
        assert_eq!(rx.len(), 1);

        let stale = client.next;
        app.reconcile_focus(std::iter::empty());
        client.sync_terminals(&app, &mut tui).unwrap();
        show(&mut app);
        client.sync_terminals(&app, &mut tui).unwrap();
        client
            .event(
                &mut app,
                &mut runtime,
                &mut tui,
                E::Reply {
                    id: stale,
                    result: Err("late failure".into()),
                },
                vec![],
            )
            .unwrap();
        assert!(client.viewing.contains(&id));
        assert!(!client.failed_attach.contains(&id));
    }
}
