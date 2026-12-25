//! The devices that may open the pages. Tokens stay on the device. This side
//! keeps their hashes, so the file alone does not grant access.
use std::{
    fs, io,
    path::{Path, PathBuf},
    time::{Duration, Instant, SystemTime, UNIX_EPOCH},
};

use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

use crate::protocol::DeviceInfo;

/// How long an unused pairing link works.
pub const LINK: Duration = Duration::from_secs(10 * 60);

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
struct Device {
    id: String,
    name: String,
    paired: u64,
    token: String,
}

impl Device {
    fn info(&self) -> DeviceInfo {
        DeviceInfo {
            id: self.id.clone(),
            name: self.name.clone(),
            paired: self.paired,
        }
    }
}

pub struct Devices {
    path: PathBuf,
    list: Vec<Device>,
    /// The hash of the latest pairing code and when it expires.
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

    pub fn list(&self) -> Vec<DeviceInfo> {
        self.list.iter().map(Device::info).collect()
    }

    pub fn find(&self, token: &str) -> Option<DeviceInfo> {
        let hash = hash(token);
        self.list
            .iter()
            .find(|device| device.token == hash)
            .map(Device::info)
    }

    /// A new code replaces the previous one.
    pub fn offer(&mut self, now: Instant) -> io::Result<String> {
        let code = random()?;
        self.code = Some((hash(&code), now + LINK));
        Ok(code)
    }

    pub fn offered(&self, code: &str, now: Instant) -> bool {
        self.code
            .as_ref()
            .is_some_and(|(offered, until)| *offered == hash(code) && now < *until)
    }

    /// Exchange a code for the token of a new device. Each code works once.
    pub fn pair(
        &mut self,
        code: &str,
        name: &str,
        now: Instant,
    ) -> io::Result<Option<(String, DeviceInfo)>> {
        if !self.offered(code, now) {
            return Ok(None);
        }
        let token = random()?;
        let name: String = name
            .trim()
            .chars()
            .filter(|c| !c.is_control())
            .take(60)
            .collect();
        let device = Device {
            id: random()?[..16].into(),
            name: if name.is_empty() {
                "Device".into()
            } else {
                name
            },
            paired: SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .unwrap_or_default()
                .as_secs(),
            token: hash(&token),
        };
        let info = device.info();
        self.list.push(device);
        if let Err(error) = self.save() {
            self.list.pop();
            return Err(error);
        }
        self.code = None;
        Ok(Some((token, info)))
    }

    pub fn revoke(&mut self, id: &str) -> io::Result<()> {
        // Refuse the device now, even if the file cannot be written.
        self.list.retain(|device| device.id != id);
        self.save()
    }

    fn save(&self) -> io::Result<()> {
        let directory = self.path.parent().unwrap_or(Path::new("."));
        // Temporary files are private to this user.
        let mut file = tempfile::NamedTempFile::new_in(directory)?;
        serde_json::to_writer_pretty(&mut file, &self.list)?;
        file.persist(&self.path)?;
        Ok(())
    }
}

fn random() -> io::Result<String> {
    let mut bytes = [0; 32];
    getrandom::fill(&mut bytes).map_err(|e| io::Error::other(e.to_string()))?;
    Ok(hex(&bytes))
}

fn hash(text: &str) -> String {
    hex(&Sha256::digest(text))
}

fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|byte| format!("{byte:02x}")).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_link_pairs_one_device_until_it_is_revoked() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("devices.json");
        let mut devices = Devices::open(path.clone()).unwrap();
        let now = Instant::now();
        assert!(devices.pair("", "Phone", now).unwrap().is_none());

        let old = devices.offer(now).unwrap();
        let code = devices.offer(now).unwrap();
        assert!(devices.pair(&old, "Phone", now).unwrap().is_none());
        assert!(devices.pair(&code, "Phone", now + LINK).unwrap().is_none());
        let (token, info) = devices.pair(&code, " Pho\nne ", now).unwrap().unwrap();
        assert_eq!(info.name, "Phone");
        assert!(devices.pair(&code, "Other", now).unwrap().is_none());

        let saved = fs::read_to_string(&path).unwrap();
        assert!(!saved.contains(&token) && !saved.contains(&code));
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            assert_eq!(
                fs::metadata(&path).unwrap().permissions().mode() & 0o777,
                0o600
            );
        }
        let mut devices = Devices::open(path.clone()).unwrap();
        assert_eq!(devices.find(&token), Some(info.clone()));
        assert_eq!(devices.find(&info.id), None);
        devices.revoke(&info.id).unwrap();
        assert_eq!(devices.find(&token), None);
        assert_eq!(Devices::open(path).unwrap().list(), []);
    }
}
