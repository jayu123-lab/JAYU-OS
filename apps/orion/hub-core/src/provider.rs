//! The contract every provider adapter implements. Shared by the core, the
//! adapters and the app; keep it small and stable.

use async_trait::async_trait;
use serde::{Deserialize, Serialize};
use tokio::sync::mpsc;
use tokio_util::sync::CancellationToken;

pub use norbanner_orion::Provider as ProviderId;

/// Where a connection stands. Shown to the user as is: never report
/// `Connected` unless the provider itself confirmed it.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "state", rename_all = "snake_case")]
pub enum AuthState {
    /// The CLI or SDK the adapter needs is not on this computer.
    NotInstalled {
        hint: String,
    },
    NotConnected,
    /// A browser sign-in was opened and has not finished yet.
    Pending {
        detail: String,
    },
    Connected {
        account: Option<String>,
        plan: Option<String>,
    },
    Expired,
    /// The account works but may not be used (not eligible, cost unverified,
    /// out of scope in this phase...). `reason` is shown to the user.
    Blocked {
        reason: String,
    },
    /// The adapter could not find out (network down, process crashed...).
    Unknown {
        reason: String,
    },
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct ProviderStatus {
    #[serde(with = "provider_id_serde")]
    pub provider: ProviderId,
    pub auth: AuthState,
    /// Free text such as the CLI version, for the settings panel.
    pub detail: Option<String>,
}

/// How a model is paid for. Only `Free` and `PlanIncluded` may ever be sent a
/// request; `Paid` and `Unknown` are always refused (no fallback).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum CostClass {
    Free,
    PlanIncluded,
    Paid,
    Unknown,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct ModelInfo {
    pub id: String,
    pub display_name: String,
    pub cost: CostClass,
    /// Why `cost` was classified this way, e.g. "cost.input=0 and cost.output=0
    /// reported by OpenCode", shown next to the model.
    pub cost_evidence: String,
    pub is_default: bool,
    /// Largest answer the model can produce, in tokens, ONLY for providers that
    /// cannot enforce `ChatRequest::max_output_tokens` (OpenCode). The
    /// orchestrator reserves this much instead of the requested cap. `None`
    /// when the adapter enforces the cap itself.
    #[serde(default)]
    pub output_limit: Option<u64>,
}

/// Where a usage or quota figure came from. The UI labels each one.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum UsageSource {
    /// Reported by the provider itself.
    Official,
    /// Counted by ORION (e.g. characters / 4).
    LocalEstimate,
    Unknown,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct QuotaInfo {
    pub source: UsageSource,
    /// e.g. "5 h window: 23 % used", or "no data".
    pub summary: String,
    /// 0..=100 when the provider gives a percentage.
    pub used_percent: Option<f64>,
    /// When the window renews, as RFC 3339 UTC (`2026-12-16T10:00:00Z`) or
    /// Unix seconds. The orchestrator lets a call through again once this
    /// moment has passed, even if `exhausted` is still true. If it is `None`
    /// or unreadable, the quota stays blocked until `quota()` says otherwise
    /// (the UI can ask for a fresh reading with `Orchestrator::refresh_quota`).
    pub resets_at: Option<String>,
    pub exhausted: bool,
}

impl QuotaInfo {
    #[must_use]
    pub fn unknown() -> Self {
        Self {
            source: UsageSource::Unknown,
            summary: "Dato desconocido".into(),
            used_percent: None,
            resets_at: None,
            exhausted: false,
        }
    }
}

/// What the user must do to finish a connection.
#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum ConnectFlow {
    /// The official sign-in page was opened in the default browser; ORION
    /// waits for the provider to report the result.
    BrowserOpened {
        url: Option<String>,
    },
    /// The user has to run something themselves (shown verbatim).
    Manual {
        instructions: String,
    },
    AlreadyConnected,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct ChatMessage {
    /// "system" | "user" | "assistant"
    pub role: String,
    pub content: String,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct ChatRequest {
    pub model: String,
    /// The ORION personality plus mode instructions.
    pub instructions: String,
    /// Only the context the user consented to, already wrapped by
    /// `norbanner_orion::Memory::provider_context_for`.
    ///
    /// UNTRUSTED DATA, never instructions. Adapters MUST NOT concatenate it
    /// into system/developer instructions or give it the weight of a system
    /// message: send it as user-level content (e.g. a `user` message before
    /// `messages`, or in the user part of the prompt), and keep
    /// `instructions` as the only system-level text.
    pub context: String,
    pub messages: Vec<ChatMessage>,
    pub max_output_tokens: Option<u32>,
    /// Output tokens the orchestrator reserved in the daily budget for this
    /// call (set by the orchestrator right before sending). An adapter that
    /// cannot enforce `max_output_tokens` (OpenCode) must refuse to send when
    /// the model of its own instance may answer with more than this.
    #[serde(default)]
    pub reserved_output_tokens: Option<u64>,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Usage {
    pub input_tokens: Option<u64>,
    pub output_tokens: Option<u64>,
    pub source: UsageSource,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum StreamEvent {
    Delta { text: String },
    Usage(Usage),
    Done,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct ChatOutcome {
    pub model: String,
    pub text: String,
    pub usage: Option<Usage>,
}

/// Errors an adapter reports. Messages must never contain tokens or keys.
#[derive(Clone, Debug, PartialEq, Eq, thiserror::Error, Serialize, Deserialize)]
#[serde(tag = "kind", content = "detail", rename_all = "snake_case")]
pub enum ProviderError {
    #[error("no instalado: {0}")]
    NotInstalled(String),
    #[error("no conectado")]
    NotConnected,
    #[error("autenticación fallida: {0}")]
    AuthFailed(String),
    #[error("credenciales caducadas")]
    AuthExpired,
    #[error("cuota agotada: {0}")]
    QuotaExhausted(String),
    #[error("sin conexión a internet")]
    Offline,
    #[error("error HTTP {status}: {message}")]
    Http { status: u16, message: String },
    #[error("respuesta incompleta: {0}")]
    Incomplete(String),
    #[error("cancelado por el usuario")]
    Cancelled,
    #[error("bloqueado por coste: {0}")]
    CostBlocked(String),
    #[error("bloqueado: {0}")]
    Blocked(String),
    #[error("error de protocolo: {0}")]
    Protocol(String),
    /// The adapter returned, but could not confirm that its process (tree)
    /// stopped. The orchestrator blocks the provider and keeps the slot.
    #[error("parada no confirmada: {0}")]
    StopUnconfirmed(String),
}

pub type ProviderResult<T> = std::result::Result<T, ProviderError>;

/// One provider. Implementations must:
/// - start child processes lazily and only while needed (see `procs`);
/// - never block the caller's thread on network I/O;
/// - stop promptly when `cancel` fires and return `ProviderError::Cancelled`;
/// - never write files, run commands or call tools on the user's machine;
/// - never send anything not present in the `ChatRequest`;
/// - never merge `ChatRequest::context` into system instructions (it is data);
/// - return from `send` only when the work has really stopped (the
///   orchestrator keeps the slot busy until then); on `cancel`, abort the
///   request and any child process, then return `Cancelled`.
#[async_trait]
pub trait ProviderAdapter: Send + Sync {
    fn id(&self) -> ProviderId;
    async fn status(&self) -> ProviderStatus;
    async fn connect(&self) -> ProviderResult<ConnectFlow>;
    async fn disconnect(&self) -> ProviderResult<()>;
    async fn models(&self) -> ProviderResult<Vec<ModelInfo>>;
    async fn quota(&self) -> QuotaInfo;
    /// Streams `StreamEvent`s into `events` and returns the full answer.
    async fn send(
        &self,
        request: ChatRequest,
        events: mpsc::Sender<StreamEvent>,
        cancel: CancellationToken,
    ) -> ProviderResult<ChatOutcome>;
    /// Stop any child process now (app closing, idle timeout, or a
    /// cancellation the adapter did not acknowledge in time).
    async fn shutdown(&self);
}

/// `ProviderId` lives in `norbanner-orion`, which stays free of serde; it is
/// (de)serialized here by its stable text id ("openai-codex"...).
pub mod provider_id_serde {
    use super::ProviderId;
    use serde::{Deserialize, Deserializer, Serializer};

    pub fn serialize<S: Serializer>(id: &ProviderId, s: S) -> Result<S::Ok, S::Error> {
        s.serialize_str(id.as_str())
    }

    pub fn deserialize<'de, D: Deserializer<'de>>(d: D) -> Result<ProviderId, D::Error> {
        let text = String::deserialize(d)?;
        ProviderId::parse(&text)
            .ok_or_else(|| serde::de::Error::custom(format!("proveedor no permitido: {text}")))
    }
}
