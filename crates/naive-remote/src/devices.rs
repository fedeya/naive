//! The computers that may open this workspace, known by their public keys.
use std::{
    fs, io,
    path::{Path, PathBuf},
    time::{Duration, Instant, SystemTime, UNIX_EPOCH},
};

use serde::{Deserialize, Serialize};

/// How long an unused code works.
pub const CODE: Duration = Duration::from_secs(10 * 60);

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Device {
    /// Its public key, in hexadecimal.
    pub key: String,
    pub name: String,
    pub paired: u64,
}

pub struct Devices {
    path: PathBuf,
    list: Vec<Device>,
    /// The latest code and when it expires.
    code: Option<(String, Instant)>,
}

impl Devices {
    pub fn open(path: PathBuf) -> io::Result<Self> {
        let list = match fs::read(&path) {
            Ok(bytes) => serde_json::from_slice(&bytes)?,
            Err(error) if error.kind() == io::ErrorKind::NotFound => vec![],
            Err(error) => return Err(error),
        };
        Ok(Self {
            path,
            list,
            code: None,
        })
    }

    pub fn list(&self) -> &[Device] {
        &self.list
    }

    pub fn find(&self, key: &str) -> Option<&Device> {
        self.list.iter().find(|device| device.key == key)
    }

    /// A new code replaces the previous one.
    pub fn offer(&mut self, now: Instant) -> io::Result<String> {
        let code = code()?;
        self.code = Some((code.clone(), now + CODE));
        Ok(code)
    }

    pub fn offered(&self, now: Instant) -> Option<&str> {
        let (code, until) = self.code.as_ref()?;
        (now < *until).then_some(code)
    }

    /// Add a computer that proved to know the code. Each code works once.
    pub fn pair(&mut self, code: &str, key: String, name: &str, now: Instant) -> io::Result<bool> {
        if self.offered(now) != Some(code) {
            return Ok(false);
        }
        let paired = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap_or_default()
            .as_secs();
        let mut list = self.list.clone();
        list.retain(|device| device.key != key);
        list.push(Device {
            key,
            name: crate::clean(name),
            paired,
        });
        save(&self.path, &list)?;
        self.list = list;
        self.code = None;
        Ok(true)
    }

    pub fn revoke(&mut self, key: &str) -> io::Result<()> {
        // Refuse it now, even if the file cannot be written.
        self.list.retain(|device| device.key != key);
        save(&self.path, &self.list)
    }
}

fn save(path: &Path, list: &[Device]) -> io::Result<()> {
    let directory = path.parent().unwrap_or(Path::new("."));
    // Temporary files are private to this user.
    let mut file = tempfile::NamedTempFile::new_in(directory)?;
    serde_json::to_writer_pretty(&mut file, list)?;
    file.persist(path)?;
    Ok(())
}

/// Easy to read aloud and type, without I, L, O or U.
const ALPHABET: &[u8; 32] = b"0123456789ABCDEFGHJKMNPQRSTVWXYZ";

/// 80 random bits. Somebody between both computers can test guesses offline
/// while the code works, so it has to withstand that.
fn code() -> io::Result<String> {
    let mut bytes = [0; 16];
    getrandom::fill(&mut bytes).map_err(|e| io::Error::other(e.to_string()))?;
    let digits: Vec<u8> = bytes
        .iter()
        .map(|byte| ALPHABET[usize::from(byte % 32)])
        .collect();
    let groups: Vec<_> = digits.chunks(4).map(String::from_utf8_lossy).collect();
    Ok(groups.join("-"))
}

/// Accept a code however somebody typed it.
pub fn normalize(code: &str) -> String {
    code.chars()
        .filter(|c| c.is_ascii_alphanumeric())
        .map(|c| match c.to_ascii_uppercase() {
            'O' => '0',
            'I' | 'L' => '1',
            c => c,
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_code_pairs_one_computer_until_it_is_revoked() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("devices.json");
        let mut devices = Devices::open(path.clone()).unwrap();
        let now = Instant::now();
        assert!(!devices.pair("", "aa".into(), "Laptop", now).unwrap());

        let old = devices.offer(now).unwrap();
        let code = devices.offer(now).unwrap();
        assert!(!devices.pair(&old, "aa".into(), "Laptop", now).unwrap());
        let late = now + CODE;
        assert!(!devices.pair(&code, "aa".into(), "Laptop", late).unwrap());
        assert!(devices.pair(&code, "aa".into(), " Lap\ntop ", now).unwrap());
        assert!(!devices.pair(&code, "bb".into(), "Other", now).unwrap());

        // Pairing again replaces the entry.
        let code = devices.offer(now).unwrap();
        assert!(devices.pair(&code, "aa".into(), "Renamed", now).unwrap());
        let mut devices = Devices::open(path.clone()).unwrap();
        assert_eq!(devices.list().len(), 1);
        assert_eq!(devices.find("aa").unwrap().name, "Renamed");
        devices.revoke("aa").unwrap();
        assert!(Devices::open(path).unwrap().list().is_empty());
    }

    #[test]
    fn a_code_survives_being_typed_by_hand() {
        let code = code().unwrap();
        assert_eq!(code.len(), 19);
        let typed = code.to_lowercase().replace('-', " ").replace('0', "o");
        assert_eq!(normalize(&typed), normalize(&code));
        assert_eq!(normalize(" il-O "), "110");
    }
}
