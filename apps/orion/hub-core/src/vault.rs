//! Encryption of the memory database fields, with a key that never leaves
//! this computer: 32 random bytes created once and kept through the
//! `SecretStore` (DPAPI on Windows) under ORION's own scope.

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

    /// Loads the memory key from the store, creating it the first time. A
    /// stored key of the wrong size is an error, never silently replaced
    /// (that would orphan the existing database).
    pub fn from_store(store: &dyn SecretStore) -> Result<Self, SecretError> {
        let key: [u8; 32] = match store.get_orion(KEY_NAME) {
            Some(bytes) => bytes.try_into().map_err(|_| SecretError::Corrupt)?,
            None => {
                let mut fresh = [0u8; 32];
                OsRng.fill_bytes(&mut fresh);
                store.set_orion(KEY_NAME, &fresh)?;
                fresh
            }
        };
        Ok(Self::from_key(key))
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
