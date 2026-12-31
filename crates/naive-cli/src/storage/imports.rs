use super::*;
use naive_backend::{Event as Backend, Host, Provider};
use naive_client::Session;
use naive_store::SyncTail;
use std::collections::HashSet;
use tokio::{task::JoinSet, time::timeout};

const PAGE: usize = 32;
const READER_IDLE: Duration = Duration::from_secs(30);

type Candidate = (Uuid, String, Backfill);
type Page = (Vec<HistoricalTurn>, Option<String>);
type Appended = (Vec<Turn>, usize, i64);

pub enum Work {
    Locks,
    List,
    Pick(Uuid),
    Align(Candidate, Option<ConversationRef>, Page),
    Save(Candidate, ConversationRef, Vec<Turn>, Option<HistoryCursor>),
    Start(SessionId, Uuid, ConversationRef),
    Append(SessionId, SyncTail, Vec<HistoricalTurn>),
}

pub enum Event {
    Locks(naive_store::Locks),
    Listed(Result<Vec<(Uuid, String)>, String>),
    Picked(Option<Candidate>),
    Unsupported(String),
    Read(Candidate, Option<ConversationRef>, Result<Page, String>),
    Aligned(Candidate, Option<Page>),
    Saved(Result<bool, String>),
    Started(SessionId, Result<SyncTail, String>),
    Fetched(SessionId, SyncTail, Result<Vec<HistoricalTurn>, String>),
    Finished(SessionId, Result<Appended, String>),
}

impl LocalWorkspace {
    pub async fn open_with_locks(dir: &Path) -> io::Result<(Self, Option<naive_store::Locks>)> {
        let mut local = open(dir).await?;
        if !local.app.has_external_locks() {
            return Ok((local, None));
        }
        local.saves.push(Job::Import(Box::new(Work::Locks)));
        if let Some(SyncEvent::Import(event)) = local.synced.recv().await
            && let Event::Locks(locks) = *event
        {
            return Ok((local, Some(locks)));
        }
        Err(io::Error::other("Missing workspace lock handle"))
    }
}

impl Work {
    pub async fn run(self, store: &mut Store) -> Event {
        match self {
            Self::Locks => Event::Locks(store.locks()),
            Self::List => Event::Listed(store.incomplete().await.map_err(|e| e.to_string())),
            Self::Pick(uuid) => match store.backfill_state(uuid).await {
                Ok(state) => Event::Picked(state.map(|(raw, b)| (uuid, raw, b))),
                Err(e) => Event::Saved(Err(e.to_string())),
            },
            Self::Align(candidate, head, (mut turns, older)) => {
                match store
                    .trim_native(candidate.0, head.as_ref(), &mut turns)
                    .await
                {
                    Ok(running) => Event::Aligned(candidate, (!running).then_some((turns, older))),
                    Err(e) => Event::Saved(Err(e.to_string())),
                }
            }
            Self::Save((uuid, raw, b), thread, turns, cursor) => Event::Saved(
                store
                    .backfill_if_idle(uuid, thread, b.next, cursor, turns, Some(&raw))
                    .await
                    .map_err(|e| e.to_string()),
            ),
            Self::Start(id, uuid, thread) => Event::Started(
                id,
                store
                    .sync_tail(uuid, thread)
                    .await
                    .map_err(|e| e.to_string()),
            ),
            Self::Append(id, tail, turns) => Event::Finished(
                id,
                store
                    .append_history(id, tail, turns)
                    .await
                    .map_err(|e| e.to_string()),
            ),
        }
    }
}

struct Reader {
    host: Host,
    events: mpsc::Receiver<Backend>,
    reused: bool,
}

impl Reader {
    fn new(providers: Vec<Provider>) -> Self {
        let (host, events) = Host::new(providers.into());
        Self {
            host,
            events,
            reused: false,
        }
    }

    fn reusable(&mut self) -> bool {
        loop {
            match self.events.try_recv() {
                Ok(Backend::Capabilities(..) | Backend::Options(..)) => {}
                Err(mpsc::error::TryRecvError::Empty) => return true,
                Ok(_) | Err(mpsc::error::TryRecvError::Disconnected) => return false,
            }
        }
    }

    async fn close(self) {
        drop(self.events);
        let _ = timeout(Duration::from_secs(2), self.host.shutdown()).await;
    }

    async fn page(&mut self, action: Action) -> Result<Option<Page>, String> {
        let Action::LoadHistory {
            session,
            directory,
            conversation,
            cursor,
            limit,
            follow,
        } = &action
        else {
            unreachable!()
        };
        let name = conversation.provider.clone();
        if self.reused {
            let attempt = Action::LoadHistory {
                session: *session,
                directory: directory.clone(),
                conversation: conversation.clone(),
                cursor: cursor.clone(),
                limit: *limit,
                follow: *follow,
            };
            if let Ok(page) = self.request(&name, attempt).await {
                return Ok(page);
            }
            let fresh = Self::new(self.host.registry.providers());
            std::mem::replace(self, fresh).close().await;
        }
        self.request(&name, action).await
    }

    async fn request(&mut self, name: &str, action: Action) -> Result<Option<Page>, String> {
        if let Err(event) = self.host.send(name, action)
            && let AgentEvent::History { result, .. } = *event
        {
            return result.map(|turns| Some((turns, None)));
        }
        timeout(Duration::from_secs(65), async {
            while let Some(event) = self.events.recv().await {
                match event {
                    Backend::Agent(AgentEvent::History { result, older, .. }) => {
                        return result.map(|t| Some((t, older)));
                    }
                    Backend::Capabilities(p, caps) if p == name && !caps.history => {
                        return Ok(None);
                    }
                    Backend::Disconnected(p, reason) if p == name => {
                        return Err(reason);
                    }
                    _ => {}
                }
            }
            Err("History provider disconnected".into())
        })
        .await
        .map_err(|_| "History request timed out")?
    }

    async fn fetch(
        &mut self,
        session: SessionId,
        directory: std::path::PathBuf,
        tail: &SyncTail,
    ) -> Result<Vec<HistoricalTurn>, String> {
        let mut cursor = None;
        let mut pages = vec![];
        let mut seen = HashSet::new();
        for _ in 0..64 {
            let (page, older) = self
                .page(Action::LoadHistory {
                    session,
                    directory: directory.clone(),
                    conversation: tail.conversation().clone(),
                    cursor,
                    limit: PAGE,
                    follow: false,
                })
                .await?
                .ok_or_else(|| {
                    format!("{} does not support history", tail.conversation().provider)
                })?;
            let reached = tail.reached(&page);
            pages.push(page);
            if reached || older.is_none() {
                return Ok(pages.into_iter().rev().flatten().collect());
            }
            if !seen.insert(older.clone()) {
                break;
            }
            cursor = older;
        }
        Err("Could not establish a safe overlap within 64 history pages".into())
    }
}

pub struct Imports {
    providers: Vec<Provider>,
    unsupported: HashSet<String>,
    reader: Option<(Reader, tokio::time::Instant)>,
    closing: JoinSet<()>,
    tasks: JoinSet<(Event, Option<Reader>)>,
    requests: HashMap<tokio::task::Id, Option<SessionId>>,
    stop: watch::Sender<()>,
}

fn idle(s: &Session, loads: &Loads) -> bool {
    !s.busy()
        && !s.queued()
        && s.host.is_none()
        && !s.pagination.loading_older
        && s.pagination.history != History::Loading
        && !loads.pending.contains_key(&s.id)
        && !loads.previews.contains_key(&s.id)
}

impl Imports {
    pub fn new(providers: Vec<Provider>) -> Self {
        Self {
            providers,
            unsupported: HashSet::new(),
            reader: None,
            closing: JoinSet::new(),
            tasks: JoinSet::new(),
            requests: HashMap::new(),
            stop: watch::channel(()).0,
        }
    }

    #[cfg(test)]
    pub(super) fn tasks_idle(&self) -> bool {
        self.tasks.is_empty() && self.requests.is_empty()
    }

    fn reader(&mut self) -> Reader {
        if let Some((mut reader, deadline)) = self.reader.take() {
            if deadline > tokio::time::Instant::now() && reader.reusable() {
                reader.reused = true;
                return reader;
            }
            self.closing.spawn(reader.close());
        }
        Reader::new(self.providers.clone())
    }

    fn recycle(&mut self, reader: Reader) {
        if let Some((previous, _)) = self
            .reader
            .replace((reader, tokio::time::Instant::now() + READER_IDLE))
        {
            self.closing.spawn(previous.close());
        }
    }

    fn expire(&mut self) {
        if let Some((reader, _)) = self.reader.take() {
            self.closing.spawn(reader.close());
        }
    }

    pub async fn close(&mut self) {
        self.stop.send_replace(());
        self.expire();
        while let Some(result) = self.tasks.join_next().await {
            if let Ok((_, Some(reader))) = result {
                self.closing.spawn(reader.close());
            }
        }
        while self.closing.join_next().await.is_some() {}
        self.requests.clear();
    }

    pub async fn next(&mut self) -> Event {
        let result = loop {
            let deadline = self.reader.as_ref().map(|(_, deadline)| *deadline);
            tokio::select! {
                Some(result) = self.tasks.join_next_with_id(), if !self.tasks.is_empty() => break result,
                _ = tokio::time::sleep_until(deadline.unwrap_or_else(tokio::time::Instant::now)), if deadline.is_some() => self.expire(),
                _ = self.closing.join_next(), if !self.closing.is_empty() => {},
                else => return std::future::pending().await,
            }
        };
        match result {
            Ok((id, (event, reader))) => {
                if let Some(reader) = reader {
                    self.recycle(reader);
                }
                self.requests.remove(&id);
                event
            }
            Err(e) => {
                let reason = format!("History reader failed: {e}");
                match self.requests.remove(&e.id()).flatten() {
                    Some(id) => Event::Finished(id, Err(reason)),
                    None => Event::Saved(Err(reason)),
                }
            }
        }
    }

    pub fn backfill(
        &self,
        app: &App,
        saves: &Saves,
        loads: &Loads,
        id: Option<SessionId>,
    ) -> Option<Msg> {
        if app.storage_failed() {
            return Some(Msg::Backfilled(Err(
                "Local history storage is unavailable".into()
            )));
        }
        let work = if let Some(id) = id {
            let Some(s) = app.workspace().get(id).filter(|s| idle(s, loads)) else {
                return Some(Msg::Backfilled(Ok(false)));
            };
            Work::Pick(s.uuid)
        } else {
            Work::List
        };
        saves.push(Job::Import(Box::new(work)));
        None
    }

    pub fn sync(&self, app: &mut App, saves: &Saves, id: SessionId) -> Result<(), String> {
        let conversation = app.begin_sync(id)?;
        saves.queue(app);
        saves.push(Job::Import(Box::new(Work::Start(
            id,
            app.sessions()[id.index()].uuid,
            conversation,
        ))));
        Ok(())
    }

    pub fn handle(
        &mut self,
        app: &mut App,
        saves: &Saves,
        loads: &Loads,
        event: Event,
    ) -> Option<Msg> {
        if app.storage_failed() {
            return None;
        }
        let queue = |work| saves.push(Job::Import(Box::new(work)));
        let available = |uuid| {
            app.session_by_uuid(uuid)
                .and_then(|id| app.workspace().get(id))
                .filter(|s| idle(s, loads))
        };
        let supported = |provider: &str| {
            self.providers.iter().any(|p| p.name == provider)
                && !self.unsupported.contains(provider)
        };
        match event {
            Event::Locks(_) => return None,
            Event::Unsupported(provider) => {
                self.unsupported.insert(provider);
                return Some(Msg::Backfilled(Ok(false)));
            }
            Event::Listed(mut result) => {
                if let Ok(rows) = &mut result {
                    rows.retain(|(_, provider)| supported(provider));
                }
                return Some(Msg::Incomplete(result));
            }
            Event::Picked(None) => return Some(Msg::Backfilled(Ok(false))),
            Event::Picked(Some(candidate)) => {
                let Some(s) = available(candidate.0) else {
                    return Some(Msg::Backfilled(Ok(false)));
                };
                let Some(action) = backfill_request(s, &candidate.2, PAGE) else {
                    return Some(Msg::Backfilled(Err("Invalid history cursor".into())));
                };
                let Action::LoadHistory {
                    conversation,
                    cursor,
                    ..
                } = &action
                else {
                    unreachable!()
                };
                if !supported(&conversation.provider) {
                    return Some(Msg::Backfilled(Ok(false)));
                }
                if let Err(e) = app.history_available(&conversation.provider) {
                    return Some(Msg::Backfilled(Err(e)));
                }
                let provider = conversation.provider.clone();
                let head = cursor.is_none().then(|| conversation.clone());
                let mut reader = self.reader();
                let mut stop = self.stop.subscribe();
                let task = self.tasks.spawn(async move {
                    let result = tokio::select! {
                        result=reader.page(action)=>result,
                        _=stop.changed()=>Err("History import cancelled".into()),
                    };
                    let event = match result {
                        Ok(Some(page)) => {
                            return (Event::Read(candidate, head, Ok(page)), Some(reader));
                        }
                        Ok(None) => Event::Unsupported(provider),
                        Err(reason) => Event::Read(candidate, head, Err(reason)),
                    };
                    reader.close().await;
                    (event, None)
                });
                self.requests.insert(task.id(), None);
            }
            Event::Read(candidate, head, Ok(page)) if available(candidate.0).is_some() => {
                queue(Work::Align(candidate, head, page))
            }
            Event::Aligned(candidate, Some((history, older)))
                if let Some(s) = available(candidate.0)
                    && let Some(thread) = candidate.2.cursor.conversation(s) =>
            {
                let mut candidate = candidate;
                let cursor = std::mem::take(&mut candidate.2.cursor);
                let (turns, cursor) = s.backfill_page(cursor, history, older);
                queue(Work::Save(candidate, thread.clone(), turns, cursor));
            }
            Event::Read(_, _, Err(e)) => return Some(Msg::Backfilled(Err(e))),
            Event::Read(..) | Event::Aligned(..) => return Some(Msg::Backfilled(Ok(false))),
            Event::Saved(result) => return Some(Msg::Backfilled(result)),
            Event::Started(id, Ok(tail)) => {
                let directory = app.sessions()[id.index()].directory.clone();
                let mut reader = self.reader();
                let mut stop = self.stop.subscribe();
                let task = self.tasks.spawn(async move {
                    let result = tokio::select! {
                        result=reader.fetch(id,directory,&tail)=>result,
                        _=stop.changed()=>Err("History sync cancelled".into()),
                    };
                    let reader = if result.is_ok() {
                        Some(reader)
                    } else {
                        reader.close().await;
                        None
                    };
                    (Event::Fetched(id, tail, result), reader)
                });
                self.requests.insert(task.id(), Some(id));
            }
            Event::Fetched(id, tail, Ok(history)) => queue(Work::Append(id, tail, history)),
            Event::Finished(id, Ok((turns, activity, at))) => {
                let count = turns.len();
                app.workspace_mut().append_history(id, turns, activity, at);
                return Some(Msg::HistorySynced(id, Ok(count)));
            }
            Event::Started(id, Err(e))
            | Event::Fetched(id, _, Err(e))
            | Event::Finished(id, Err(e)) => {
                return Some(Msg::HistorySynced(id, Err(e)));
            }
        }
        None
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_backend_metadata_may_be_pending_on_an_idle_reader() {
        let (tx, events) = mpsc::channel(4);
        let mut reader = Reader::new(vec![]);
        reader.events = events;
        tx.try_send(Backend::Capabilities(
            "sample".into(),
            naive_client::Capabilities {
                history: true,
                interrupt: false,
                steer: false,
                respond: false,
            },
        ))
        .unwrap();
        tx.try_send(Backend::Options("sample".into(), vec![]))
            .unwrap();
        assert!(reader.reusable());
        assert!(reader.events.is_empty());

        let session = App::default().workspace_mut().create("/work".into());
        tx.try_send(Backend::Agent(AgentEvent::History {
            session,
            conversation: ConversationRef {
                provider: "sample".into(),
                native_id: "stale".into(),
            },
            result: Ok(vec![]),
            older: None,
        }))
        .unwrap();
        assert!(!reader.reusable());
        tx.try_send(Backend::Disconnected("sample".into(), "lost".into()))
            .unwrap();
        assert!(!reader.reusable());
        drop(tx);
        assert!(!reader.reusable());
    }

    #[tokio::test]
    async fn history_pages_reuse_a_worker_until_expiry_or_close() {
        let dir = tempfile::tempdir().unwrap();
        std::fs::write(
            dir.path().join("sample.lua"),
            r#"
            return { capabilities = { history = true }, connect = function()
                local pages, publish = 0, nil
                return {
                    submit = function() end,
                    options = function(callback) publish = callback end,
                    history = function(_, done)
                        pages = pages + 1
                        if pages == 4 then error("worker stopped") end
                        done({}, nil, tostring(pages))
                        naive.after(1, function() publish({}) end)
                    end,
                }
            end }
        "#,
        )
        .unwrap();
        let provider = serde_json::from_value(serde_json::json!({
            "name":"sample","module":"sample","path":dir.path().join("?.lua"),"dirs":[],"flags":{}
        }))
        .unwrap();
        let mut imports = Imports::new(vec![provider]);
        let LocalWorkspace {
            mut app,
            saves,
            writer,
            ..
        } = open(dir.path()).await.unwrap();
        let mut record = naive_core::Record::new();
        record.conversation = Some(ConversationRef {
            provider: "sample".into(),
            native_id: "thread".into(),
        });
        let session = app.workspace_mut().restore(dir.path().into(), record);
        let uuid = app.sessions()[session.index()].uuid;
        for (index, expected) in ["1", "2", "3", "1", "2", "1"].into_iter().enumerate() {
            let backfill = Backfill {
                cursor: HistoryCursor::default(),
                next: 0,
                native: vec![],
            };
            let event = Event::Picked(Some((uuid, String::new(), backfill)));
            assert!(
                imports
                    .handle(&mut app, &saves, &Loads::default(), event)
                    .is_none()
            );
            let Event::Read(_, _, Ok((_, cursor))) =
                timeout(Duration::from_secs(5), imports.next())
                    .await
                    .unwrap()
            else {
                panic!("missing history page");
            };
            assert_eq!(cursor.as_deref(), Some(expected));
            let (reader, _) = imports.reader.as_ref().unwrap();
            timeout(Duration::from_secs(5), async {
                while reader.events.is_empty() {
                    tokio::time::sleep(Duration::from_millis(1)).await;
                }
            })
            .await
            .unwrap();
            if index == 4 {
                imports.reader.as_mut().unwrap().1 = tokio::time::Instant::now();
                assert!(
                    timeout(Duration::from_millis(50), imports.next())
                        .await
                        .is_err()
                );
                assert!(imports.reader.is_none());
            }
        }
        imports.close().await;
        drop(saves);
        writer.await.unwrap().unwrap();
        assert!(imports.reader.is_none() && imports.closing.is_empty() && imports.tasks_idle());
    }

    #[tokio::test]
    async fn failed_reader_is_reported_without_stopping_the_workspace() {
        let mut imports = Imports::new(vec![]);
        let task = imports.tasks.spawn(async { panic!("broken reader") });
        imports.requests.insert(task.id(), None);
        let Event::Saved(Err(reason)) = imports.next().await else {
            panic!("missing error")
        };
        assert!(reason.contains("broken reader"));
        assert!(imports.tasks_idle());
        let mut stop = imports.stop.subscribe();
        imports.tasks.spawn(async move {
            stop.changed().await.unwrap();
            (Event::Saved(Ok(false)), None)
        });
        imports.close().await;
        assert!(imports.tasks_idle());
    }
}
