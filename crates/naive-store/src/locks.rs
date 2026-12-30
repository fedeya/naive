//! Turn reservations held by surviving agent processes between workspaces.
use std::{
    collections::HashSet,
    fs::{self, File, TryLockError},
    io,
    path::{Path, PathBuf},
    sync::{Arc, Mutex, MutexGuard},
};

use naive_client::{SessionLocks, Uuid};

/// Held by an agent host while a turn is running or waiting to settle.
/// Dropping it removes the reservation file once no other holder remains.
pub struct TurnReservation {
    file: File,
    path: PathBuf,
}

impl Drop for TurnReservation {
    fn drop(&mut self) {
        if self.file.try_lock().is_ok() {
            let _ = fs::remove_file(&self.path);
        }
    }
}

/// A running agent can outlive the workspace that started it. Use the UUID
/// because the agent can start before the row gets its database ID.
pub fn reserve_turn(data: &Path, uuid: Uuid) -> io::Result<TurnReservation> {
    let dir = data.join("sessions");
    crate::private_dir(&dir)?;
    let path = dir.join(format!("{uuid}.turn"));
    let file = crate::private_file(&path)?;
    file.lock_shared()?;
    Ok(TurnReservation { file, path })
}

/// Tracks sessions whose turns are still held by an un-adopted agent host.
/// Lock calls never wait.
#[derive(Clone)]
pub struct Locks(Arc<Mutex<Inner>>);

struct Inner {
    dir: PathBuf,
    reserved: HashSet<Uuid>,
}

fn probe_turn(path: &Path) -> bool {
    match File::options().read(true).write(true).open(path) {
        Ok(file) => match file.try_lock() {
            Ok(()) => {
                let _ = fs::remove_file(path);
                false
            }
            Err(TryLockError::WouldBlock | TryLockError::Error(_)) => true,
        },
        Err(err) => err.kind() != io::ErrorKind::NotFound,
    }
}

impl Locks {
    pub(crate) fn new(dir: &Path) -> io::Result<Self> {
        let dir = dir.join("sessions");
        crate::private_dir(&dir)?;
        let mut reserved = HashSet::new();
        for entry in fs::read_dir(&dir)? {
            let path = entry?.path();
            match path.extension().and_then(|ext| ext.to_str()) {
                Some("lock") => {
                    let _ = fs::remove_file(&path);
                }
                Some("turn") => {
                    let Some(uuid) = path
                        .file_stem()
                        .and_then(|stem| stem.to_str())
                        .and_then(|stem| Uuid::parse_str(stem).ok())
                    else {
                        continue;
                    };
                    if probe_turn(&path) {
                        reserved.insert(uuid);
                    }
                }
                _ => {}
            }
        }
        Ok(Self(Arc::new(Mutex::new(Inner { dir, reserved }))))
    }

    fn inner(&self) -> MutexGuard<'_, Inner> {
        self.0.lock().unwrap()
    }
}

impl SessionLocks for Locks {
    fn reserved(&self, uuid: Uuid) -> bool {
        let mut inner = self.inner();
        if !inner.reserved.contains(&uuid) {
            return false;
        }
        let path = inner.dir.join(format!("{uuid}.turn"));
        let still = probe_turn(&path);
        if !still {
            inner.reserved.remove(&uuid);
        }
        still
    }

    fn adopt(&self, uuid: Uuid) {
        self.inner().reserved.remove(&uuid);
    }

    fn has_reserved(&self) -> bool {
        !self.inner().reserved.is_empty()
    }

    fn refresh_reserved(&self) {
        let mut inner = self.inner();
        let Inner { dir, reserved } = &mut *inner;
        reserved.retain(|uuid| probe_turn(&dir.join(format!("{uuid}.turn"))));
    }
}
