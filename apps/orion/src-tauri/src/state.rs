//! The app's shared state: adapters, memory, orchestrator, settings and the
//! one request that may be running.

use std::{
    collections::HashMap,
    path::PathBuf,
    sync::{
        Arc, Mutex, RwLock,
        atomic::{AtomicBool, AtomicU64, Ordering},
    },
    time::{Duration, SystemTime, UNIX_EPOCH},
};

use norbanner_orion::{Error as MemoryError, Memory};
use orion_hub_core::{
    cost::{CostGuard, UserAuthorizations},
    orchestrator::{Limits, Orchestrator},
    personality::Personality,
    provider::ProviderAdapter,
    providers::{
        codex::CodexAdapter,
        gemini::{GeminiAdapter, GeminiConfig},
        gpt::GptAdapter,
        opencode::OpenCodeAdapter,
    },
    secrets::{DpapiStore, SecretStore},
    vault::VaultCipher,
};
use tokio_util::sync::CancellationToken;

use crate::{
    error::UiError,
    settings::{self, Settings},
};

const SHUTDOWN_TIMEOUT: Duration = Duration::from_secs(3);

pub struct AppState {
    pub dir: PathBuf,
    pub adapters: Vec<Arc<dyn ProviderAdapter>>,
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
) -> Arc<Orchestrator> {
    Arc::new(Orchestrator::new(
        adapters.to_vec(),
        Arc::clone(memory),
        CostGuard,
        personality,
        Limits::default(),
        authorizations,
    ))
}

impl AppState {
    /// Opens ORION's own data. Any failure is returned as text; nothing is
    /// deleted or recreated (an existing database or key is never replaced).
    pub fn open(dir: PathBuf) -> Result<Self, String> {
        settings::ensure_dirs(&dir).map_err(|e| format!("carpeta de datos: {e}"))?;
        let settings = settings::load(&dir);
        let store = Arc::new(DpapiStore::new(&dir));
        let cipher = VaultCipher::from_store(store.as_ref()).map_err(|e| e.to_string())?;
        let memory =
            Memory::open_with_cipher(dir.join("memory").join("orion.sqlite3"), Box::new(cipher))
                .map_err(|e| format!("memoria: {e}"))?;
        let memory = Arc::new(Mutex::new(memory));

        let sandbox = dir.join("sandbox");
        let secrets: Arc<dyn SecretStore> = store;
        let adapters: Vec<Arc<dyn ProviderAdapter>> = vec![
            Arc::new(GptAdapter::new(secrets)),
            Arc::new(CodexAdapter::new(sandbox.clone())),
            Arc::new(GeminiAdapter::new(GeminiConfig::new(
                sandbox.clone(),
                settings.gemini_plan_declared_free,
            ))),
            Arc::new(OpenCodeAdapter::new(sandbox)),
        ];
        let orchestrator = build_orchestrator(
            &adapters,
            &memory,
            Personality::load(&dir),
            settings.authorizations.clone(),
        );
        Ok(Self {
            dir,
            adapters,
            memory,
            orchestrator: RwLock::new(orchestrator),
            settings: Mutex::new(settings),
            tokens: Mutex::new(HashMap::new()),
            busy: AtomicBool::new(false),
            closing: AtomicBool::new(false),
            seq: AtomicU64::new(1),
        })
    }

    pub fn orchestrator(&self) -> Result<Arc<Orchestrator>, UiError> {
        self.orchestrator
            .read()
            .map(|o| Arc::clone(&o))
            .map_err(|_| UiError::internal("el orquestador quedó bloqueado"))
    }

    /// The orchestrator keeps the personality inside, so a change rebuilds it
    /// (adapters and memory are shared). Refused while a request runs.
    pub fn replace_personality(&self, personality: Personality) -> Result<(), UiError> {
        if self.busy.load(Ordering::SeqCst) {
            return Err(UiError::new(
                "limit_exceeded",
                "hay una petición en curso; espera a que termine",
            ));
        }
        let auth = self
            .settings
            .lock()
            .map_err(|_| UiError::internal("ajustes bloqueados"))?
            .authorizations
            .clone();
        let fresh = build_orchestrator(&self.adapters, &self.memory, personality, auth);
        *self
            .orchestrator
            .write()
            .map_err(|_| UiError::internal("el orquestador quedó bloqueado"))? = fresh;
        Ok(())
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
        let stops = self.adapters.iter().map(|a| a.shutdown());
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
