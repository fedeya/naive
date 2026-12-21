//! Coalesce metadata snapshots while typing. There is at most one write in
//! flight and one newer snapshot waiting, regardless of stream length.
use std::{io, path::Path, sync::Arc, time::Duration};

use naive_client::{App, Command, SavedState};
use naive_store::Store;
use tokio::{sync::watch, task::JoinHandle};

pub type Saves = watch::Sender<Arc<SavedState>>;

pub struct LocalWorkspace {
    pub app: App,
    pub first: Command,
    pub saves: Saves,
    pub writer: JoinHandle<io::Result<()>>,
}

pub async fn open(dir: &Path) -> io::Result<LocalWorkspace> {
    let mut store = Store::open(dir).await?;
    let (app, first) = App::restore(store.load().await.map_err(io::Error::other)?);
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
        store
            .save(&previous, &latest)
            .await
            .map_err(io::Error::other)?;
        previous = latest;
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
        } = open(dir.path()).await.unwrap();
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
        let mut store = Store::open(dir.path()).await.unwrap();
        assert_eq!(store.load().await.unwrap(), app.saved_state());
    }
}
