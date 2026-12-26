//! Coalesce metadata snapshots while typing. There is at most one write in
//! flight and one newer snapshot waiting, regardless of stream length. The same
//! task watches for changes committed by other clients.
use std::{io, path::Path, sync::Arc, time::Duration};

use naive_client::{App, Command, SavedSession, SavedState};
use naive_store::Store;
use tokio::{
    sync::{mpsc, watch},
    task::JoinHandle,
    time::{MissedTickBehavior, interval},
};

const POLL: Duration = Duration::from_millis(250);

pub struct Saves(watch::Sender<(u64, Arc<SavedState>)>);

impl Saves {
    pub fn queue(&self, app: &App) -> u64 {
        let revision = self.0.borrow().0 + 1;
        self.0.send_replace((revision, Arc::new(app.saved_state())));
        revision
    }

    pub async fn closed(&self) {
        self.0.closed().await
    }
}

pub enum SyncEvent {
    Rows(Vec<(i64, SavedSession)>),
    Committed(u64),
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
    let (mut app, first) = App::restore(store.load().await.map_err(io::Error::other)?);
    app.locks = Some(Box::new(store.locks()));
    let state = Arc::new(app.saved_state());
    let (saves, rx) = watch::channel((0, state.clone()));
    let (tx, synced) = mpsc::unbounded_channel();
    let writer = tokio::spawn(write(store, state, rx, tx));
    Ok(LocalWorkspace {
        app,
        first,
        saves: Saves(saves),
        synced,
        writer,
    })
}

async fn write(
    mut store: Store,
    mut previous: Arc<SavedState>,
    mut rx: watch::Receiver<(u64, Arc<SavedState>)>,
    tx: mpsc::UnboundedSender<SyncEvent>,
) -> io::Result<()> {
    let mut poll = interval(POLL);
    poll.set_missed_tick_behavior(MissedTickBehavior::Delay);
    loop {
        tokio::select! {
            changed = rx.changed() => if changed.is_err() { return Ok(()) },
            _ = poll.tick() => {
                if let Some(rows) = store.poll().await.map_err(io::Error::other)? {
                    // The UI is gone during shutdown, but its last edit still needs saving.
                    let _ = tx.send(SyncEvent::Rows(rows));
                }
                continue;
            }
        }
        // A fixed window bounds the delay even when edits never stop.
        tokio::time::sleep(Duration::from_millis(75)).await;
        let (revision, latest) = rx.borrow_and_update().clone();
        if previous != latest {
            store
                .save(&previous, &latest)
                .await
                .map_err(io::Error::other)?;
            previous = latest;
        }
        let _ = tx.send(SyncEvent::Committed(revision));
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
