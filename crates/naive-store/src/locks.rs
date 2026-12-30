//! Turn reservations held by surviving agent processes between workspaces.
use std::{
    collections::HashSet,
    fs::{self, File, TryLockError},
    io,
    path::{Path, PathBuf},
    sync::{Arc, Mutex, MutexGuard},
};

use naive_core::{SessionLocks, Uuid};

#[cfg(unix)]
fn same_file(file: &File, path: &Path) -> io::Result<bool> {
    use std::os::unix::fs::MetadataExt;
    let fd_meta = file.metadata()?;
    match fs::metadata(path) {
        Ok(path_meta) => Ok(fd_meta.dev() == path_meta.dev() && fd_meta.ino() == path_meta.ino()),
        Err(err) if err.kind() == io::ErrorKind::NotFound => Ok(false),
        Err(err) => Err(err),
    }
}

fn remove_if_same(file: &File, path: &Path) {
    #[cfg(unix)]
    if !matches!(same_file(file, path), Ok(true)) {
        return;
    }
    let _ = fs::remove_file(path);
}

/// Held by an agent host while a turn is running or waiting to settle.
/// Dropping it removes the reservation file once no other holder remains.
pub struct TurnReservation {
    file: File,
    path: PathBuf,
}

impl Drop for TurnReservation {
    fn drop(&mut self) {
        if self.file.try_lock().is_ok() {
            remove_if_same(&self.file, &self.path);
        }
    }
}

/// A running agent can outlive the workspace that started it. Use the UUID
/// because the agent can start before the row gets its database ID.
pub fn reserve_turn(data: &Path, uuid: Uuid) -> io::Result<TurnReservation> {
    let dir = data.join("sessions");
    crate::private_dir(&dir)?;
    let path = dir.join(format!("{uuid}.turn"));
    loop {
        let file = crate::private_file(&path)?;
        file.lock_shared()?;
        #[cfg(unix)]
        if !same_file(&file, &path)? {
            continue;
        }
        return Ok(TurnReservation { file, path });
    }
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
                remove_if_same(&file, path);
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
        self.0.lock().unwrap_or_else(|e| e.into_inner())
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn locks_recover_from_poison_and_reservation_survives_stale_unlink() {
        let dir = tempfile::tempdir().unwrap();
        let uuid = Uuid::now_v7();
        let first = reserve_turn(dir.path(), uuid).unwrap();
        let second = reserve_turn(dir.path(), uuid).unwrap();
        let locks = Locks::new(dir.path()).unwrap();
        assert!(locks.reserved(uuid));

        let poisoned = locks.clone();
        let _ = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
            let _guard = poisoned.0.lock().unwrap();
            panic!("poison");
        }));
        assert!(locks.reserved(uuid));
        assert!(locks.has_reserved());
        drop(first);
        assert!(locks.reserved(uuid));
        drop(second);
        assert!(!locks.reserved(uuid));
        assert!(!locks.has_reserved());

        #[cfg(unix)]
        {
            let stale_uuid = Uuid::now_v7();
            let path = dir
                .path()
                .join("sessions")
                .join(format!("{stale_uuid}.turn"));
            let old = reserve_turn(dir.path(), stale_uuid).unwrap();
            fs::remove_file(&path).unwrap();
            let replacement = reserve_turn(dir.path(), stale_uuid).unwrap();
            drop(old);
            assert!(path.exists());
            let observer = Locks::new(dir.path()).unwrap();
            assert!(observer.reserved(stale_uuid));
            drop(replacement);
            assert!(!path.exists());
            assert!(!observer.reserved(stale_uuid));
        }
    }
}
