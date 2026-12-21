//! Coalesce metadata snapshots while typing. There is at most one write in
//! flight and one newer snapshot waiting, regardless of stream length.
use std::{io, sync::Arc, time::Duration};

use naive_client::{App, Command, SavedState};
use naive_store::Store;
use tokio::{
    sync::watch,
    task::{self, JoinHandle},
};

pub type Saves = watch::Sender<Arc<SavedState>>;

pub struct LocalWorkspace {
    pub app: App,
    pub first: Command,
    pub saves: Saves,
    pub writer: JoinHandle<io::Result<()>>,
}

pub fn open(store: Store) -> io::Result<LocalWorkspace> {
    let (app, first) = App::restore(store.load().map_err(io::Error::other)?);
    let state = Arc::new(app.saved_state());
    let (saves, rx) = watch::channel(state.clone());
    let writer = tokio::spawn(write(store, state, rx));
    Ok(LocalWorkspace {
        app,
        first,
        saves,
        writer,
    })
}

async fn write(
    mut store: Store,
    mut previous: Arc<SavedState>,
    mut rx: watch::Receiver<Arc<SavedState>>,
) -> io::Result<()> {
    while rx.changed().await.is_ok() {
        // A fixed window bounds the delay even when edits never stop.
        tokio::time::sleep(Duration::from_millis(75)).await;
        let latest = rx.borrow_and_update().clone();
        if previous == latest {
            continue;
        }
        (store, previous) = task::spawn_blocking(move || {
            store.save(&previous, &latest).map_err(io::Error::other)?;
            Ok::<_, io::Error>((store, latest))
        })
        .await??;
    }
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
            ..
        } = open(Store::open(dir.path()).unwrap()).unwrap();
        app.open("/work".into());
        let session = app.current().unwrap().id;
        for text in ["a", "ab", "abc"] {
            app.dispatch(Command::SetDraft {
                session,
                text: text.into(),
            });
            saves.send_replace(Arc::new(app.saved_state()));
        }
        drop(saves);
        writer.await.unwrap().unwrap();
        let store = Store::open(dir.path()).unwrap();
        assert_eq!(store.load().unwrap(), app.saved_state());
    }
}
