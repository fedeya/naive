//! Coalesce metadata edits between ordered history operations on one connection.
use std::{collections::HashMap, io, path::Path, sync::Mutex, time::Duration};

use naive_client::{
    Action, AgentEvent, App, Change, Command, ConversationRef, Edits, HistoricalTurn, History,
    HistoryCursor, Msg, NewRelation, RunId, SaveTracker, SessionId, Status, StoredPage, Turn,
    TurnRelation, Uuid,
};
use naive_core::PageFailure;
use naive_store::{Backfill, Boundary, Orphan, Store};
use tokio::{
    sync::{mpsc, watch},
    task::JoinHandle,
};

#[cfg(test)]
use naive_core::SavedState;
mod imports;
pub use imports::Imports;

struct Snapshot {
    revision: u64,
    edits: Edits,
    changes: Vec<Boundary>,
}

struct Read {
    uuid: Uuid,
    session: SessionId,
    before: i64,
    limit: usize,
    follow: bool,
    recover: bool,
    recovered: Option<(usize, i64)>,
}

enum Job {
    Import(Box<imports::Work>),
    Save(Snapshot),
    Align(
        Box<Load>,
        Option<ConversationRef>,
        Vec<HistoricalTurn>,
        Option<String>,
    ),
    Recover(Box<Boundary>, Option<Read>),
    Read(Read),
    Relate(Uuid, NewRelation),
    Backfill {
        uuid: Uuid,
        conversation: ConversationRef,
        next: i64,
        cursor: Option<HistoryCursor>,
        turns: Vec<Turn>,
        reload: Option<Box<Load>>,
    },
}

type Queue = Mutex<Vec<Job>>;
pub enum ReadRoute {
    Provider,
    Queued,
    Failed(Box<StoredPage>),
}

pub struct Saves {
    jobs: watch::Sender<Queue>,
    tracker: std::cell::RefCell<SaveTracker>,
    revision: std::cell::Cell<u64>,
}

impl Saves {
    fn push(&self, job: Job) {
        self.jobs.send_modify(|queue| {
            let jobs = queue.get_mut().unwrap_or_else(|e| e.into_inner());
            if let Some(Job::Save(last)) = jobs.last_mut()
                && last.changes.is_empty()
                && let Job::Save(next) = job
            {
                last.revision = next.revision;
                last.edits.merge(next.edits);
                last.changes = next.changes;
                return;
            }
            jobs.push(job);
        });
    }

    pub fn queue(&self, app: &App) -> u64 {
        self.save(app, vec![])
    }

    fn save(&self, app: &App, changes: Vec<Boundary>) -> u64 {
        let revision = self.revision.get() + 1;
        self.revision.set(revision);
        self.push(Job::Save(Snapshot {
            revision,
            edits: self.tracker.borrow_mut().changes(app),
            changes,
        }));
        revision
    }

    pub fn adopted(&self, app: &App) {
        let changes: Vec<_> = app
            .sessions()
            .iter()
            .filter(|s| s.active_turn().is_some())
            .filter_map(Boundary::capture)
            .collect();
        if !changes.is_empty() {
            self.save(app, changes);
        }
    }

    pub fn record(&self, app: &App, runs: Vec<RunId>) -> u64 {
        let changes = runs
            .into_iter()
            .filter_map(|run| {
                let s = app.workspace().get(run.session)?;
                let turn = s.latest()?;
                if turn.id != run {
                    return None;
                }
                Boundary::capture(s)
            })
            .collect();
        self.save(app, changes)
    }

    pub fn read(&self, app: &App, action: &Action) -> ReadRoute {
        let Action::LoadHistory {
            session,
            limit,
            follow,
            ..
        } = action
        else {
            return ReadRoute::Provider;
        };
        let s = &app.sessions()[session.index()];
        if s.host.is_some() {
            return ReadRoute::Provider;
        }
        if app.storage_failed() {
            if let Some(before) = s.stored_before() {
                return ReadRoute::Failed(Box::new(StoredPage {
                    session: *session,
                    turns: vec![],
                    before: Some(before),
                    join_index: None,
                    recovered: None,
                    failed: Some(PageFailure::Read(
                        "Local history storage is unavailable".into(),
                    )),
                }));
            }
            return ReadRoute::Provider;
        }
        let limit = if *follow { 0 } else { *limit };
        self.queue(app);
        self.push(Job::Read(Read {
            uuid: s.uuid,
            session: *session,
            before: s.stored_before().unwrap_or(i64::MAX),
            recover: !s.pagination.loading_older && s.active_turn().is_none(),
            recovered: None,
            limit,
            follow: *follow,
        }));
        ReadRoute::Queued
    }

    /// Runs after the turn boundaries queued so far, so a relation can name a
    /// turn that has just started.
    pub fn relate(&self, token: Uuid, relation: NewRelation) {
        self.push(Job::Relate(token, relation));
    }

    pub async fn closed(&self) {
        self.jobs.closed().await
    }
}

pub fn boundaries(app: &App, msg: &Msg) -> Vec<RunId> {
    match msg {
        Msg::Agent(AgentEvent::Turn { run, change, .. }) => {
            let Some(s) = app.workspace().get(run.session) else {
                return vec![];
            };
            let run = s.local_run(*run);
            let accepted = match change {
                Change::Started(_) => s
                    .active_turn()
                    .is_some_and(|t| t.id == run && t.status == Status::Sending),
                Change::Joined(..) => !s.busy(),
                Change::Finished(_) => s
                    .active_turn()
                    .is_some_and(|t| t.id == run && t.status == Status::Running),
                _ => false,
            };
            if accepted { vec![run] } else { vec![] }
        }
        Msg::Disconnected(provider, _) => app
            .sessions()
            .iter()
            .filter(|s| app.backend(s.id) == provider)
            .filter_map(|s| {
                s.active_turn()
                    .filter(|t| t.status == Status::Running)
                    .map(|t| t.id)
            })
            .collect(),
        _ => vec![],
    }
}

pub struct Load {
    read: Read,
    page: StoredPage,
    backfill: Option<Backfill>,
    orphan: Option<Orphan>,
    transient: bool,
    aligned: Option<(Vec<HistoricalTurn>, Option<String>)>,
}

#[derive(Default)]
pub struct Loads {
    pending: HashMap<SessionId, (ConversationRef, Box<Load>)>,
    previews: HashMap<SessionId, Backfill>,
}

pub enum Route {
    Message(Msg),
    Provider(Action),
}

fn backfill_request(s: &naive_client::Session, backfill: &Backfill, left: usize) -> Option<Action> {
    let mut action = s.backfill_request(&backfill.cursor, left);
    if let Some(Action::LoadHistory {
        cursor: None,
        limit,
        conversation,
        ..
    }) = &mut action
        && *limit != 0
    {
        let extra = backfill
            .native
            .iter()
            .find(|(p, n, _)| *p == conversation.provider && *n == conversation.native_id)
            .map_or(0, |(_, _, n)| *n as usize);
        *limit = limit.saturating_add(extra);
    }
    action
}

impl Loads {
    pub fn advance(&mut self, app: &App, saves: &Saves, mut load: Box<Load>) -> Route {
        let id = load.read.session;
        let Some(s) = app
            .workspace()
            .get(id)
            .filter(|s| s.pagination.loading_older || s.pagination.history == History::Loading)
        else {
            return Route::Message(Msg::Wake);
        };
        if load.aligned.is_none()
            && let Some(preview) = self.previews.remove(&id)
            && s.pagination.loading_older
            && load.read.before == preview.next + 1
        {
            load.transient = true;
            load.backfill = Some(preview);
            load.page.turns.clear();
        }
        if let Some((mut history, older)) = load.aligned.take()
            && let Some(backfill) = load.backfill.take()
            && let Some(conversation) = backfill.cursor.conversation(s)
        {
            s.drop_live(&backfill.cursor, &mut history);
            let (turns, cursor) = s.backfill_page(backfill.cursor, history, older);
            if !load.transient {
                saves.push(Job::Backfill {
                    uuid: s.uuid,
                    conversation: conversation.clone(),
                    next: backfill.next,
                    cursor,
                    turns,
                    reload: Some(load),
                });
                return Route::Message(Msg::Wake);
            }
            load.page.turns.splice(..0, turns);
            load.page.before = cursor.as_ref().map(|_| backfill.next + 1);
            if let Some(cursor) = cursor {
                let preview = Backfill { cursor, ..backfill };
                if load.read.limit > 0 && load.page.turns.len() >= load.read.limit {
                    self.previews.insert(id, preview);
                } else {
                    load.backfill = Some(preview);
                }
            }
        }
        let mut action = None;
        if let Some(orphan) = &load.orphan
            && s.active_turn().is_none()
        {
            action = Some(Action::LoadHistory {
                session: id,
                conversation: orphan.conversation.clone(),
                directory: s.directory.clone(),
                cursor: None,
                limit: orphan.limit(),
                follow: false,
            });
        } else if load.read.follow
            && let Some(conversation) = &s.meta.conversation
        {
            action = Some(Action::LoadHistory {
                session: id,
                conversation: conversation.clone(),
                directory: s.directory.clone(),
                cursor: None,
                limit: 0,
                follow: true,
            });
        } else if let Some(backfill) = &load.backfill {
            let left = load.read.limit.saturating_sub(load.page.turns.len());
            action = backfill_request(s, backfill, left);
        }
        if let Some(action) = action
            && let Action::LoadHistory { conversation, .. } = &action
        {
            if let Err(reason) = app.history_available(&conversation.provider) {
                if let Some(orphan) = load.orphan.take() {
                    return load.recover(saves, orphan, vec![]);
                }
                self.failed(app, &mut load, &conversation.provider, reason);
                return Route::Message(Msg::Stored(load.page));
            }
            self.pending.insert(id, (conversation.clone(), load));
            return Route::Provider(action);
        }
        Route::Message(Msg::Stored(load.page))
    }

    fn failed(&mut self, app: &App, load: &mut Load, provider: &str, reason: String) {
        if (load.transient || load.page.turns.is_empty())
            && let Some(backfill) = load.backfill.take()
        {
            load.page.before = Some(backfill.next + 1);
            if load.transient {
                self.previews.insert(load.read.session, backfill);
            }
        }
        load.page.failed = Some(if app.history_unsupported(provider) {
            PageFailure::Unsupported(reason)
        } else {
            PageFailure::Read(reason)
        });
    }

    pub fn provider(&mut self, app: &mut App, saves: &Saves, msg: Msg) -> Route {
        if let Msg::Disconnected(provider, reason) = &msg {
            let failed: Vec<_> = self
                .pending
                .iter()
                .filter(|(_, (c, _))| &c.provider == provider)
                .map(|(id, _)| *id)
                .collect();
            for id in failed {
                if let Some((_, mut load)) = self.pending.remove(&id) {
                    if let Some(orphan) = load.orphan.take() {
                        load.page.turns.push(orphan.turn.clone());
                        let change = orphan.reconcile(load.read.uuid, vec![]);
                        if let Some(s) = app.workspace().get(id) {
                            load.page.recovered = Some((s.activity + 1, change.timestamp_micros()));
                        }
                        saves.push(Job::Recover(Box::new(change), None));
                    } else {
                        self.failed(app, &mut load, provider, reason.clone());
                    }
                    app.update(Msg::Stored(load.page));
                }
            }
        }
        let Msg::Agent(AgentEvent::History {
            session,
            conversation,
            ..
        }) = &msg
        else {
            return Route::Message(msg);
        };
        if !self
            .pending
            .get(session)
            .is_some_and(|(c, _)| c == conversation)
        {
            return Route::Message(msg);
        }
        let Some((_, mut load)) = self.pending.remove(session) else {
            return Route::Message(msg);
        };
        let Some(s) = app.workspace().get(*session) else {
            return Route::Message(Msg::Wake);
        };
        let Msg::Agent(AgentEvent::History {
            conversation,
            result,
            older,
            ..
        }) = msg
        else {
            unreachable!()
        };
        if let Some(orphan) = load.orphan.take() {
            return load.recover(saves, orphan, result.unwrap_or_default());
        }
        match result {
            Err(reason) => self.failed(app, &mut load, &conversation.provider, reason),
            Ok(history) if load.read.follow => {
                load.follow(app, saves, conversation, history, older)
            }
            Ok(history) => {
                if let Some(backfill) = &load.backfill {
                    let head = matches!(
                        s.backfill_request(&backfill.cursor, 0),
                        Some(Action::LoadHistory { cursor: None, .. })
                    );
                    if head || (backfill.next == 0 && !load.transient) {
                        saves.push(Job::Align(
                            load,
                            head.then_some(conversation),
                            history,
                            older,
                        ));
                        return Route::Message(Msg::Wake);
                    }
                    load.aligned = Some((history, older));
                    return self.advance(app, saves, load);
                }
            }
        }
        Route::Message(Msg::Stored(load.page))
    }
}

impl Load {
    fn recover(mut self, saves: &Saves, orphan: Orphan, history: Vec<HistoricalTurn>) -> Route {
        self.read.recover = false;
        saves.push(Job::Recover(
            Box::new(orphan.reconcile(self.read.uuid, history)),
            Some(self.read),
        ));
        Route::Message(Msg::Wake)
    }

    fn follow(
        &mut self,
        app: &App,
        saves: &Saves,
        conversation: ConversationRef,
        mut history: Vec<HistoricalTurn>,
        older: Option<String>,
    ) {
        self.page.join_index = Some(history.len());
        let local = &mut self.page.turns;
        let mut front = history.len();
        let mut end = 0;
        for turn in local.iter().rev() {
            if let Some(index) = history[..front]
                .iter()
                .rposition(|h| turn.matches_history(h))
            {
                front = index;
                end = end.max(index + 1);
            }
        }
        if local.is_empty() && self.backfill.is_some() {
            end = history.len();
        }
        let added: Vec<_> = history
            .drain(end..)
            .map(|h| Turn::historical(RunId::session(self.read.session), h))
            .collect();
        if !added.is_empty() {
            let changes = added
                .iter()
                .map(|turn| Boundary::imported(self.read.uuid, conversation.clone(), turn.clone()))
                .collect();
            saves.save(app, changes);
            local.extend(added);
        }
        if let Some(backfill) = self.backfill.take()
            && (end > 0 || local.is_empty())
        {
            history.truncate(front);
            let s = &app.sessions()[self.read.session.index()];
            let (turns, cursor) = s.backfill_page(backfill.cursor, history, older);
            self.page.before = cursor
                .as_ref()
                .map(|_| backfill.next - turns.len() as i64 + 1);
            local.splice(..0, turns.iter().cloned());
            saves.push(Job::Backfill {
                uuid: s.uuid,
                conversation,
                next: backfill.next,
                cursor,
                turns,
                reload: None,
            });
        }
    }
}

pub enum SyncEvent {
    Import(Box<imports::Event>),
    Committed(u64),
    Related(Uuid, Result<Vec<TurnRelation>, String>),
    History(Box<Load>),
}

pub type Synced = mpsc::UnboundedReceiver<SyncEvent>;

pub struct LocalWorkspace {
    pub app: App,
    pub first: Command,
    pub saves: Saves,
    pub search: naive_store::SearchReader,
    pub synced: Synced,
    pub writer: JoinHandle<io::Result<()>>,
}

pub async fn open(dir: &Path) -> io::Result<LocalWorkspace> {
    let mut store = Store::open(dir).await?;
    store.set_media(naive_store::Media {
        export: |key| {
            let Some(image) = naive_backend::export_image(key) else {
                return Ok(None);
            };
            let mut bytes = serde_json::to_vec(&image.header)?;
            bytes.push(b'\n');
            bytes.extend_from_slice(image.png.as_bytes());
            if let Some(source) = image.source {
                bytes.extend_from_slice(&source);
            }
            Ok(Some(bytes))
        },
        restore: |bytes| {
            let split = bytes
                .iter()
                .position(|b| *b == b'\n')
                .ok_or(io::ErrorKind::InvalidData)?;
            let header: naive_backend::ImageHeader = serde_json::from_slice(&bytes[..split])?;
            naive_backend::restore_image(header, &bytes[split + 1..])
        },
    });
    let (mut app, first) = App::restore(store.load().await.map_err(io::Error::other)?);
    app.workspace_mut().set_local_history(true);
    app.workspace_mut()
        .remember_committed(&store.committed().await.map_err(io::Error::other)?);
    app.locks = Some(Box::new(store.locks()));
    let tracker = SaveTracker::new(&app);
    let state = app
        .saved_state()
        .sessions
        .into_iter()
        .map(|s| (s.uuid, s))
        .collect();
    let (jobs, rx) = watch::channel(Mutex::new(Vec::new()));
    let (tx, synced) = mpsc::unbounded_channel();
    let search = store.search_reader();
    let writer = tokio::spawn(write(store, state, rx, tx));
    Ok(LocalWorkspace {
        search,
        app,
        first,
        saves: Saves {
            tracker: tracker.into(),
            jobs,
            revision: Default::default(),
        },
        synced,
        writer,
    })
}

async fn write(
    mut store: Store,
    mut previous: HashMap<Uuid, naive_core::SavedSession>,
    mut rx: watch::Receiver<Queue>,
    tx: mpsc::UnboundedSender<SyncEvent>,
) -> io::Result<()> {
    while rx.changed().await.is_ok() {
        let batch = matches!(
            &rx.borrow().lock().unwrap_or_else(|e| e.into_inner())[..],
            [Job::Save(s)] if s.changes.is_empty()
        );
        if batch {
            tokio::time::sleep(Duration::from_millis(75)).await;
        }
        let jobs = std::mem::take(
            &mut *rx
                .borrow_and_update()
                .lock()
                .unwrap_or_else(|e| e.into_inner()),
        );
        for job in jobs {
            match job {
                Job::Import(work) => {
                    let event = work.run(&mut store).await;
                    let _ = tx.send(SyncEvent::Import(Box::new(event)));
                }
                Job::Save(Snapshot {
                    revision,
                    edits,
                    changes,
                }) => {
                    store
                        .save_edits(
                            &mut previous,
                            edits.sessions.into_values().collect(),
                            edits.navigation,
                            changes,
                        )
                        .await
                        .map_err(io::Error::other)?;
                    let _ = tx.send(SyncEvent::Committed(revision));
                }
                Job::Backfill {
                    uuid,
                    conversation,
                    next,
                    cursor,
                    turns,
                    reload,
                } => {
                    let available = store
                        .backfill(uuid, conversation, next, cursor, turns)
                        .await
                        .map_err(io::Error::other)?;
                    if let Some(mut load) = reload {
                        if available {
                            send_page(&mut store, &tx, load.read).await?;
                        } else {
                            load.page.failed = Some(PageFailure::Read(
                                "The history conversation is no longer available".into(),
                            ));
                            let _ = tx.send(SyncEvent::History(load));
                        }
                    }
                }
                Job::Align(mut load, thread, mut history, older) => {
                    match store
                        .align_native(load.read.uuid, thread.as_ref(), &mut history)
                        .await
                    {
                        Ok(alignment) => {
                            load.transient |= alignment != naive_store::HistoryAlignment::Aligned;
                            load.aligned = Some((history, older));
                        }
                        Err(e) => {
                            load.backfill = None;
                            load.page.failed = Some(PageFailure::Read(e.to_string()));
                        }
                    }
                    let _ = tx.send(SyncEvent::History(load));
                }
                Job::Recover(change, read) => {
                    let recovered = store.recover(*change).await.map_err(io::Error::other)?;
                    if let Some(mut read) = read {
                        read.recovered = recovered;
                        send_page(&mut store, &tx, read).await?;
                    }
                }
                Job::Read(read) => send_page(&mut store, &tx, read).await?,
                Job::Relate(token, relation) => {
                    let result = match store.relate_turns(relation).await {
                        Ok(Some(saved)) => Ok(vec![saved]),
                        Ok(None) => Err("Unknown turn".into()),
                        Err(e) => Err(e.to_string()),
                    };
                    let _ = tx.send(SyncEvent::Related(token, result));
                }
            }
        }
    }
    Ok(())
}

async fn send_page(
    store: &mut Store,
    tx: &mpsc::UnboundedSender<SyncEvent>,
    read: Read,
) -> io::Result<()> {
    let orphan = if read.recover {
        store
            .orphan(read.uuid, read.session)
            .await
            .map_err(io::Error::other)?
    } else {
        None
    };
    let (mut page, backfill) = store
        .history(read.uuid, read.session, read.before, read.limit)
        .await
        .unwrap_or_else(|e| {
            (
                StoredPage {
                    join_index: None,
                    recovered: None,
                    session: read.session,
                    turns: vec![],
                    before: Some(read.before),
                    failed: Some(PageFailure::Read(e.to_string())),
                },
                None,
            )
        });
    page.recovered = read.recovered;
    let _ = tx.send(SyncEvent::History(Box::new(Load {
        read,
        page,
        backfill,
        orphan,
        transient: false,
        aligned: None,
    })));
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn shutdown_drains_the_last_edit_even_inside_the_batch_window() {
        let dir = tempfile::tempdir().unwrap();
        let LocalWorkspace {
            mut app,
            saves,
            writer,
            mut synced,
            ..
        } = open(dir.path()).await.unwrap();
        app.open("/work".into());
        let session = app.current().unwrap().id;
        for text in ["a", "ab", "abc"] {
            app.dispatch(Command::SetDraft {
                session,
                text: text.into(),
            });
            saves.queue(&app);
        }
        assert!(synced.try_recv().is_err());
        drop(saves);
        writer.await.unwrap().unwrap();
        assert!(matches!(synced.recv().await, Some(SyncEvent::Committed(3))));
        let mut store = Store::open(dir.path()).await.unwrap();
        assert_eq!(store.load().await.unwrap(), app.saved_state());
    }
}

#[cfg(test)]
mod history_tests;
#[cfg(test)]
mod store_tests;
