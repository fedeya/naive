//! One OS lock per session. The first client to write keeps it until exit, so
//! two processes never edit one draft or resume one conversation. The OS
//! releases it even on a crash.
use std::{
    collections::HashMap,
    fs::{File, TryLockError},
    io,
    path::{Path, PathBuf},
    sync::{Arc, Mutex, MutexGuard},
};

use naive_client::{SessionLocks, Uuid};

/// A running agent can outlive the workspace holding the row lock. Use the
/// UUID because the agent can start before the row gets its database ID.
pub fn reserve_turn(data: &Path, uuid: Uuid) -> io::Result<File> {
    let file = crate::private_file(&data.join("sessions").join(format!("{uuid}.turn")))?;
    file.lock_shared()?;
    Ok(file)
}

/// Shared by the UI thread and the writer. Lock calls never wait.
#[derive(Clone)]
pub struct Locks(Arc<Mutex<Inner>>);

struct Inner {
    dir: PathBuf,
    // Clients can create sessions at the same time. The position in this list
    // is local to the process and the value is the durable row ID.
    keys: Vec<Option<i64>>,
    by_key: HashMap<i64, usize>,
    held: HashMap<i64, File>,
}

impl Inner {
    fn key(&self, session: usize) -> Option<i64> {
        self.keys.get(session).copied().flatten()
    }

    fn file(&self, key: i64) -> io::Result<File> {
        crate::private_file(&self.dir.join(format!("{key}.lock")))
    }

    fn acquire(&mut self, key: i64) -> io::Result<bool> {
        if self.held.contains_key(&key) {
            return Ok(true);
        }
        let file = self.file(key)?;
        match file.try_lock() {
            Ok(()) => {
                self.held.insert(key, file);
                Ok(true)
            }
            Err(TryLockError::WouldBlock) => Ok(false),
            Err(TryLockError::Error(e)) => Err(e),
        }
    }
}

impl Locks {
    pub(crate) fn new(dir: &Path) -> io::Result<Self> {
        let dir = dir.join("sessions");
        crate::private_dir(&dir)?;
        Ok(Self(Arc::new(Mutex::new(Inner {
            dir,
            keys: Vec::new(),
            by_key: HashMap::new(),
            held: HashMap::new(),
        }))))
    }

    fn inner(&self) -> MutexGuard<'_, Inner> {
        self.0.lock().unwrap()
    }

    pub(crate) fn reset(&self, keys: Vec<Option<i64>>) {
        let mut inner = self.inner();
        inner.by_key.clear();
        for (index, key) in keys.iter().enumerate() {
            if let Some(key) = key {
                inner.by_key.insert(*key, index);
            }
        }
        inner.keys = keys;
    }

    pub(crate) fn key(&self, session: usize) -> Option<i64> {
        self.inner().key(session)
    }

    pub(crate) fn acquire_key(&self, key: i64) -> io::Result<bool> {
        self.inner().acquire(key)
    }
}

impl SessionLocks for Locks {
    fn reserved(&self, uuid: Uuid) -> bool {
        let path = self.inner().dir.join(format!("{uuid}.turn"));
        match File::options().read(true).write(true).open(path) {
            Ok(file) => file.try_lock().is_err(),
            Err(err) => err.kind() != io::ErrorKind::NotFound,
        }
    }

    fn acquire(&self, session: usize) -> bool {
        let mut inner = self.inner();
        // No other client knows about a session that has not been saved yet.
        inner
            .key(session)
            .is_none_or(|key| inner.acquire(key).unwrap_or(false))
    }

    fn owned(&self, session: usize) -> bool {
        let inner = self.inner();
        inner
            .key(session)
            .is_none_or(|key| inner.held.contains_key(&key))
    }

    fn busy(&self, session: usize) -> bool {
        let inner = self.inner();
        inner.key(session).is_some_and(|key| {
            if inner.held.contains_key(&key) {
                return false;
            }
            let path = inner.dir.join(format!("{key}.lock"));
            match File::open(path) {
                Ok(file) => matches!(file.try_lock_shared(), Err(TryLockError::WouldBlock)),
                Err(err) if err.kind() == io::ErrorKind::NotFound => false,
                Err(_) => false,
            }
        })
    }

    fn find(&self, key: i64) -> Option<usize> {
        self.inner().by_key.get(&key).copied()
    }

    fn bind(&self, session: usize, key: i64) {
        let mut inner = self.inner();
        if inner.keys.len() <= session {
            inner.keys.resize(session + 1, None);
        }
        if let Some(old) = inner.keys[session] {
            inner.by_key.remove(&old);
        }
        inner.keys[session] = Some(key);
        inner.by_key.insert(key, session);
    }
}
