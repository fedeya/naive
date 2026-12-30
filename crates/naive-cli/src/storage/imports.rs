use super::*;
use naive_backend::{Event as Backend, Host, Provider};
use naive_client::Session;
use naive_store::SyncTail;
use std::collections::HashSet;
use tokio::{task::JoinSet, time::timeout};

const PAGE: usize = 32;

type Candidate = (Uuid, String, Backfill);
type Page = (Vec<HistoricalTurn>, Option<String>);
type Appended = (Vec<Turn>, usize, i64);

pub enum Work {
    List,
    Pick(Uuid),
    Align(Candidate, Option<ConversationRef>, Page),
    Save(Candidate, ConversationRef, Vec<Turn>, Option<HistoryCursor>),
    Start(SessionId, Uuid, ConversationRef),
    Append(SessionId, SyncTail, Vec<HistoricalTurn>),
}

pub enum Event {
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

impl Work {
    pub async fn run(self, store: &mut Store) -> Event {
        match self {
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
}

impl Reader {
    fn new(providers: Vec<Provider>) -> Self {
        let (host, events) = Host::new(providers.into());
        Self { host, events }
    }

    async fn close(self) {
        drop(self.events);
        let _ = timeout(Duration::from_secs(2), self.host.shutdown()).await;
    }

    async fn page(&mut self, action: Action) -> Result<Option<Page>, String> {
        let Action::LoadHistory { conversation, .. } = &action else {
            unreachable!()
        };
        let name = conversation.provider.clone();
        if let Err(event) = self.host.send(&name, action)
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
    tasks: JoinSet<Event>,
    requests: HashMap<tokio::task::Id, Option<SessionId>>,
    stop: watch::Sender<()>,
}

fn idle(s: &Session, loads: &Loads) -> bool {
    !s.busy()
        && !s.queued()
        && s.host.is_none()
        && !s.loading_older
        && s.history != History::Loading
        && !loads.pending.contains_key(&s.id)
        && !loads.previews.contains_key(&s.id)
}

impl Imports {
    pub fn new(providers: Vec<Provider>) -> Self {
        Self {
            providers,
            unsupported: HashSet::new(),
            tasks: JoinSet::new(),
            requests: HashMap::new(),
            stop: watch::channel(()).0,
        }
    }

    #[cfg(test)]
    pub(super) fn tasks_idle(&self) -> bool {
        self.tasks.is_empty() && self.requests.is_empty()
    }

    pub async fn close(&mut self) {
        self.stop.send_replace(());
        while self.tasks.join_next().await.is_some() {}
        self.requests.clear();
    }

    pub async fn next(&mut self) -> Event {
        let Some(result) = self.tasks.join_next_with_id().await else {
            return std::future::pending().await;
        };
        match result {
            Ok((id, event)) => {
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
                let mut reader = Reader::new(self.providers.clone());
                let mut stop = self.stop.subscribe();
                let task = self.tasks.spawn(async move {
                    let result = tokio::select! {
                        result=reader.page(action)=>result,
                        _=stop.changed()=>Err("History import cancelled".into()),
                    };
                    reader.close().await;
                    match result {
                        Ok(None) => Event::Unsupported(provider),
                        Ok(Some(page)) => Event::Read(candidate, head, Ok(page)),
                        Err(reason) => Event::Read(candidate, head, Err(reason)),
                    }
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
                let mut reader = Reader::new(self.providers.clone());
                let mut stop = self.stop.subscribe();
                let task = self.tasks.spawn(async move {
                    let result = tokio::select! {
                        result=reader.fetch(id,directory,&tail)=>result,
                        _=stop.changed()=>Err("History sync cancelled".into()),
                    };
                    reader.close().await;
                    Event::Fetched(id, tail, result)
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
            Event::Saved(Ok(false))
        });
        imports.close().await;
        assert!(imports.tasks_idle());
    }
}
