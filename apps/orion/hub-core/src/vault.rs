//! Encryption of the memory database fields, with a key that never leaves
//! this computer: 32 random bytes created once and kept through the
//! `SecretStore` (DPAPI on Windows) under ORION's own scope.

use std::path::Path;

use chacha20poly1305::{
    ChaCha20Poly1305, Key, Nonce,
    aead::{Aead, KeyInit},
};
use norbanner_orion::Cipher;
use rand::{RngCore, rngs::OsRng};

use crate::secrets::{SecretError, SecretStore};

const KEY_NAME: &str = "memory-key";
const NONCE_LEN: usize = 12;
const TAG_LEN: usize = 16;

pub struct VaultCipher {
    cipher: ChaCha20Poly1305,
}

impl VaultCipher {
    #[must_use]
    pub fn from_key(key: [u8; 32]) -> Self {
        Self {
            cipher: ChaCha20Poly1305::new(Key::from_slice(&key)),
        }
    }

    /// Loads the memory key from the store. A new key is created ONLY when it
    /// does not exist AND the database does not exist yet. Any read or
    /// decryption error is returned as is (never answered with a fresh key),
    /// and a missing key next to an existing database is an error: a new key
    /// would orphan the whole history.
    pub fn from_store(store: &dyn SecretStore, database_exists: bool) -> Result<Self, SecretError> {
        let key = match store.get_orion(KEY_NAME)? {
            Some(bytes) => bytes,
            None if database_exists => return Err(SecretError::MissingMemoryKey),
            None => {
                let mut fresh = [0u8; 32];
                OsRng.fill_bytes(&mut fresh);
                if store.create_orion(KEY_NAME, &fresh)? {
                    fresh.to_vec()
                } else {
                    // Another process created it first: use that one.
                    store
                        .get_orion(KEY_NAME)?
                        .ok_or(SecretError::MissingMemoryKey)?
                }
            }
        };
        let key: [u8; 32] = key.try_into().map_err(|_| SecretError::Corrupt)?;
        Ok(Self::from_key(key))
    }

    /// Same as `from_store`, deciding "database exists" from its path. Call
    /// it BEFORE opening the database (opening creates the file).
    pub fn for_database(store: &dyn SecretStore, database: &Path) -> Result<Self, SecretError> {
        // `exists()` turns an I/O error into "does not exist" and would let a
        // new key be created: an error here is returned and no key is made.
        let exists = database.try_exists().map_err(|e| {
            SecretError::Store(format!(
                "no se pudo comprobar la base de datos: {}",
                e.kind()
            ))
        })?;
        Self::from_store(store, exists)
    }
}

impl Cipher for VaultCipher {
    fn seal(&self, plain: &[u8]) -> Result<Vec<u8>, String> {
        let mut nonce = [0u8; NONCE_LEN];
        OsRng.fill_bytes(&mut nonce);
        let sealed = self
            .cipher
            .encrypt(Nonce::from_slice(&nonce), plain)
            .map_err(|_| "no se pudo cifrar".to_owned())?;
        let mut out = Vec::with_capacity(NONCE_LEN + sealed.len());
        out.extend_from_slice(&nonce);
        out.extend_from_slice(&sealed);
        Ok(out)
    }

    fn open(&self, sealed: &[u8]) -> Result<Vec<u8>, String> {
        if sealed.len() < NONCE_LEN + TAG_LEN {
            return Err("dato cifrado demasiado corto".into());
        }
        let (nonce, body) = sealed.split_at(NONCE_LEN);
        self.cipher
            .decrypt(Nonce::from_slice(nonce), body)
            .map_err(|_| "no se pudo descifrar (clave distinta o dato alterado)".to_owned())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::secrets::MemoryStore;

    #[test]
    fn unreadable_database_path_creates_no_key() {
        let store = MemoryStore::new();
        // A NUL in the path makes `try_exists` fail with an I/O error.
        let bad = Path::new("orion\0.db");
        assert!(VaultCipher::for_database(&store, bad).is_err());
        assert!(matches!(store.get_orion(KEY_NAME), Ok(None)));
    }
}
