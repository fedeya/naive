//! The key pair that identifies this computer to the ones it is paired with.
use std::{fs, io, path::Path};

use serde::{Deserialize, Serialize};

#[derive(Serialize, Deserialize)]
pub struct Identity {
    pub private: Vec<u8>,
    pub public: Vec<u8>,
}

impl Identity {
    /// Read the key of this data directory, creating it on first use.
    pub fn open(data: &Path) -> io::Result<Self> {
        let path = data.join("remote-key.json");
        match fs::read(&path) {
            Ok(bytes) => return Ok(serde_json::from_slice(&bytes)?),
            Err(error) if error.kind() == io::ErrorKind::NotFound => {}
            Err(error) => return Err(error),
        }
        naive_store::private_dir(data)?;
        // Temporary files are private to this user.
        let mut file = tempfile::NamedTempFile::new_in(data)?;
        serde_json::to_writer(&mut file, &Self::generate()?)?;
        match file.persist_noclobber(&path) {
            Err(error) if error.error.kind() != io::ErrorKind::AlreadyExists => Err(error.error),
            // Another process may have created it first. Both must use that one.
            _ => Ok(serde_json::from_slice(&fs::read(&path)?)?),
        }
    }

    pub fn generate() -> io::Result<Self> {
        let keys = snow::Builder::new(crate::tunnel::ATTACH.parse().expect("valid pattern"))
            .generate_keypair()
            .map_err(io::Error::other)?;
        Ok(Self {
            private: keys.private,
            public: keys.public,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::os::unix::fs::PermissionsExt;

    #[test]
    fn the_key_is_private_and_survives() {
        let dir = tempfile::tempdir().unwrap();
        let data = dir.path().join("data");
        let first = Identity::open(&data).unwrap();
        assert_eq!(Identity::open(&data).unwrap().private, first.private);
        let mode = fs::metadata(data.join("remote-key.json")).unwrap();
        assert_eq!(mode.permissions().mode() & 0o777, 0o600);
    }
}
