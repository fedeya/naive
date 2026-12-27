use std::{
    fs,
    io::{self, Write},
    path::Path,
};

const INLINE: usize = 64 << 10;
pub const MAX: usize = 4 << 20;

pub fn spill(dir: &Path, text: &str) -> io::Result<Option<String>> {
    if text.len() <= INLINE {
        return Ok(None);
    }
    write(dir, text.as_bytes()).map(Some)
}

pub fn write(dir: &Path, bytes: &[u8]) -> io::Result<String> {
    let hash = blake3::hash(bytes).to_hex().to_string();
    let path = dir.join(&hash);
    if payload(dir, &hash, bytes.len()).is_err() {
        super::private_dir(dir)?;
        let mut file = tempfile::NamedTempFile::new_in(dir)?;
        file.write_all(&zstd::bulk::compress(bytes, 3)?)?;
        file.as_file().sync_all()?;
        file.persist(path)?;
    }
    Ok(hash)
}

pub fn read(dir: &Path, hash: &str) -> io::Result<String> {
    String::from_utf8(payload(dir, hash, MAX)?).map_err(io::Error::other)
}

pub fn payload(dir: &Path, hash: &str, max: usize) -> io::Result<Vec<u8>> {
    let digest = blake3::Hash::from_hex(hash).map_err(io::Error::other)?;
    let bytes = zstd::bulk::decompress(&fs::read(dir.join(hash))?, max)?;
    if blake3::hash(&bytes) != digest {
        return Err(io::Error::other("Invalid history blob"));
    }
    Ok(bytes)
}

pub async fn guard(dir: &Path, deleting: bool) -> sqlx::Result<fs::File> {
    let path = dir.with_extension("lock");
    tokio::task::spawn_blocking(move || {
        let file = super::private_file(&path)?;
        if deleting {
            file.lock()?;
        } else {
            file.lock_shared()?;
        }
        Ok(file)
    })
    .await
    .map_err(|e| sqlx::Error::Protocol(e.to_string()))?
}

pub async fn remove(dir: &Path, hashes: Vec<String>, guard: fs::File) -> sqlx::Result<()> {
    let dir = dir.to_owned();
    tokio::task::spawn_blocking(move || {
        let _guard = guard;
        for hash in hashes {
            if blake3::Hash::from_hex(&hash).is_ok()
                && let Err(e) = fs::remove_file(dir.join(hash))
                && e.kind() != io::ErrorKind::NotFound
            {
                return Err(e.into());
            }
        }
        Ok(())
    })
    .await
    .map_err(|e| sqlx::Error::Protocol(e.to_string()))?
}
