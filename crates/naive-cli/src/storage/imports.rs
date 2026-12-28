use super::*;
use naive_backend::{Event as Backend, Host, Provider};
use naive_client::Session;
use naive_store::SyncTail;
use std::collections::HashSet;
use tokio::{
    task::JoinSet,
    time::{Instant, timeout},
};

const PAGE: usize = 32;
const CADENCE: Duration = Duration::from_secs(2);

type Candidate = (Uuid, String, Backfill);
type Page = (Vec<HistoricalTurn>, Option<String>);
type Appended = (Vec<Turn>, usize, i64);

pub enum Work {
    Pick(HashSet<Uuid>, HashSet<String>),
    Align(Candidate, Option<ConversationRef>, Page),
    Save(Candidate, ConversationRef, Vec<Turn>, Option<HistoryCursor>),
    Start(SessionId, Uuid, ConversationRef),
    Append(SessionId, SyncTail, Vec<HistoricalTurn>),
}

pub enum Event {
    Tick,
    Picked(Option<Candidate>),
    Read(Candidate, Option<ConversationRef>, Result<Page, String>),
    Aligned(Candidate, Option<Page>),
    Saved(Uuid, bool),
    Started(SessionId, Result<SyncTail, String>),
    Fetched(SessionId, SyncTail, Result<Vec<HistoricalTurn>, String>),
    Finished(SessionId, Result<Appended, String>),
}

impl Work {
    pub async fn run(self, store: &mut Store) -> Event {
        match self {
            Self::Pick(skip, offline) => Event::Picked(
                store
                    .next_backfill(&skip, &offline)
                    .await
                    .unwrap_or_default(),
            ),
            Self::Align(candidate, head, (mut turns, older)) => {
                let idle = matches!(
                    store
                        .trim_native(candidate.0, head.as_ref(), &mut turns)
                        .await,
                    Ok(false)
                );
                Event::Aligned(candidate, idle.then_some((turns, older)))
            }
            Self::Save((uuid, raw, b), thread, turns, cursor) => Event::Saved(
                uuid,
                store
                    .backfill_if_idle(uuid, thread, b.next, cursor, turns, Some(&raw))
                    .await
                    .unwrap_or(false),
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
    disconnected: Option<String>,
}

impl Reader {
    fn new(providers: Vec<Provider>) -> Self {
        let (host, events) = Host::new(providers.into());
        Self {
            host,
            events,
            disconnected: None,
        }
    }

    async fn page(&mut self, action: Action) -> Result<Page, String> {
        let Action::LoadHistory { conversation, .. } = &action else {
            unreachable!()
        };
        let name = conversation.provider.clone();
        if let Err(event) = self.host.send(&name, action)
            && let AgentEvent::History { result, .. } = *event
        {
            return result.map(|turns| (turns, None));
        }
        timeout(Duration::from_secs(65), async {
            while let Some(event) = self.events.recv().await {
                match event {
                    Backend::Agent(AgentEvent::History { result, older, .. }) => {
                        return result.map(|t| (t, older));
                    }
                    Backend::Disconnected(p, reason) if p == name => {
                        self.disconnected = Some(p);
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
                .await?;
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
    reader: Option<Reader>,
    tasks: JoinSet<(Event, Option<Reader>)>,
    next: Instant,
    active: bool,
    cooldown: HashMap<Uuid, Instant>,
    offline: HashSet<String>,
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
            reader: None,
            tasks: JoinSet::new(),
            next: Instant::now() + CADENCE,
            active: false,
            cooldown: HashMap::new(),
            offline: HashSet::new(),
        }
    }

    pub async fn close(&mut self) {
        self.tasks.shutdown().await;
        if let Some(reader) = self.reader.take() {
            let _ = timeout(Duration::from_secs(2), reader.host.shutdown()).await;
        }
    }

    pub async fn next(&mut self) -> io::Result<Event> {
        tokio::select! {
            _ = tokio::time::sleep_until(self.next), if !self.active => Ok(Event::Tick),
            Some(result) = self.tasks.join_next(), if !self.tasks.is_empty() => {
                let (event, reader) = result?;
                if let Some(mut reader) = reader {
                    if let Some(name) = reader.disconnected.take() { self.offline.insert(name); }
                    self.reader = Some(reader);
                }
                Ok(event)
            },
            else => std::future::pending().await
        }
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

    fn defer(&mut self, uuid: Uuid) {
        self.active = false;
        self.cooldown
            .insert(uuid, Instant::now() + Duration::from_secs(60));
    }

    pub fn handle(
        &mut self,
        app: &mut App,
        saves: &Saves,
        loads: &Loads,
        event: Event,
    ) -> Option<Msg> {
        let queue = |work| saves.push(Job::Import(Box::new(work)));
        let available = |uuid| {
            app.session_by_uuid(uuid)
                .and_then(|id| app.workspace().get(id))
                .filter(|s| idle(s, loads))
        };
        match event {
            Event::Tick => {
                self.next = Instant::now() + CADENCE;
                if app.storage_failed() || !loads.pending.is_empty() {
                    return None;
                }
                self.cooldown.retain(|_, until| *until > Instant::now());
                let skip = self
                    .cooldown
                    .keys()
                    .copied()
                    .chain(
                        app.live_sessions()
                            .filter(|s| !idle(s, loads))
                            .map(|s| s.uuid),
                    )
                    .collect();
                self.active = true;
                queue(Work::Pick(skip, self.offline.clone()));
            }
            Event::Picked(None) => {
                self.active = false;
                self.next = Instant::now() + Duration::from_secs(15)
            }
            Event::Picked(Some(candidate)) => {
                let uuid = candidate.0;
                let Some(action) =
                    available(uuid).and_then(|s| backfill_request(s, &candidate.2, PAGE))
                else {
                    self.defer(uuid);
                    return None;
                };
                let Action::LoadHistory {
                    conversation,
                    cursor,
                    ..
                } = &action
                else {
                    unreachable!()
                };
                if app.history_available(&conversation.provider).is_err()
                    || !self
                        .providers
                        .iter()
                        .any(|p| p.name == conversation.provider)
                {
                    self.offline.insert(conversation.provider.clone());
                    self.defer(uuid);
                    return None;
                }
                let head = cursor.is_none().then(|| conversation.clone());
                let mut reader = self
                    .reader
                    .take()
                    .unwrap_or_else(|| Reader::new(self.providers.clone()));
                self.tasks.spawn(async move {
                    let result = reader.page(action).await;
                    let keep = result.is_ok() || reader.disconnected.is_some();
                    (Event::Read(candidate, head, result), keep.then_some(reader))
                });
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
            Event::Read((uuid, ..), ..)
            | Event::Aligned((uuid, ..), _)
            | Event::Saved(uuid, false) => self.defer(uuid),
            Event::Saved(_, true) => {
                self.active = false;
                self.next = Instant::now() + CADENCE
            }
            Event::Started(id, Ok(tail)) => {
                let s = &app.sessions()[id.index()];
                let directory = s.directory.clone();
                let mut reader = Reader::new(self.providers.clone());
                self.tasks.spawn(async move {
                    let result = reader.fetch(id, directory, &tail).await;
                    (Event::Fetched(id, tail, result), None)
                });
            }
            Event::Fetched(id, tail, Ok(history)) => queue(Work::Append(id, tail, history)),
            Event::Finished(id, Ok((turns, activity, at))) => {
                let count = turns.len();
                app.workspace_mut().set_syncing(id, false);
                app.workspace_mut().append_history(id, turns, activity, at);
                return Some(Msg::HistorySynced(id, Ok(count)));
            }
            Event::Started(id, Err(e))
            | Event::Fetched(id, _, Err(e))
            | Event::Finished(id, Err(e)) => {
                app.workspace_mut().set_syncing(id, false);
                return Some(Msg::HistorySynced(id, Err(e)));
            }
        }
        None
    }
}
