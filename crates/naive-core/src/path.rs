//! A directory name can contain any byte, but JSON strings are Unicode.
use std::path::{Path, PathBuf};

use serde::{Deserialize, Deserializer, Serialize, Serializer};

#[derive(Serialize, Deserialize)]
#[serde(untagged)]
enum Encoded {
    Text(String),
    Bytes(Vec<u8>),
}

pub fn serialize<S: Serializer>(path: &Path, serializer: S) -> Result<S::Ok, S::Error> {
    match path.to_str() {
        Some(text) => Encoded::Text(text.into()),
        #[cfg(unix)]
        None => {
            use std::os::unix::ffi::OsStrExt;
            Encoded::Bytes(path.as_os_str().as_bytes().into())
        }
        #[cfg(not(unix))]
        None => return Err(serde::ser::Error::custom("Path is not Unicode")),
    }
    .serialize(serializer)
}

pub fn deserialize<'de, D: Deserializer<'de>>(deserializer: D) -> Result<PathBuf, D::Error> {
    match Encoded::deserialize(deserializer)? {
        Encoded::Text(text) => Ok(text.into()),
        #[cfg(unix)]
        Encoded::Bytes(bytes) => {
            use std::os::unix::ffi::OsStringExt;
            Ok(std::ffi::OsString::from_vec(bytes).into())
        }
        #[cfg(not(unix))]
        Encoded::Bytes(_) => Err(serde::de::Error::custom("Path is not Unicode")),
    }
}
