//! Credential storage. Secrets are never kept as plain JSON or plain files and
//! never logged. Each provider has its own namespace and its own DPAPI
//! entropy, and the API always asks for the provider, so one provider's code
//! cannot read another's secrets. ORION's own secrets (the memory key) live
//! in a separate `orion` scope that is not a provider.

use std::{collections::HashMap, sync::Mutex};

use crate::provider::ProviderId;

#[derive(Debug, thiserror::Error)]
pub enum SecretError {
    #[error("nombre de secreto no válido")]
    InvalidKey,
    #[error("no se pudo proteger o guardar el secreto: {0}")]
    Store(String),
    #[error("el secreto guardado está dañado")]
    Corrupt,
    #[error("este sistema no tiene almacén de secretos protegido")]
    Unsupported,
    #[error("falta la clave de la memoria; no se crea otra para no perder el historial")]
    MissingMemoryKey,
}

/// `get*` distinguish "no existe" (`Ok(None)`) from "no se pudo leer o
/// descifrar" (`Err`): un error nunca debe tratarse como ausencia.
pub trait SecretStore: Send + Sync {
    fn get(&self, provider: ProviderId, key: &str) -> Result<Option<Vec<u8>>, SecretError>;
    fn set(&self, provider: ProviderId, key: &str, value: &[u8]) -> Result<(), SecretError>;
    fn delete(&self, provider: ProviderId, key: &str) -> Result<(), SecretError>;
    /// ORION's own scope (not a provider), e.g. the memory encryption key.
    fn get_orion(&self, key: &str) -> Result<Option<Vec<u8>>, SecretError>;
    fn set_orion(&self, key: &str, value: &[u8]) -> Result<(), SecretError>;
    /// Creates the secret only if it does not exist (never overwrites, safe
    /// against two processes racing). `Ok(true)` if created, `Ok(false)` if
    /// it already existed.
    fn create_orion(&self, key: &str, value: &[u8]) -> Result<bool, SecretError>;
}

/// The scope name used for paths and entropy.
const ORION_SCOPE: &str = "orion";

fn valid_key(key: &str) -> bool {
    !key.is_empty()
        && key.len() <= 64
        && key != "."
        && !key.contains("..")
        && key
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_' | b'.'))
}

/// In-memory store for tests.
#[derive(Default)]
pub struct MemoryStore {
    items: Mutex<HashMap<(String, String), Vec<u8>>>,
}

impl MemoryStore {
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }

    fn put(&self, scope: &str, key: &str, value: &[u8]) -> Result<(), SecretError> {
        if !valid_key(key) {
            return Err(SecretError::InvalidKey);
        }
        let mut items = self.items.lock().map_err(|_| SecretError::Corrupt)?;
        items.insert((scope.to_owned(), key.to_owned()), value.to_vec());
        Ok(())
    }

    fn fetch(&self, scope: &str, key: &str) -> Result<Option<Vec<u8>>, SecretError> {
        if !valid_key(key) {
            return Err(SecretError::InvalidKey);
        }
        let items = self.items.lock().map_err(|_| SecretError::Corrupt)?;
        Ok(items.get(&(scope.to_owned(), key.to_owned())).cloned())
    }
}

impl SecretStore for MemoryStore {
    fn get(&self, provider: ProviderId, key: &str) -> Result<Option<Vec<u8>>, SecretError> {
        self.fetch(provider.as_str(), key)
    }
    fn set(&self, provider: ProviderId, key: &str, value: &[u8]) -> Result<(), SecretError> {
        self.put(provider.as_str(), key, value)
    }
    fn delete(&self, provider: ProviderId, key: &str) -> Result<(), SecretError> {
        if let Ok(mut items) = self.items.lock() {
            items.remove(&(provider.as_str().to_owned(), key.to_owned()));
        }
        Ok(())
    }
    fn get_orion(&self, key: &str) -> Result<Option<Vec<u8>>, SecretError> {
        self.fetch(ORION_SCOPE, key)
    }
    fn set_orion(&self, key: &str, value: &[u8]) -> Result<(), SecretError> {
        self.put(ORION_SCOPE, key, value)
    }
    fn create_orion(&self, key: &str, value: &[u8]) -> Result<bool, SecretError> {
        if !valid_key(key) {
            return Err(SecretError::InvalidKey);
        }
        let mut items = self.items.lock().map_err(|_| SecretError::Corrupt)?;
        match items.entry((ORION_SCOPE.to_owned(), key.to_owned())) {
            std::collections::hash_map::Entry::Occupied(_) => Ok(false),
            std::collections::hash_map::Entry::Vacant(slot) => {
                slot.insert(value.to_vec());
                Ok(true)
            }
        }
    }
}

#[cfg(windows)]
pub use dpapi::DpapiStore;

#[cfg(windows)]
mod dpapi {
    use std::{
        ffi::c_void,
        fs,
        path::{Path, PathBuf},
    };

    use windows::{
        Win32::{
            Foundation::{HLOCAL, LocalFree},
            Security::Cryptography::{
                CRYPT_INTEGER_BLOB, CRYPTPROTECT_UI_FORBIDDEN, CryptProtectData, CryptUnprotectData,
            },
        },
        core::PCWSTR,
    };

    use super::{ORION_SCOPE, SecretError, SecretStore, valid_key};
    use crate::provider::ProviderId;

    /// Files at `<data_dir>/secrets/<scope>/<key>.bin`, encrypted with DPAPI
    /// for the current Windows user plus per-scope entropy.
    pub struct DpapiStore {
        root: PathBuf,
    }

    impl DpapiStore {
        #[must_use]
        pub fn new(data_dir: &Path) -> Self {
            Self {
                root: data_dir.join("secrets"),
            }
        }

        fn path(&self, scope: &str, key: &str) -> Result<PathBuf, SecretError> {
            if !valid_key(key) {
                return Err(SecretError::InvalidKey);
            }
            Ok(self.root.join(scope).join(format!("{key}.bin")))
        }

        fn entropy(scope: &str) -> Vec<u8> {
            format!("orion-hub/v1/{scope}").into_bytes()
        }

        fn put(&self, scope: &str, key: &str, value: &[u8]) -> Result<(), SecretError> {
            let path = self.path(scope, key)?;
            let sealed = protect(value, &Self::entropy(scope))?;
            let dir = path.parent().ok_or(SecretError::InvalidKey)?;
            fs::create_dir_all(dir).map_err(|e| SecretError::Store(e.kind().to_string()))?;
            let tmp = path.with_extension("bin.tmp");
            fs::write(&tmp, sealed).map_err(|e| SecretError::Store(e.kind().to_string()))?;
            fs::rename(&tmp, &path).map_err(|e| SecretError::Store(e.kind().to_string()))
        }

        /// `Ok(None)` only when the file does not exist; any other read
        /// problem or a failed decryption is an error, never "absent".
        fn fetch(&self, scope: &str, key: &str) -> Result<Option<Vec<u8>>, SecretError> {
            let path = self.path(scope, key)?;
            let sealed = match fs::read(path) {
                Ok(bytes) => bytes,
                Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(None),
                Err(e) => return Err(SecretError::Store(e.kind().to_string())),
            };
            unprotect(&sealed, &Self::entropy(scope)).map(Some)
        }

        /// Writes to a unique temporary file and hard-links it to the final
        /// name: the link fails if the secret already exists, so nothing is
        /// ever overwritten and a half-written file is never visible.
        fn create(&self, scope: &str, key: &str, value: &[u8]) -> Result<bool, SecretError> {
            let path = self.path(scope, key)?;
            let sealed = protect(value, &Self::entropy(scope))?;
            let dir = path.parent().ok_or(SecretError::InvalidKey)?;
            fs::create_dir_all(dir).map_err(|e| SecretError::Store(e.kind().to_string()))?;
            let nonce: u64 = rand::random();
            let tmp = dir.join(format!("{key}.{}.{nonce:x}.new", std::process::id()));
            fs::write(&tmp, sealed).map_err(|e| SecretError::Store(e.kind().to_string()))?;
            let linked = fs::hard_link(&tmp, &path);
            let _ = fs::remove_file(&tmp);
            match linked {
                Ok(()) => Ok(true),
                Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => Ok(false),
                Err(e) => Err(SecretError::Store(e.kind().to_string())),
            }
        }
    }

    impl SecretStore for DpapiStore {
        fn get(&self, provider: ProviderId, key: &str) -> Result<Option<Vec<u8>>, SecretError> {
            self.fetch(provider.as_str(), key)
        }
        fn set(&self, provider: ProviderId, key: &str, value: &[u8]) -> Result<(), SecretError> {
            self.put(provider.as_str(), key, value)
        }
        fn delete(&self, provider: ProviderId, key: &str) -> Result<(), SecretError> {
            let path = self.path(provider.as_str(), key)?;
            match fs::remove_file(path) {
                Ok(()) => Ok(()),
                Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(()),
                Err(e) => Err(SecretError::Store(e.kind().to_string())),
            }
        }
        fn get_orion(&self, key: &str) -> Result<Option<Vec<u8>>, SecretError> {
            self.fetch(ORION_SCOPE, key)
        }
        fn set_orion(&self, key: &str, value: &[u8]) -> Result<(), SecretError> {
            self.put(ORION_SCOPE, key, value)
        }
        fn create_orion(&self, key: &str, value: &[u8]) -> Result<bool, SecretError> {
            self.create(ORION_SCOPE, key, value)
        }
    }

    fn blob(data: &[u8]) -> CRYPT_INTEGER_BLOB {
        CRYPT_INTEGER_BLOB {
            cbData: u32::try_from(data.len()).unwrap_or(u32::MAX),
            pbData: data.as_ptr().cast_mut(),
        }
    }

    fn take_output(out: &CRYPT_INTEGER_BLOB) -> Vec<u8> {
        // SAFETY: DPAPI returned a buffer of `cbData` bytes allocated with
        // LocalAlloc; we copy it and free it exactly once.
        unsafe {
            let bytes = std::slice::from_raw_parts(out.pbData, out.cbData as usize).to_vec();
            let _ = LocalFree(Some(HLOCAL(out.pbData.cast::<c_void>())));
            bytes
        }
    }

    fn protect(plain: &[u8], entropy: &[u8]) -> Result<Vec<u8>, SecretError> {
        let input = blob(plain);
        let extra = blob(entropy);
        let mut out = CRYPT_INTEGER_BLOB::default();
        // SAFETY: the blobs point at live slices for the duration of the call.
        unsafe {
            CryptProtectData(
                &raw const input,
                PCWSTR::null(),
                Some(&raw const extra),
                None,
                None,
                CRYPTPROTECT_UI_FORBIDDEN,
                &raw mut out,
            )
        }
        .map_err(|_| SecretError::Store("DPAPI no pudo proteger el dato".into()))?;
        Ok(take_output(&out))
    }

    fn unprotect(sealed: &[u8], entropy: &[u8]) -> Result<Vec<u8>, SecretError> {
        let input = blob(sealed);
        let extra = blob(entropy);
        let mut out = CRYPT_INTEGER_BLOB::default();
        // SAFETY: as in `protect`.
        unsafe {
            CryptUnprotectData(
                &raw const input,
                None,
                Some(&raw const extra),
                None,
                None,
                CRYPTPROTECT_UI_FORBIDDEN,
                &raw mut out,
            )
        }
        .map_err(|_| SecretError::Corrupt)?;
        Ok(take_output(&out))
    }
}
