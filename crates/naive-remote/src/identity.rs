//! The key pair that identifies this computer to the ones it is paired with.
use std::{fs, io, path::Path};

use ed25519_dalek::{Signature, Signer, SigningKey, VerifyingKey};
use serde::{Deserialize, Serialize};
use std::os::unix::fs::DirBuilderExt;

#[derive(Serialize, Deserialize)]
pub struct Identity {
    pub private: Vec<u8>,
    pub noise: Vec<u8>,
    seed: [u8; 32],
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
        fs::DirBuilder::new()
            .recursive(true)
            .mode(0o700)
            .create(data)?;
        let mut file = tempfile::NamedTempFile::new_in(data)?;
        serde_json::to_writer(&mut file, &Self::generate()?)?;
        match file.persist_noclobber(&path) {
            Err(error) if error.error.kind() != io::ErrorKind::AlreadyExists => Err(error.error),
            _ => Ok(serde_json::from_slice(&fs::read(&path)?)?),
        }
    }

    pub fn public(&self) -> [u8; 32] {
        SigningKey::from_bytes(&self.seed)
            .verifying_key()
            .to_bytes()
    }
    pub fn proof(&self) -> Vec<u8> {
        let signature = SigningKey::from_bytes(&self.seed).sign(&self.noise);
        [self.public().as_slice(), signature.to_bytes().as_slice()].concat()
    }
    pub fn verify(noise: Option<&[u8]>, proof: &[u8]) -> io::Result<Vec<u8>> {
        let denied = || io::Error::from(io::ErrorKind::PermissionDenied);
        let (key, signature) = proof.split_at_checked(32).ok_or_else(denied)?;
        let key = VerifyingKey::try_from(key).map_err(|_| denied())?;
        let signature = Signature::from_slice(signature).map_err(|_| denied())?;
        key.verify_strict(noise.ok_or_else(denied)?, &signature)
            .map_err(|_| denied())?;
        Ok(key.to_bytes().to_vec())
    }

    pub fn generate() -> io::Result<Self> {
        let keys = snow::Builder::new(crate::tunnel::ATTACH.parse().expect("valid pattern"))
            .generate_keypair()
            .map_err(io::Error::other)?;
        let mut seed = [0; 32];
        getrandom::fill(&mut seed).map_err(|e| io::Error::other(e.to_string()))?;
        Ok(Self {
            seed,
            private: keys.private,
            noise: keys.public,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::os::unix::fs::PermissionsExt;

    #[test]
    fn proof_binds_the_identity_to_the_authenticated_noise_key() {
        let alice = Identity::generate().unwrap();
        let bob = Identity::generate().unwrap();
        let mut proof = alice.proof();
        assert_eq!(
            Identity::verify(Some(&alice.noise), &proof).unwrap(),
            alice.public()
        );
        assert!(Identity::verify(Some(&bob.noise), &proof).is_err());
        proof[32] ^= 1;
        assert!(Identity::verify(Some(&alice.noise), &proof).is_err());
    }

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
