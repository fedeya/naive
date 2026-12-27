//! Coalesce metadata edits between ordered history operations on one connection.
use std::{
    collections::HashMap,
    io,
    path::Path,
    sync::{Arc, Mutex},
    time::Duration,
};

use naive_client::{
    Action, AgentEvent, App, Change, Command, ConversationRef, History, HistoryCursor, Msg, RunId,
    SavedSession, SavedState, SessionId, Status, StoredPage, Turn, Uuid,
};
use naive_store::{Backfill, Boundary, Store};
use tokio::{
    sync::{mpsc, watch},
    task::JoinHandle,
    time::{MissedTickBehavior, interval},
};

const POLL: Duration = Duration::from_millis(250);

struct Snapshot {
    revision: u64,
    state: Arc<SavedState>,
    changes: Vec<Boundary>,
}

struct Read {
    uuid: Uuid,
    session: SessionId,
    before: i64,
    limit: usize,
    follow: bool,
}

enum Job {
    Save(Snapshot),
    Read(Read),
    Backfill(Uuid, ConversationRef, i64, Option<HistoryCursor>, Vec<Turn>),
}

type Queue = Mutex<Vec<Job>>;
pub struct Saves {
    jobs: watch::Sender<Queue>,
    revision: std::cell::Cell<u64>,
}

impl Saves {
    fn push(&self, job: Job) {
        self.jobs.send_modify(|queue| {
            let jobs = queue.get_mut().unwrap_or_else(|e| e.into_inner());
            if matches!(jobs.last(), Some(Job::Save(s)) if s.changes.is_empty())
                && matches!(job, Job::Save(_))
            {
                jobs.pop();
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
            state: Arc::new(app.saved_state()),
            changes,
        }));
        revision
    }

    pub fn adopted(&self, app: &App) {
        let changes: Vec<_> = app
            .sessions()
            .iter()
            .filter(|s| s.active_turn().is_some())
            .filter_map(|s| Boundary::capture(s, true))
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
                Boundary::capture(s, false)
            })
            .collect();
        self.save(app, changes)
    }

    pub fn read(&self, app: &App, action: &Action) -> bool {
        let Action::LoadHistory {
            session,
            cursor,
            limit,
            follow,
            ..
        } = action
        else {
            return false;
        };
        let s = &app.sessions()[session.index()];
        if s.host.is_some() || app.storage_failed() {
            return false;
        }
        let limit = if s.loading_older {
            *limit
        } else {
            s.restore_limit.unwrap_or(*limit)
        };
        self.queue(app);
        self.push(Job::Read(Read {
            uuid: s.uuid,
            session: *session,
            before: cursor
                .as_deref()
                .and_then(|c| c.parse().ok())
                .unwrap_or(i64::MAX),
            limit,
            follow: *follow,
        }));
        true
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
            let accepted = match change {
                Change::Started(_) => s
                    .active_turn()
                    .is_some_and(|t| t.id == *run && t.status == Status::Sending),
                Change::Joined(..) => !s.busy() && s.turns.len() == run.index,
                Change::Finished(_) => s
                    .active_turn()
                    .is_some_and(|t| t.id == *run && t.status == Status::Running),
                _ => false,
            };
            if accepted { vec![*run] } else { vec![] }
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
}

#[derive(Default)]
pub struct Loads {
    pending: HashMap<SessionId, Load>,
    borrowed: HashMap<SessionId, Backfill>,
}

pub enum Route {
    Message(Msg),
    Provider(Action),
}

impl Loads {
    pub fn advance(&mut self, app: &App, mut load: Load) -> Route {
        let id = load.read.session;
        let Some(s) = app
            .workspace()
            .get(id)
            .filter(|s| s.loading_older || s.history == History::Loading)
        else {
            return Route::Message(Msg::Wake);
        };
        if s.loading_older
            && let Some(cursor) = self.borrowed.remove(&id)
            && load.page.turns.is_empty()
            && load.read.before == cursor.next + 1
        {
            load.backfill = Some(cursor);
        }
        if let Some(backfill) = &mut load.backfill
            && let Some(thread) = backfill.cursor.conversation(s)
        {
            let skip = backfill
                .native
                .iter()
                .find(|(p, n, _)| *p == thread.provider && *n == thread.native_id)
                .map_or(0, |(_, _, n)| *n as usize);
            backfill.cursor.skip_native(skip);
            let left = load.read.limit.saturating_sub(load.page.turns.len());
            if (left > 0 || load.read.limit == 0)
                && let Some(mut action) = s.backfill_request(&backfill.cursor, left)
            {
                if let Action::LoadHistory { follow, .. } = &mut action {
                    *follow = load.read.follow;
                }
                self.pending.insert(id, load);
                return Route::Provider(action);
            }
        }
        if let Some(cursor) = load.backfill.filter(|b| !b.writable) {
            self.borrowed.insert(id, cursor);
        }
        Route::Message(Msg::Stored(load.page))
    }

    pub fn provider(&mut self, app: &App, saves: &Saves, msg: Msg) -> Route {
        let Msg::Agent(AgentEvent::History {
            session,
            conversation,
            ..
        }) = &msg
        else {
            return Route::Message(msg);
        };
        let Some(s) = app.workspace().get(*session) else {
            return Route::Message(msg);
        };
        let Some(load) = self.pending.get(session) else {
            return Route::Message(msg);
        };
        if load
            .backfill
            .as_ref()
            .and_then(|b| b.cursor.conversation(s))
            != Some(conversation)
        {
            return Route::Message(msg);
        }
        let Some(mut load) = self.pending.remove(session) else {
            return Route::Message(msg);
        };
        let Some(backfill) = load.backfill.take() else {
            return Route::Message(msg);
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
        match result {
            Err(reason) => load.page.failed = Some(reason),
            Ok(history) => {
                let (turns, cursor) = s.backfill_page(backfill.cursor, history, older);
                if !backfill.writable {
                    let next = backfill.next - turns.len() as i64;
                    load.page.turns.splice(..0, turns);
                    load.page.before = cursor.as_ref().map(|_| next + 1);
                    load.backfill = cursor.map(|cursor| Backfill {
                        cursor,
                        next,
                        ..backfill
                    });
                    return self.advance(app, load);
                }
                if load.read.follow {
                    load.page.before = cursor
                        .as_ref()
                        .map(|_| backfill.next - turns.len() as i64 + 1);
                    load.page.turns.splice(..0, turns.iter().cloned());
                }
                saves.push(Job::Backfill(
                    s.uuid,
                    conversation,
                    backfill.next,
                    cursor,
                    turns,
                ));
                if load.read.follow {
                    return Route::Message(Msg::Stored(load.page));
                }
                saves.push(Job::Read(load.read));
                return Route::Message(Msg::Wake);
            }
        }
        Route::Message(Msg::Stored(load.page))
    }
}

pub enum SyncEvent {
    Rows(Vec<(i64, SavedSession)>),
    Committed(u64),
    History(Box<Load>),
}

pub type Synced = mpsc::UnboundedReceiver<SyncEvent>;

pub struct LocalWorkspace {
    pub app: App,
    pub first: Command,
    pub saves: Saves,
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
            header.restore(&bytes[split + 1..])
        },
    });
    let (mut app, first) = App::restore(store.load().await.map_err(io::Error::other)?);
    app.locks = Some(Box::new(store.locks()));
    let state = Arc::new(app.saved_state());
    let (jobs, rx) = watch::channel(Mutex::new(Vec::new()));
    let (tx, synced) = mpsc::unbounded_channel();
    let writer = tokio::spawn(write(store, state, rx, tx));
    Ok(LocalWorkspace {
        app,
        first,
        saves: Saves {
            jobs,
            revision: Default::default(),
        },
        synced,
        writer,
    })
}

async fn write(
    mut store: Store,
    mut previous: Arc<SavedState>,
    mut rx: watch::Receiver<Queue>,
    tx: mpsc::UnboundedSender<SyncEvent>,
) -> io::Result<()> {
    let mut poll = interval(POLL);
    poll.set_missed_tick_behavior(MissedTickBehavior::Delay);
    loop {
        tokio::select! {
            changed = rx.changed() => if changed.is_err() { return Ok(()) },
            _ = poll.tick() => {
                if let Some(rows) = store.poll().await.map_err(io::Error::other)? {
                    let _ = tx.send(SyncEvent::Rows(rows));
                }
                continue;
            }
        }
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
                Job::Save(Snapshot {
                    revision,
                    state,
                    changes,
                }) => {
                    if previous != state || !changes.is_empty() {
                        store
                            .save_history(&previous, &state, changes)
                            .await
                            .map_err(io::Error::other)?;
                        previous = state;
                    }
                    let _ = tx.send(SyncEvent::Committed(revision));
                }
                Job::Backfill(uuid, thread, next, cursor, turns) => store
                    .backfill(uuid, thread, next, cursor, turns)
                    .await
                    .map_err(io::Error::other)?,
                Job::Read(read) => {
                    let (page, backfill) = store
                        .history(read.uuid, read.session, read.before, read.limit)
                        .await
                        .unwrap_or_else(|e| {
                            (
                                StoredPage {
                                    session: read.session,
                                    turns: vec![],
                                    before: Some(read.before),
                                    failed: Some(e.to_string()),
                                },
                                None,
                            )
                        });
                    let _ = tx.send(SyncEvent::History(Box::new(Load {
                        read,
                        page,
                        backfill,
                    })));
                }
            }
        }
    }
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
