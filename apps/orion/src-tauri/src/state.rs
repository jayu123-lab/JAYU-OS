//! The app's shared state: adapters, memory, orchestrator, settings and the
//! one request that may be running.

use std::{
    collections::HashMap,
    path::{Path, PathBuf},
    sync::{
        Arc, Mutex, RwLock,
        atomic::{AtomicBool, AtomicU64, Ordering},
    },
    time::{Duration, SystemTime, UNIX_EPOCH},
};

use norbanner_orion::{Error as MemoryError, Memory, Provider};
use orion_hub_core::{
    cost::{CostGuard, UserAuthorizations},
    orchestrator::{DispatchGuard, Limits, Orchestrator},
    personality::Personality,
    provider::{ProviderAdapter, ProviderId},
    providers::{
        codex::CodexAdapter,
        gemini::{GeminiAdapter, GeminiConfig},
        gpt::{GptAdapter, GptSessionGuard},
        opencode::OpenCodeAdapter,
    },
    secrets::{DpapiStore, SecretError, SecretStore},
    vault::VaultCipher,
};
use tokio::sync::{OwnedRwLockReadGuard, RwLock as AsyncRwLock};
use tokio_util::sync::CancellationToken;

use crate::{
    error::UiError,
    settings::{self, Settings},
};

const SHUTDOWN_TIMEOUT: Duration = Duration::from_secs(3);
/// Waiting for a replaced adapter to stop (a pending login can take longer).
const REPLACE_TIMEOUT: Duration = Duration::from_secs(15);

pub struct AppState {
    pub dir: PathBuf,
    secrets: Arc<dyn SecretStore>,
    /// One generation counter and save lock for every GPT adapter instance.
    gpt_session: Arc<GptSessionGuard>,
    adapters: RwLock<Vec<Arc<dyn ProviderAdapter>>>,
    /// Commands that use an adapter (connect, disconnect, models, status...)
    /// hold it shared for the whole call; replacing an adapter takes it
    /// exclusively, so no call runs on a retired adapter.
    gate: Arc<AsyncRwLock<()>>,
    /// Slots and blocked providers; created once, shared by every orchestrator
    /// so rebuilding one never re-enables a blocked provider.
    dispatch: Arc<DispatchGuard>,
    pub memory: Arc<Mutex<Memory>>,
    orchestrator: RwLock<Arc<Orchestrator>>,
    pub settings: Mutex<Settings>,
    tokens: Mutex<HashMap<String, CancellationToken>>,
    busy: AtomicBool,
    pub closing: AtomicBool,
    seq: AtomicU64,
}

fn build_orchestrator(
    adapters: &[Arc<dyn ProviderAdapter>],
    memory: &Arc<Mutex<Memory>>,
    personality: Personality,
    authorizations: UserAuthorizations,
    dispatch: &Arc<DispatchGuard>,
) -> Arc<Orchestrator> {
    Arc::new(Orchestrator::new(
        adapters.to_vec(),
        Arc::clone(memory),
        CostGuard,
        personality,
        Limits::default(),
        authorizations,
        Arc::clone(dispatch),
    ))
}

/// The declared GPT/Gemini facts live in the adapters at construction time, so
/// a change builds a fresh adapter of that provider.
fn build_adapter(
    id: ProviderId,
    sandbox: &Path,
    secrets: &Arc<dyn SecretStore>,
    gpt_session: &Arc<GptSessionGuard>,
    settings: &Settings,
) -> Arc<dyn ProviderAdapter> {
    match id {
        ProviderId::OpenAiGpt => Arc::new(GptAdapter::new(
            Arc::clone(secrets),
            settings.gpt_plan_only_confirmed,
            Arc::clone(gpt_session),
        )),
        ProviderId::OpenAiCodex => Arc::new(CodexAdapter::new(sandbox.to_path_buf())),
        ProviderId::GoogleGemini => Arc::new(GeminiAdapter::new(GeminiConfig::new(
            sandbox.to_path_buf(),
            settings.gemini_plan_declared_free,
        ))),
        ProviderId::OpenCode => Arc::new(OpenCodeAdapter::new(sandbox.to_path_buf())),
    }
}

/// Why ORION could not open its memory, in words the user can act on. Nothing
/// is ever deleted or recreated because of these.
pub fn vault_message(error: &SecretError) -> String {
    match error {
        SecretError::MissingMemoryKey => "Falta la clave que protege la memoria de ORION, pero \
            la base de datos existe. ORION no crea otra clave para no dejar el historial \
            ilegible. No se ha borrado nada: restaura la clave (almacén de secretos de \
            Windows de este usuario) o mueve la carpeta de datos."
            .to_owned(),
        SecretError::Corrupt => "La clave que protege la memoria de ORION está dañada. No se \
            ha borrado ni recreado nada."
            .to_owned(),
        other => format!("no se pudo abrir la clave de la memoria: {other}"),
    }
}

impl AppState {
    /// Opens ORION's own data. Any failure is returned as text; nothing is
    /// deleted or recreated (an existing database or key is never replaced).
    pub fn open(dir: PathBuf) -> Result<Self, String> {
        settings::ensure_dirs(&dir).map_err(|e| format!("carpeta de datos: {e}"))?;
        let settings = settings::load(&dir);
        let store = Arc::new(DpapiStore::new(&dir));
        // Decided BEFORE opening: opening creates the database file.
        let database = dir.join("memory").join("orion.sqlite3");
        let cipher =
            VaultCipher::for_database(store.as_ref(), &database).map_err(|e| vault_message(&e))?;
        let memory = Memory::open_with_cipher(database, Box::new(cipher))
            .map_err(|e| format!("memoria: {e}"))?;
        let memory = Arc::new(Mutex::new(memory));

        let sandbox = dir.join("sandbox");
        let secrets: Arc<dyn SecretStore> = store;
        let gpt_session = GptSessionGuard::new();
        let adapters: Vec<Arc<dyn ProviderAdapter>> = Provider::ALL
            .iter()
            .map(|id| build_adapter(*id, &sandbox, &secrets, &gpt_session, &settings))
            .collect();
        let dispatch = DispatchGuard::new(Limits::default().max_concurrency);
        let orchestrator = build_orchestrator(
            &adapters,
            &memory,
            Personality::load(&dir),
            settings.authorizations.clone(),
            &dispatch,
        );
        Ok(Self {
            dir,
            secrets,
            gpt_session,
            adapters: RwLock::new(adapters),
            gate: Arc::new(AsyncRwLock::new(())),
            dispatch,
            memory,
            orchestrator: RwLock::new(orchestrator),
            settings: Mutex::new(settings),
            tokens: Mutex::new(HashMap::new()),
            busy: AtomicBool::new(false),
            closing: AtomicBool::new(false),
            seq: AtomicU64::new(1),
        })
    }

    /// A snapshot of the adapters (cheap `Arc` clones).
    pub fn adapters(&self) -> Vec<Arc<dyn ProviderAdapter>> {
        self.adapters
            .read()
            .map(|a| a.clone())
            .unwrap_or_else(|poisoned| poisoned.into_inner().clone())
    }

    /// Shared hold on the adapters for the duration of one command. Take it
    /// BEFORE choosing the adapter, and keep it until the call returns.
    /// Waits while an adapter is being replaced (bounded).
    pub async fn lease(&self) -> Result<AdapterLease, UiError> {
        let guard = tokio::time::timeout(REPLACE_TIMEOUT, Arc::clone(&self.gate).read_owned())
            .await
            .map_err(|_| UiError::busy())?;
        Ok(AdapterLease {
            adapters: self.adapters(),
            _guard: guard,
        })
    }

    pub fn orchestrator(&self) -> Result<Arc<Orchestrator>, UiError> {
        self.orchestrator
            .read()
            .map(|o| Arc::clone(&o))
            .map_err(|_| UiError::internal("el orquestador quedó bloqueado"))
    }

    /// Takes the single request slot for a state change, so no request can
    /// start meanwhile. Refused if one runs or an adapter still holds a slot
    /// (a cancelled call frees it only when the adapter really returned).
    fn exclusive(&self) -> Result<Exclusive<'_>, UiError> {
        if self
            .busy
            .compare_exchange(false, true, Ordering::SeqCst, Ordering::SeqCst)
            .is_err()
        {
            return Err(UiError::busy());
        }
        let guard = Exclusive { state: self };
        if self.orchestrator()?.is_busy() {
            return Err(UiError::busy());
        }
        Ok(guard)
    }

    /// The orchestrator keeps the personality inside, so a change rebuilds it
    /// (adapters and memory are shared). Refused while a request runs.
    pub fn replace_personality(&self, personality: Personality) -> Result<(), UiError> {
        let _exclusive = self.exclusive()?;
        let auth = self
            .settings
            .lock()
            .map_err(|_| UiError::internal("ajustes bloqueados"))?
            .authorizations
            .clone();
        let fresh = build_orchestrator(
            &self.adapters(),
            &self.memory,
            personality,
            auth,
            &self.dispatch,
        );
        *self
            .orchestrator
            .write()
            .map_err(|_| UiError::internal("el orquestador quedó bloqueado"))? = fresh;
        Ok(())
    }

    /// Changes one of the user's declarations (the only two names allowed),
    /// saves it and rebuilds the affected adapter and the orchestrator.
    /// Refused while a request runs; nothing changes if saving fails.
    pub async fn set_declaration(&self, name: &str, value: bool) -> Result<Declarations, UiError> {
        let provider = match name {
            "gpt_plan_only_confirmed" => ProviderId::OpenAiGpt,
            "gemini_plan_declared_free" => ProviderId::GoogleGemini,
            _ => return Err(UiError::invalid("declaración no permitida")),
        };
        // The slot is held through the whole replacement, so no request can
        // start (or take the old orchestrator) in between.
        let _exclusive = self.exclusive()?;
        // No command may be using an adapter while it is replaced (waits for
        // the ones in flight, and refuses to wait forever).
        let _gate = tokio::time::timeout(REPLACE_TIMEOUT, self.gate.write())
            .await
            .map_err(|_| UiError::busy())?;
        // The old adapter must be fully stopped (a login in progress included)
        // BEFORE the new one is published. If it does not stop, nothing changes.
        let old = self.adapters().into_iter().find(|a| a.id() == provider);
        if let Some(old) = &old
            && tokio::time::timeout(REPLACE_TIMEOUT, old.shutdown())
                .await
                .is_err()
        {
            return Err(UiError::new(
                "timeout",
                "el proveedor no terminó de cerrarse; no se cambió nada",
            ));
        }
        {
            // Held until the end so a concurrent settings save cannot be lost.
            let mut current = self
                .settings
                .lock()
                .map_err(|_| UiError::internal("ajustes bloqueados"))?;
            let mut next = current.clone();
            match provider {
                ProviderId::OpenAiGpt => next.gpt_plan_only_confirmed = value,
                _ => next.gemini_plan_declared_free = value,
            }
            settings::save(&self.dir, &next).map_err(|e| {
                UiError::internal(&format!("no se pudo guardar settings.json: {}", e.kind()))
            })?;
            let fresh = build_adapter(
                provider,
                &self.dir.join("sandbox"),
                &self.secrets,
                &self.gpt_session,
                &next,
            );
            let snapshot = {
                let mut guard = self
                    .adapters
                    .write()
                    .map_err(|_| UiError::internal("adaptadores bloqueados"))?;
                if let Some(slot) = guard.iter_mut().find(|a| a.id() == provider) {
                    *slot = fresh;
                }
                guard.clone()
            };
            let rebuilt = build_orchestrator(
                &snapshot,
                &self.memory,
                Personality::load(&self.dir),
                next.authorizations.clone(),
                &self.dispatch,
            );
            *self
                .orchestrator
                .write()
                .map_err(|_| UiError::internal("el orquestador quedó bloqueado"))? = rebuilt;
            *current = next;
        }
        self.declarations()
    }

    pub fn declarations(&self) -> Result<Declarations, UiError> {
        let s = self
            .settings
            .lock()
            .map_err(|_| UiError::internal("ajustes bloqueados"))?;
        Ok(Declarations {
            gpt_plan_only_confirmed: s.gpt_plan_only_confirmed,
            gemini_plan_declared_free: s.gemini_plan_declared_free,
        })
    }

    pub fn with_memory<T>(
        &self,
        f: impl FnOnce(&Memory) -> Result<T, MemoryError>,
    ) -> Result<T, UiError> {
        let guard = self
            .memory
            .lock()
            .map_err(|_| UiError::internal("la memoria quedó bloqueada"))?;
        f(&guard).map_err(UiError::from)
    }

    /// Reserves the single request slot. `None` if one is already running.
    pub fn begin_request(self: &Arc<Self>) -> Option<RequestSlot> {
        if self.closing.load(Ordering::SeqCst)
            || self
                .busy
                .compare_exchange(false, true, Ordering::SeqCst, Ordering::SeqCst)
                .is_err()
        {
            return None;
        }
        let nanos = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map_or(0, |d| d.subsec_nanos());
        let id = format!(
            "req-{}-{:08x}",
            self.seq.fetch_add(1, Ordering::SeqCst),
            nanos ^ std::process::id().rotate_left(16)
        );
        let token = CancellationToken::new();
        if let Ok(mut map) = self.tokens.lock() {
            map.insert(id.clone(), token.clone());
        }
        Some(RequestSlot {
            state: Arc::clone(self),
            id,
            token,
        })
    }

    pub fn cancel(&self, request_id: &str) {
        if let Ok(map) = self.tokens.lock()
            && let Some(token) = map.get(request_id)
        {
            token.cancel();
        }
    }

    /// Cancels what runs and stops every child process of the adapters.
    pub async fn shutdown(&self) {
        if let Ok(map) = self.tokens.lock() {
            for token in map.values() {
                token.cancel();
            }
        }
        let adapters = self.adapters();
        let stops = adapters.iter().map(|a| a.shutdown());
        let _ = tokio::time::timeout(SHUTDOWN_TIMEOUT, futures_util::future::join_all(stops)).await;
    }

    pub fn save_settings(&self, update: impl FnOnce(&mut Settings)) -> Result<(), UiError> {
        let mut guard = self
            .settings
            .lock()
            .map_err(|_| UiError::internal("ajustes bloqueados"))?;
        let mut next = guard.clone();
        update(&mut next);
        settings::save(&self.dir, &next).map_err(|e| {
            UiError::internal(&format!("no se pudo guardar settings.json: {}", e.kind()))
        })?;
        self.orchestrator()?
            .set_authorizations(next.authorizations.clone());
        *guard = next;
        Ok(())
    }
}

/// The adapters as they were when the lease was taken, plus the shared hold
/// that keeps them from being replaced meanwhile.
pub struct AdapterLease {
    adapters: Vec<Arc<dyn ProviderAdapter>>,
    _guard: OwnedRwLockReadGuard<()>,
}

impl AdapterLease {
    pub fn all(&self) -> Vec<Arc<dyn ProviderAdapter>> {
        self.adapters.clone()
    }

    pub fn adapter(&self, provider: ProviderId) -> Option<Arc<dyn ProviderAdapter>> {
        self.adapters.iter().find(|a| a.id() == provider).cloned()
    }
}

/// The user's two declarations, as the UI reads them.
#[derive(Clone, Copy, Debug, serde::Serialize)]
pub struct Declarations {
    pub gpt_plan_only_confirmed: bool,
    pub gemini_plan_declared_free: bool,
}

/// Frees the slot taken by `AppState::exclusive`.
struct Exclusive<'a> {
    state: &'a AppState,
}

impl Drop for Exclusive<'_> {
    fn drop(&mut self) {
        self.state.busy.store(false, Ordering::SeqCst);
    }
}

/// Holds the request slot; freed (token removed, slot open) on drop, also if
/// the task panics.
pub struct RequestSlot {
    state: Arc<AppState>,
    pub id: String,
    pub token: CancellationToken,
}

impl Drop for RequestSlot {
    fn drop(&mut self) {
        if let Ok(mut map) = self.state.tokens.lock() {
            map.remove(&self.id);
        }
        self.state.busy.store(false, Ordering::SeqCst);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn startup_messages_say_nothing_was_touched() {
        let missing = vault_message(&SecretError::MissingMemoryKey);
        assert!(missing.contains("No se ha borrado nada"));
        let corrupt = vault_message(&SecretError::Corrupt);
        assert!(corrupt.contains("dañada") && corrupt.contains("ni recreado"));
    }

    #[test]
    fn every_provider_gets_an_adapter_of_its_own_id() {
        let secrets: Arc<dyn SecretStore> = Arc::new(orion_hub_core::secrets::MemoryStore::new());
        let dir = std::env::temp_dir();
        for id in Provider::ALL {
            let adapter = build_adapter(
                id,
                &dir,
                &secrets,
                &GptSessionGuard::new(),
                &Settings::default(),
            );
            assert_eq!(adapter.id(), id);
        }
    }

    fn test_state() -> Arc<AppState> {
        let secrets: Arc<dyn SecretStore> = Arc::new(orion_hub_core::secrets::MemoryStore::new());
        let dir = std::env::temp_dir().join("orion-state-test");
        let gpt_session = GptSessionGuard::new();
        let settings = Settings::default();
        let adapters: Vec<Arc<dyn ProviderAdapter>> = Provider::ALL
            .iter()
            .map(|id| build_adapter(*id, &dir, &secrets, &gpt_session, &settings))
            .collect();
        let memory = Arc::new(Mutex::new(Memory::in_memory().unwrap()));
        let dispatch = DispatchGuard::new(Limits::default().max_concurrency);
        let orchestrator = build_orchestrator(
            &adapters,
            &memory,
            Personality::default(),
            settings.authorizations.clone(),
            &dispatch,
        );
        Arc::new(AppState {
            dir,
            secrets,
            gpt_session,
            adapters: RwLock::new(adapters),
            gate: Arc::new(AsyncRwLock::new(())),
            dispatch,
            memory,
            orchestrator: RwLock::new(orchestrator),
            settings: Mutex::new(settings),
            tokens: Mutex::new(HashMap::new()),
            busy: AtomicBool::new(false),
            closing: AtomicBool::new(false),
            seq: AtomicU64::new(1),
        })
    }

    #[test]
    fn a_request_and_a_state_change_exclude_each_other() {
        let state = test_state();
        let slot = state.begin_request().expect("slot");
        assert!(state.exclusive().is_err());
        assert!(state.replace_personality(Personality::default()).is_err());
        drop(slot);
        {
            let _exclusive = state.exclusive().expect("exclusive");
            assert!(state.begin_request().is_none());
        }
        assert!(state.begin_request().is_some());
    }
}
