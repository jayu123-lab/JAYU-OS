//! The orchestrator: one request in, at most the calls the user asked for.
//!
//! Rules enforced here, in code:
//! - Individual: one provider chosen by the user.
//! - Cross-review: only when the user asks for it for one concrete answer.
//! - Council: only with explicit authorization, at most 3 distinct providers
//!   counting members AND synthesizer, at most 2 at a time, one single round,
//!   plus one synthesis call to the provider the user picked. No model talks
//!   to another model beyond that. A member out of quota stops the Council.
//! - There is no code that switches provider or account by itself: a blocked,
//!   failed or out-of-quota call stops and reports.
//! - Every delivery goes through one pipeline: take a slot, prepare (context
//!   and checks), final gate (consent and authorization re-read, pace, loop
//!   detection, token reservation) with no `await` before the adapter is
//!   called, send, and always settle the token budget. A slot is only freed
//!   when the adapter really returned (or was shut down).
//! - Cancelled or incomplete answers are NOT saved: a cut-off text must not
//!   pollute the context of later requests (the UI already showed it live).

use std::{
    collections::VecDeque,
    panic::AssertUnwindSafe,
    sync::{
        Arc, Mutex,
        atomic::{AtomicBool, AtomicU64, AtomicUsize, Ordering},
    },
    time::{Duration, Instant, SystemTime, UNIX_EPOCH},
};

use futures_util::FutureExt;
use norbanner_orion::{Error as MemoryError, Memory, Origin, Verdict};
use serde::{Deserialize, Serialize};
use tokio::sync::{OwnedSemaphorePermit, Semaphore, mpsc};
use tokio_util::sync::CancellationToken;

use crate::{
    consent::{self, ContextBuild},
    cost::{CostGuard, UserAuthorizations},
    personality::{ChatMode, Personality, provider_display},
    provider::{
        ChatMessage, ChatRequest, ModelInfo, ProviderAdapter, ProviderError, ProviderId, QuotaInfo,
        StreamEvent, Usage, UsageSource,
    },
    redact::redact,
};

pub const COUNCIL_NOTICE: &str = "El consenso entre modelos no garantiza la verdad.";
/// After a cancel, how long the adapter gets to acknowledge it on its own.
const CANCEL_WAIT: Duration = Duration::from_secs(5);
/// How long `adapter.shutdown()` itself may take. The adapters give their stop
/// 10 s (`lifecycle::SHUTDOWN_DEADLINE`); this is the orchestrator's own limit,
/// so a `shutdown()` that hangs can never hold the call (or the slot) hostage.
const SHUTDOWN_CALL_WAIT: Duration = Duration::from_secs(15);
/// After `adapter.shutdown()`, how long until the call is dropped for good.
const SHUTDOWN_WAIT: Duration = Duration::from_secs(2);

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Limits {
    pub max_requests_per_minute: u32,
    pub max_concurrency: usize,
    pub max_providers_council: usize,
    pub max_output_tokens: u32,
    pub max_context_chars: usize,
    /// Always 1: the Council has a single round.
    pub max_rounds: u8,
    /// A request repeated this many times inside `loop_window_secs` is a loop.
    pub loop_threshold: i64,
    pub loop_window_secs: i64,
}

impl Default for Limits {
    fn default() -> Self {
        Self {
            max_requests_per_minute: 20,
            max_concurrency: 2,
            max_providers_council: 3,
            max_output_tokens: 1024,
            max_context_chars: 8000,
            max_rounds: 1,
            loop_threshold: 3,
            loop_window_secs: 60,
        }
    }
}

impl Limits {
    /// Hard ceilings: configuration can lower them, never raise them.
    #[must_use]
    pub fn normalized(mut self) -> Self {
        self.max_concurrency = self.max_concurrency.clamp(1, 2);
        self.max_providers_council = self.max_providers_council.clamp(1, 3);
        self.max_rounds = 1;
        self.max_requests_per_minute = self.max_requests_per_minute.max(1);
        self
    }
}

#[derive(Clone, Debug, PartialEq, Eq, thiserror::Error)]
pub enum HubError {
    #[error("{0}")]
    Provider(ProviderError),
    #[error("cancelado por el usuario")]
    Cancelled,
    #[error("la misma petición se ha repetido demasiadas veces; se detuvo para evitar un bucle")]
    LoopDetected,
    #[error("demasiadas peticiones por minuto; espera un momento")]
    RateLimited,
    #[error("este proveedor no tiene tu consentimiento para recibir esta conversación")]
    ConsentRequired,
    #[error("el Consejo necesita tu autorización explícita")]
    CouncilNotAuthorized,
    #[error("la revisión cruzada solo se hace si la pides expresamente")]
    CrossReviewNotRequested,
    #[error("Consejo no válido: {0}")]
    InvalidCouncil(String),
    #[error("proveedor no disponible: {0}")]
    UnknownProvider(String),
    #[error("mensaje no encontrado: {0}")]
    UnknownMessage(i64),
    #[error("memoria: {0}")]
    Memory(String),
}

impl From<ProviderError> for HubError {
    fn from(error: ProviderError) -> Self {
        match error {
            ProviderError::Cancelled => HubError::Cancelled,
            other => HubError::Provider(other),
        }
    }
}

fn memory_error(error: MemoryError) -> HubError {
    match error {
        MemoryError::LoopDetected => HubError::LoopDetected,
        MemoryError::ConsentRequired(_) | MemoryError::SharingNotAllowed => {
            HubError::ConsentRequired
        }
        MemoryError::QuotaExceeded(name) => HubError::Provider(ProviderError::QuotaExhausted(
            format!("presupuesto diario local de {name} agotado"),
        )),
        other => HubError::Memory(redact(&other.to_string())),
    }
}

/// What the UI paints the sphere from.
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct HubEvent {
    pub request_id: u64,
    pub provider: String,
    pub model: String,
    #[serde(flatten)]
    pub kind: HubEventKind,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum HubEventKind {
    Started,
    Delta {
        text: String,
    },
    Usage {
        input_tokens: Option<u64>,
        output_tokens: Option<u64>,
        source: UsageSource,
    },
    Done,
    Error {
        message: String,
    },
    Cancelled,
}

impl HubEventKind {
    /// Sphere state: "processing", "responding", "idle" or "error".
    #[must_use]
    pub fn sphere_state(&self) -> &'static str {
        match self {
            HubEventKind::Started | HubEventKind::Usage { .. } => "processing",
            HubEventKind::Delta { .. } => "responding",
            HubEventKind::Done | HubEventKind::Cancelled => "idle",
            HubEventKind::Error { .. } => "error",
        }
    }
}

#[derive(Clone, Debug)]
pub struct Seat {
    pub provider: ProviderId,
    pub model: String,
}

#[derive(Clone, Debug)]
pub struct ChatInput {
    pub conversation: i64,
    pub provider: ProviderId,
    pub model: String,
    pub message: String,
}

#[derive(Clone, Debug)]
pub struct CrossReviewInput {
    pub conversation: i64,
    pub reviewer: Seat,
    /// The stored assistant answer to review.
    pub message_id: i64,
    /// What the user wants checked; a default is used when absent.
    pub question: Option<String>,
    /// Must be true: set only when the user pressed "review".
    pub user_requested: bool,
}

#[derive(Clone, Debug)]
pub struct CouncilInput {
    pub conversation: i64,
    pub message: String,
    pub members: Vec<Seat>,
    /// Provider that writes the synthesis, chosen by the user.
    pub synthesizer: Seat,
    /// Must be true: set only when the user authorized this Council.
    pub authorized: bool,
}

#[derive(Clone, Debug)]
pub struct Answer {
    pub provider: ProviderId,
    pub model: String,
    pub text: String,
    /// Real usage, or a local estimate (`source == LocalEstimate`).
    pub usage: Usage,
    pub message_id: i64,
    /// Set when no history was sent for lack of consent.
    pub context_notice: Option<String>,
    /// e.g. "Modelo X de Y con la personalidad ORION".
    pub label: String,
}

#[derive(Clone, Debug)]
pub struct ReviewOutcome {
    pub answer: Answer,
    pub verdict: Verdict,
    pub reviewed_message_id: i64,
}

#[derive(Clone, Debug)]
pub struct MemberResult {
    pub provider: ProviderId,
    pub model: String,
    pub outcome: Result<Answer, HubError>,
}

#[derive(Clone, Debug)]
pub struct CouncilResult {
    pub members: Vec<MemberResult>,
    /// `None` when no member answered (nothing to synthesize).
    pub synthesis: Option<Result<Answer, HubError>>,
    pub notice: &'static str,
}

/// Everything the final gate and the send need, built after taking a slot.
struct Prepared {
    request_id: u64,
    conversation: i64,
    provider: ProviderId,
    adapter: Arc<dyn ProviderAdapter>,
    info: ModelInfo,
    request: ChatRequest,
    notice: Option<String>,
    /// History was put in `request.context` (consent was there at build time).
    shared: bool,
    require_consent: bool,
    fingerprint: String,
}

/// Tokens reserved in the daily budget for one call; always settled.
struct Reservation {
    day: String,
    reserved: i64,
    /// When the pace limiter was charged, to undo it if the call is refused.
    paced_at: Option<Instant>,
}

struct Raw {
    model: String,
    text: String,
    usage: Usage,
}

/// What to send, to whom. One per delivery.
struct Job<'a> {
    conversation: i64,
    seat: &'a Seat,
    mode: ChatMode,
    content: String,
    loop_key: String,
    require_consent: bool,
}

/// Execution slots and blocked providers. ONE instance lives as long as ORION
/// (the app creates it once and hands it to every orchestrator it builds), so
/// rebuilding the orchestrator (personality, declarations) never re-enables a
/// poisoned provider nor frees a slot kept by a call that never confirmed its
/// stop. Only restarting ORION does.
pub struct DispatchGuard {
    slots: Arc<Semaphore>,
    max: usize,
    /// Providers whose adapter never returned, or never confirmed that its
    /// process stopped. They accept no new sends until ORION restarts.
    poisoned: Mutex<Vec<ProviderId>>,
}

impl DispatchGuard {
    #[must_use]
    pub fn new(max_concurrency: usize) -> Arc<Self> {
        let max = max_concurrency.clamp(1, 2);
        Arc::new(Self {
            slots: Arc::new(Semaphore::new(max)),
            max,
            poisoned: Mutex::new(Vec::new()),
        })
    }

    /// Slots in use right now.
    #[must_use]
    pub fn busy(&self) -> usize {
        self.max.saturating_sub(self.slots.available_permits())
    }

    /// Fail closed: a poisoned lock counts as poisoned.
    #[must_use]
    pub fn is_poisoned(&self, provider: ProviderId) -> bool {
        self.poisoned
            .lock()
            .map_or(true, |list| list.contains(&provider))
    }

    pub fn poison(&self, provider: ProviderId) {
        if let Ok(mut list) = self.poisoned.lock()
            && !list.contains(&provider)
        {
            list.push(provider);
        }
    }
}

pub struct Orchestrator {
    adapters: Vec<Arc<dyn ProviderAdapter>>,
    memory: Arc<Mutex<Memory>>,
    guard: CostGuard,
    personality: Personality,
    limits: Limits,
    authorizations: Mutex<UserAuthorizations>,
    sink: Mutex<Option<mpsc::Sender<HubEvent>>>,
    recent_calls: Mutex<VecDeque<Instant>>,
    next_request: AtomicU64,
    /// Execution slots (shared by every call: chat, review, Council,
    /// synthesis) and blocked providers; outlives this orchestrator.
    dispatch: Arc<DispatchGuard>,
}

fn estimate_tokens(chars: usize) -> u64 {
    (u64::try_from(chars).unwrap_or(u64::MAX) / 4).max(1)
}

/// The usage to settle: the provider's figures, with any missing amount
/// estimated (never counted as 0) and the source downgraded when so.
fn complete_usage(reported: Option<Usage>, estimated_in: u64, estimated_out: u64) -> Usage {
    match reported {
        Some(u) if u.input_tokens.is_some() && u.output_tokens.is_some() => u,
        Some(u) if u.input_tokens.is_some() || u.output_tokens.is_some() => Usage {
            input_tokens: u.input_tokens.or(Some(estimated_in)),
            output_tokens: u.output_tokens.or(Some(estimated_out)),
            source: UsageSource::LocalEstimate,
        },
        _ => Usage {
            input_tokens: Some(estimated_in),
            output_tokens: Some(estimated_out),
            source: UsageSource::LocalEstimate,
        },
    }
}

fn to_i64(tokens: u64) -> i64 {
    i64::try_from(tokens).unwrap_or(i64::MAX)
}

fn now_secs() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |d| i64::try_from(d.as_secs()).unwrap_or(0))
}

/// UTC date as YYYY-MM-DD, for the daily token budget.
#[must_use]
pub fn today_utc() -> String {
    let secs = now_secs();
    let z = secs / 86_400 + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z.rem_euclid(146_097);
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let day = doy - (153 * mp + 2) / 5 + 1;
    let month = if mp < 10 { mp + 3 } else { mp - 9 };
    let year = yoe + era * 400 + i64::from(month <= 2);
    format!("{year:04}-{month:02}-{day:02}")
}

fn days_from_civil(year: i64, month: i64, day: i64) -> i64 {
    let y = if month <= 2 { year - 1 } else { year };
    let era = y.div_euclid(400);
    let yoe = y - era * 400;
    let mp = if month > 2 { month - 3 } else { month + 9 };
    let doy = (153 * mp + 2) / 5 + day - 1;
    let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
    era * 146_097 + doe - 719_468
}

/// `resets_at` as Unix seconds. Accepts RFC 3339 (`2026-12-16T10:00:00Z`,
/// with fraction or `+01:00` offset) and plain Unix seconds or milliseconds.
#[must_use]
pub fn parse_reset(text: &str) -> Option<i64> {
    let text = text.trim();
    if text.is_empty() || !text.is_ascii() {
        return None;
    }
    if text.bytes().all(|b| b.is_ascii_digit()) {
        let n: i64 = text.parse().ok()?;
        return Some(if n > 100_000_000_000 { n / 1000 } else { n });
    }
    let b = text.as_bytes();
    let num = |from: usize, to: usize| -> Option<i64> {
        let part = text.get(from..to)?;
        if part.bytes().all(|c| c.is_ascii_digit()) {
            part.parse().ok()
        } else {
            None
        }
    };
    if b.len() < 20
        || b[4] != b'-'
        || b[7] != b'-'
        || !matches!(b[10], b'T' | b't' | b' ')
        || b[13] != b':'
        || b[16] != b':'
    {
        return None;
    }
    let (year, month, day) = (num(0, 4)?, num(5, 7)?, num(8, 10)?);
    let (hour, minute, second) = (num(11, 13)?, num(14, 16)?, num(17, 19)?);
    if !(1..=12).contains(&month)
        || !(1..=31).contains(&day)
        || hour > 23
        || minute > 59
        || second > 60
    {
        return None;
    }
    let mut rest = &text[19..];
    if let Some(fraction) = rest.strip_prefix('.') {
        let digits = fraction.bytes().take_while(u8::is_ascii_digit).count();
        rest = &fraction[digits..];
    }
    let offset = match rest.as_bytes() {
        [b'Z' | b'z'] => 0,
        [sign @ (b'+' | b'-'), _, _, b':', _, _] => {
            let hours = rest[1..3].parse::<i64>().ok()?;
            let minutes = rest[4..6].parse::<i64>().ok()?;
            let total = hours * 3600 + minutes * 60;
            if *sign == b'+' { total } else { -total }
        }
        _ => return None,
    };
    Some(days_from_civil(year, month, day) * 86_400 + hour * 3600 + minute * 60 + second - offset)
}

/// A quota reported as exhausted blocks the call, unless its renewal time is
/// known and already passed (a cached "exhausted" must not block forever).
fn quota_blocks(quota: &QuotaInfo) -> bool {
    if !quota.exhausted {
        return false;
    }
    !quota
        .resets_at
        .as_deref()
        .and_then(parse_reset)
        .is_some_and(|at| now_secs() >= at)
}

fn is_quota_error(error: &HubError) -> bool {
    matches!(error, HubError::Provider(ProviderError::QuotaExhausted(_)))
}

/// Wraps text from another model so a provider treats it as data. Every `<`
/// of the content is escaped, so it cannot open or close any tag.
fn data_block(provider: ProviderId, model: &str, text: &str) -> String {
    let safe = text.replace('<', "&lt;");
    let model = model.replace(['"', '<', '>', '\n', '\r'], "'");
    format!(
        "<data origin=\"other-model\" provider=\"{}\" model=\"{model}\">\n{safe}\n</data>",
        provider.as_str(),
    )
}

fn parse_verdict(reply: &str) -> Verdict {
    for line in reply.lines() {
        let upper = line.trim().to_uppercase();
        if let Some(rest) = upper.strip_prefix("VEREDICTO:") {
            return if rest.contains("DESACUERDO") {
                Verdict::Disagree
            } else if rest.contains("NO CLARO") {
                Verdict::Unclear
            } else if rest.contains("ACUERDO") {
                Verdict::Agree
            } else {
                Verdict::Unclear
            };
        }
    }
    Verdict::Unclear
}

impl Orchestrator {
    #[must_use]
    pub fn new(
        adapters: Vec<Arc<dyn ProviderAdapter>>,
        memory: Arc<Mutex<Memory>>,
        guard: CostGuard,
        personality: Personality,
        limits: Limits,
        authorizations: UserAuthorizations,
        dispatch: Arc<DispatchGuard>,
    ) -> Self {
        let limits = limits.normalized();
        Self {
            adapters,
            memory,
            guard,
            personality,
            dispatch,
            limits,
            authorizations: Mutex::new(authorizations),
            sink: Mutex::new(None),
            recent_calls: Mutex::new(VecDeque::new()),
            next_request: AtomicU64::new(1),
        }
    }

    #[must_use]
    pub fn limits(&self) -> &Limits {
        &self.limits
    }

    /// Slots in use right now. A slot is freed only when the adapter really
    /// returned (or was shut down), never merely because the user cancelled.
    #[must_use]
    pub fn busy(&self) -> usize {
        self.dispatch.busy()
    }

    /// True while any call still holds a slot.
    #[must_use]
    pub fn is_busy(&self) -> bool {
        self.busy() > 0
    }

    pub fn set_authorizations(&self, authorizations: UserAuthorizations) {
        if let Ok(mut guard) = self.authorizations.lock() {
            *guard = authorizations;
        }
    }

    /// Where `HubEvent`s go. Use a channel with room for a whole answer.
    pub fn set_event_sink(&self, sink: Option<mpsc::Sender<HubEvent>>) {
        if let Ok(mut guard) = self.sink.lock() {
            *guard = sink;
        }
    }

    /// A fresh quota reading, for the UI's "update" button. The adapter must
    /// answer from the provider, not from a cache. Needs no generation.
    pub async fn refresh_quota(&self, provider: ProviderId) -> Result<QuotaInfo, HubError> {
        Ok(self.adapter(provider)?.quota().await)
    }

    fn mem<T>(&self, f: impl FnOnce(&Memory) -> Result<T, MemoryError>) -> Result<T, HubError> {
        let guard = self
            .memory
            .lock()
            .map_err(|_| HubError::Memory("la memoria quedó bloqueada".into()))?;
        f(&guard).map_err(memory_error)
    }

    /// Fails when the provider's adapter did not confirm a stop earlier.
    fn ensure_not_poisoned(&self, provider: ProviderId) -> Result<(), HubError> {
        if self.dispatch.is_poisoned(provider) {
            return Err(HubError::Provider(ProviderError::Blocked(
                "el proveedor no confirmó la parada; reinicia ORION".into(),
            )));
        }
        Ok(())
    }

    fn poison(&self, provider: ProviderId) {
        self.dispatch.poison(provider);
    }

    fn adapter(&self, provider: ProviderId) -> Result<Arc<dyn ProviderAdapter>, HubError> {
        self.adapters
            .iter()
            .find(|a| a.id() == provider)
            .cloned()
            .ok_or_else(|| HubError::UnknownProvider(provider.as_str().to_owned()))
    }

    fn event(request_id: u64, provider: ProviderId, model: &str, kind: HubEventKind) -> HubEvent {
        HubEvent {
            request_id,
            provider: provider.as_str().to_owned(),
            model: model.to_owned(),
            kind,
        }
    }

    async fn emit(&self, request_id: u64, provider: ProviderId, model: &str, kind: HubEventKind) {
        let sink = self.sink.lock().ok().and_then(|g| g.clone());
        let Some(sink) = sink else { return };
        let event = Self::event(request_id, provider, model, kind);
        if matches!(event.kind, HubEventKind::Delta { .. }) {
            let _ = sink.try_send(event);
        } else {
            let _ = sink.send(event).await;
        }
    }

    /// Like `emit` but never waits: used between the final gate and the send,
    /// where nothing may be awaited.
    fn emit_now(&self, request_id: u64, provider: ProviderId, model: &str, kind: HubEventKind) {
        let sink = self.sink.lock().ok().and_then(|g| g.clone());
        if let Some(sink) = sink {
            let _ = sink.try_send(Self::event(request_id, provider, model, kind));
        }
    }

    /// Charges the pace limiter. Returns the instant to undo it with.
    fn rate_limit(&self) -> Result<Instant, HubError> {
        let mut calls = self
            .recent_calls
            .lock()
            .map_err(|_| HubError::Memory("límite de ritmo bloqueado".into()))?;
        let now = Instant::now();
        while calls
            .front()
            .is_some_and(|t| now.duration_since(*t) >= Duration::from_secs(60))
        {
            calls.pop_front();
        }
        if calls.len() >= self.limits.max_requests_per_minute as usize {
            return Err(HubError::RateLimited);
        }
        calls.push_back(now);
        Ok(now)
    }

    fn undo_rate_limit(&self, at: Instant) {
        if let Ok(mut calls) = self.recent_calls.lock()
            && let Some(position) = calls.iter().position(|t| *t == at)
        {
            calls.remove(position);
        }
    }

    /// Waits for a slot; cancelling while waiting gives up without sending.
    async fn acquire(&self, cancel: &CancellationToken) -> Result<OwnedSemaphorePermit, HubError> {
        tokio::select! {
            biased;
            () = cancel.cancelled() => Err(HubError::Cancelled),
            permit = Arc::clone(&self.dispatch.slots).acquire_owned() => {
                permit.map_err(|_| HubError::Cancelled)
            }
        }
    }

    /// Cost and authorization, read NOW (not a copy taken earlier).
    fn check_cost(&self, provider: ProviderId, info: &ModelInfo) -> Result<(), HubError> {
        let auth = self
            .authorizations
            .lock()
            .map_err(|_| HubError::Memory("autorizaciones bloqueadas".into()))?
            .clone();
        self.guard.check(provider, info, &auth)?;
        Ok(())
    }

    /// Builds the request after a slot was taken. Nothing is stored, paced or
    /// reserved here and nothing leaves the computer.
    async fn prepare(&self, job: &Job<'_>) -> Result<Prepared, HubError> {
        let seat = job.seat;
        let provider = seat.provider;
        self.ensure_not_poisoned(provider)?;
        let adapter = self.adapter(provider)?;
        let models = adapter.models().await?;
        let info = models
            .into_iter()
            .find(|m| m.id == seat.model)
            .ok_or_else(|| {
                HubError::Provider(ProviderError::CostBlocked(format!(
                    "el modelo {} no figura en la lista del proveedor",
                    seat.model
                )))
            })?;
        self.check_cost(provider, &info)?;

        let quota = adapter.quota().await;
        if quota_blocks(&quota) {
            return Err(HubError::Provider(ProviderError::QuotaExhausted(redact(
                &quota.summary,
            ))));
        }

        let ContextBuild {
            context,
            shared,
            notice,
        } = self.mem(|m| {
            consent::build_context(m, job.conversation, provider, self.limits.max_context_chars)
        })?;
        if job.require_consent && !shared {
            return Err(HubError::ConsentRequired);
        }
        // Instructions and memory travel in separate fields on purpose: the
        // adapters must never merge `context` into system instructions.
        let request = ChatRequest {
            model: seat.model.clone(),
            instructions: self
                .personality
                .instructions(provider, &seat.model, job.mode),
            context,
            messages: vec![ChatMessage {
                role: "user".into(),
                content: job.content.clone(),
            }],
            max_output_tokens: Some(self.limits.max_output_tokens),
            // Filled in by `run`, with the same figure `admit` reserved.
            reserved_output_tokens: None,
        };
        let fingerprint = format!(
            "{}|{}|{}|{}",
            provider.as_str(),
            seat.model,
            job.conversation,
            job.loop_key
        );
        Ok(Prepared {
            request_id: self.next_request.fetch_add(1, Ordering::SeqCst),
            conversation: job.conversation,
            provider,
            adapter,
            info,
            request,
            notice,
            shared,
            require_consent: job.require_consent,
            fingerprint,
        })
    }

    fn input_chars(request: &ChatRequest) -> usize {
        request.instructions.chars().count()
            + request.context.chars().count()
            + request
                .messages
                .iter()
                .map(|m| m.content.chars().count())
                .sum::<usize>()
    }

    /// Output tokens reserved for a call to `info`'s model: the cap, or the
    /// model's output limit when that is larger (see `admit`).
    fn reserved_output(&self, info: &ModelInfo) -> u64 {
        u64::from(self.limits.max_output_tokens).max(info.output_limit.unwrap_or(0))
    }

    /// The final gate. No `await`: whatever it checks is still true when the
    /// adapter gets the request. Consent and authorization are read again,
    /// then the token reservation, pace and loop detection happen, and ONLY
    /// here (a refused call leaves no trace in the call log or the pace).
    fn admit(
        &self,
        prepared: &Prepared,
        cancel: &CancellationToken,
    ) -> Result<Reservation, HubError> {
        if cancel.is_cancelled() {
            return Err(HubError::Cancelled);
        }
        let provider = prepared.provider;
        self.check_cost(provider, &prepared.info)?;
        if prepared.shared || prepared.require_consent {
            let still = self.mem(|m| {
                consent::build_context(
                    m,
                    prepared.conversation,
                    provider,
                    self.limits.max_context_chars,
                )
            })?;
            if !still.shared {
                return Err(HubError::ConsentRequired);
            }
        }

        let day = today_utc();
        // An adapter that cannot enforce the cap (OpenCode) may answer with up
        // to the model's output limit: reserve that, never less than the cap.
        let output = self.reserved_output(&prepared.info);
        let wanted = output.saturating_add(estimate_tokens(Self::input_chars(&prepared.request)));
        let reserved = to_i64(wanted);
        if !self.mem(|m| m.reserve_tokens(provider, &day, reserved))? {
            return Err(HubError::Provider(ProviderError::QuotaExhausted(
                "presupuesto diario local agotado".into(),
            )));
        }
        let mut reservation = Reservation {
            day,
            reserved,
            paced_at: None,
        };
        match self.rate_limit() {
            Ok(at) => reservation.paced_at = Some(at),
            Err(error) => {
                self.release(provider, &reservation);
                return Err(error);
            }
        }
        if let Err(error) = self.mem(|m| {
            m.register_call(
                provider,
                &prepared.fingerprint,
                self.limits.loop_threshold,
                self.limits.loop_window_secs,
            )
        }) {
            self.release(provider, &reservation);
            return Err(error);
        }
        Ok(reservation)
    }

    /// Gives back a reservation of a call that was refused before sending.
    fn release(&self, provider: ProviderId, reservation: &Reservation) {
        if let Some(at) = reservation.paced_at {
            self.undo_rate_limit(at);
        }
        self.settle(provider, reservation, 0);
    }

    /// Replaces the reservation by what was really (or conservatively) used.
    /// If even that fails the failure is written to the error log: the
    /// reserved amount then stays counted, which errs on the safe side.
    fn settle(&self, provider: ProviderId, reservation: &Reservation, actual: i64) {
        let settled =
            self.mem(|m| m.settle_tokens(provider, &reservation.day, reservation.reserved, actual));
        if let Err(error) = settled {
            let message = redact(&format!(
                "no se pudo conciliar el presupuesto de tokens: {error}"
            ));
            let _ = self.mem(|m| m.log_error(Some(provider), &message, None));
        }
    }

    /// Tokens to charge for a call that did not complete.
    fn failure_tokens(
        error: &ProviderError,
        reservation: &Reservation,
        input_chars: usize,
        streamed_chars: usize,
    ) -> i64 {
        let partial = to_i64(estimate_tokens(input_chars) + estimate_tokens(streamed_chars));
        match error {
            ProviderError::NotInstalled(_)
            | ProviderError::NotConnected
            | ProviderError::AuthFailed(_)
            | ProviderError::AuthExpired
            | ProviderError::Offline
            | ProviderError::CostBlocked(_)
            | ProviderError::Blocked(_)
                if streamed_chars == 0 =>
            {
                0
            }
            ProviderError::Protocol(_) => reservation.reserved,
            _ => partial.min(reservation.reserved),
        }
    }

    /// Sends one admitted request and streams events. Does not touch the
    /// stored conversation (callers do). Always settles the token budget.
    async fn run(
        &self,
        prepared: &Prepared,
        reservation: Reservation,
        cancel: &CancellationToken,
        stuck: &AtomicBool,
    ) -> Result<Raw, HubError> {
        let Prepared {
            request_id,
            provider,
            adapter,
            request,
            info,
            ..
        } = prepared;
        let (id, provider) = (*request_id, *provider);
        // The adapter learns what was reserved, to check its own catalog.
        let mut sent = request.clone();
        sent.reserved_output_tokens = Some(self.reserved_output(info));
        let model = request.model.clone();
        let input_chars = Self::input_chars(request);
        let streamed_chars = Arc::new(AtomicUsize::new(0));

        // No await from the final gate to the adapter's first poll.
        self.emit_now(id, provider, &model, HubEventKind::Started);
        let (tx, mut rx) = mpsc::channel::<StreamEvent>(64);
        let counter = Arc::clone(&streamed_chars);
        let forward = async {
            let mut usage = None;
            while let Some(event) = rx.recv().await {
                match event {
                    StreamEvent::Delta { text } => {
                        counter.fetch_add(text.chars().count(), Ordering::SeqCst);
                        self.emit(id, provider, &model, HubEventKind::Delta { text })
                            .await;
                    }
                    StreamEvent::Usage(u) => usage = Some(u),
                    StreamEvent::Done => {}
                }
            }
            usage
        };
        let work = async { tokio::join!(adapter.send(sent.clone(), tx, cancel.clone()), forward) };
        let work = AssertUnwindSafe(work).catch_unwind();
        tokio::pin!(work);
        let finished = tokio::select! {
            r = &mut work => Some(r),
            () = cancel.cancelled() => self.wait_after_cancel(adapter.as_ref(), &mut work).await,
        };
        let streamed = streamed_chars.load(Ordering::SeqCst);
        // The adapter never returned, even after `shutdown()`.
        let abandoned = finished.is_none();
        if abandoned {
            // Do not free the slot and refuse new sends to this provider.
            stuck.store(true, Ordering::SeqCst);
            self.poison(provider);
        }

        // The adapter returned but could not confirm that its process stopped:
        // same treatment as an adapter that never returned.
        let unconfirmed = matches!(
            &finished,
            Some(Ok((Err(ProviderError::StopUnconfirmed(_)), _)))
        );
        if unconfirmed {
            stuck.store(true, Ordering::SeqCst);
            self.poison(provider);
        }

        let result = match finished {
            None => Err(ProviderError::Protocol(
                "el adaptador no respondió a la cancelación; se detuvo su servidor".into(),
            )),
            Some(Err(_panic)) => Err(ProviderError::Protocol(
                "el adaptador falló internamente".into(),
            )),
            Some(Ok((outcome, forwarded))) => outcome.map(|o| (o, forwarded)),
        };

        match result {
            Ok((outcome, forwarded)) => {
                let usage = complete_usage(
                    outcome.usage.or(forwarded),
                    estimate_tokens(input_chars),
                    estimate_tokens(outcome.text.chars().count()),
                );
                let tokens = usage
                    .input_tokens
                    .unwrap_or(0)
                    .saturating_add(usage.output_tokens.unwrap_or(0));
                self.settle(provider, &reservation, to_i64(tokens));
                self.emit(
                    id,
                    provider,
                    &model,
                    HubEventKind::Usage {
                        input_tokens: usage.input_tokens,
                        output_tokens: usage.output_tokens,
                        source: usage.source,
                    },
                )
                .await;
                self.emit(id, provider, &model, HubEventKind::Done).await;
                let model = if outcome.model.is_empty() {
                    model.clone()
                } else {
                    outcome.model
                };
                Ok(Raw {
                    model,
                    text: outcome.text,
                    usage,
                })
            }
            Err(error) => {
                let actual = if abandoned || unconfirmed {
                    reservation.reserved
                } else {
                    Self::failure_tokens(&error, &reservation, input_chars, streamed)
                };
                self.settle(provider, &reservation, actual);
                if abandoned {
                    self.emit(id, provider, &model, HubEventKind::Cancelled)
                        .await;
                    return Err(HubError::Cancelled);
                }
                if error == ProviderError::Cancelled {
                    self.emit(id, provider, &model, HubEventKind::Cancelled)
                        .await;
                    return Err(HubError::Cancelled);
                }
                let message = redact(&error.to_string());
                let _ = self.mem(|m| m.log_error(Some(provider), &message, None));
                self.emit(id, provider, &model, HubEventKind::Error { message })
                    .await;
                Err(HubError::Provider(error))
            }
        }
    }

    /// The user cancelled: give the adapter time to stop by itself; if it
    /// does not, shut it down (this kills its server) and wait a little
    /// more. `None` means it never returned. The caller keeps the slot until
    /// this function is done, so a stuck call still counts as busy.
    async fn wait_after_cancel<T>(
        &self,
        adapter: &dyn ProviderAdapter,
        work: &mut (impl std::future::Future<Output = T> + Unpin),
    ) -> Option<T> {
        if let Ok(done) = tokio::time::timeout(CANCEL_WAIT, &mut *work).await {
            return Some(done);
        }
        // Its own deadline, independent of the grace period and of any lock: if
        // the shutdown never returns, the call counts as abandoned (`None`).
        if tokio::time::timeout(SHUTDOWN_CALL_WAIT, adapter.shutdown())
            .await
            .is_err()
        {
            return None;
        }
        tokio::time::timeout(SHUTDOWN_WAIT, &mut *work).await.ok()
    }

    fn store_answer(
        &self,
        conversation: i64,
        origin: Origin,
        provider: ProviderId,
        raw: Raw,
        notice: Option<String>,
    ) -> Result<Answer, HubError> {
        let message_id = self.mem(|m| {
            m.add_message(
                conversation,
                "assistant",
                origin,
                Some(provider),
                Some(&raw.model),
                &raw.text,
            )
        })?;
        let label = format!(
            "{} de {} con la personalidad ORION",
            raw.model,
            provider_display(provider)
        );
        Ok(Answer {
            provider,
            model: raw.model,
            text: raw.text,
            usage: raw.usage,
            message_id,
            context_notice: notice,
            label,
        })
    }

    fn store_user_message(&self, conversation: i64, text: &str) -> Result<(), HubError> {
        self.mem(|m| m.add_message(conversation, "user", Origin::User, None, None, text))
            .map(|_| ())
    }

    /// The one pipeline: slot, prepare, final gate, `before_send`, send.
    /// `before_send` runs after the gate and before the send (no await), and
    /// if it fails the reservation is given back. With `stop_on_quota`, a
    /// quota error cancels `cancel` BEFORE the slot is freed, so nobody
    /// waiting for the slot can start.
    async fn dispatch(
        &self,
        job: Job<'_>,
        cancel: &CancellationToken,
        stop_on_quota: bool,
        before_send: impl FnOnce() -> Result<(), HubError>,
    ) -> Result<(Prepared, Raw), HubError> {
        self.ensure_not_poisoned(job.seat.provider)?;
        let permit = self.acquire(cancel).await?;
        let stuck = AtomicBool::new(false);
        let outcome = async {
            let prepared = self.prepare(&job).await?;
            let reservation = self.admit(&prepared, cancel)?;
            if let Err(error) = before_send() {
                self.release(prepared.provider, &reservation);
                return Err(error);
            }
            let raw = self.run(&prepared, reservation, cancel, &stuck).await?;
            Ok((prepared, raw))
        }
        .await;
        if stop_on_quota && outcome.as_ref().is_err_and(is_quota_error) {
            cancel.cancel();
        }
        // Any `StopUnconfirmed`, at any point of the dispatch (models, quota,
        // send...), means a process may still be alive: poison and keep the slot.
        if matches!(
            &outcome,
            Err(HubError::Provider(ProviderError::StopUnconfirmed(_)))
        ) {
            stuck.store(true, Ordering::SeqCst);
            self.poison(job.seat.provider);
        }
        if stuck.load(Ordering::SeqCst) {
            // The adapter never returned: the slot is NOT given back.
            permit.forget();
        } else {
            drop(permit);
        }
        outcome
    }

    /// Individual mode: one provider, chosen by the user.
    pub async fn chat(
        &self,
        input: ChatInput,
        cancel: CancellationToken,
    ) -> Result<Answer, HubError> {
        let seat = Seat {
            provider: input.provider,
            model: input.model.clone(),
        };
        let job = Job {
            conversation: input.conversation,
            seat: &seat,
            mode: ChatMode::Individual,
            content: input.message.clone(),
            loop_key: input.message.clone(),
            require_consent: false,
        };
        let (prepared, raw) = self
            .dispatch(job, &cancel, false, || {
                self.store_user_message(input.conversation, &input.message)
            })
            .await?;
        self.store_answer(
            input.conversation,
            Origin::Assistant,
            prepared.provider,
            raw,
            prepared.notice,
        )
    }

    /// Cross-review of one stored answer. Only on explicit user request.
    pub async fn cross_review(
        &self,
        input: CrossReviewInput,
        cancel: CancellationToken,
    ) -> Result<ReviewOutcome, HubError> {
        if !input.user_requested {
            return Err(HubError::CrossReviewNotRequested);
        }
        let target = self
            .mem(|m| m.messages(input.conversation))?
            .into_iter()
            .find(|m| m.id == input.message_id && m.origin == Origin::Assistant)
            .ok_or(HubError::UnknownMessage(input.message_id))?;
        let author = target.provider.unwrap_or(input.reviewer.provider);
        let author_model = target.model.clone().unwrap_or_default();
        let question = input.question.clone().unwrap_or_else(|| {
            "Revisa esta respuesta: busca errores, contradicciones y datos inventados.".into()
        });
        let content = format!(
            "{question}\n\n{}\n\nEmpieza tu respuesta con una línea exacta: \
             VEREDICTO: ACUERDO, VEREDICTO: DESACUERDO o VEREDICTO: NO CLARO.",
            data_block(author, &author_model, &target.content)
        );
        let job = Job {
            conversation: input.conversation,
            seat: &input.reviewer,
            mode: ChatMode::CrossReview,
            content,
            loop_key: format!("review:{}:{question}", input.message_id),
            require_consent: true,
        };
        let (prepared, raw) = self.dispatch(job, &cancel, false, || Ok(())).await?;
        let verdict = parse_verdict(&raw.text);
        let notes: String = raw.text.chars().take(2000).collect();
        let answer = self.store_answer(
            input.conversation,
            Origin::OtherModel,
            prepared.provider,
            raw,
            prepared.notice,
        )?;
        self.mem(|m| m.review(input.message_id, prepared.provider, verdict, &notes))?;
        Ok(ReviewOutcome {
            answer,
            verdict,
            reviewed_message_id: input.message_id,
        })
    }

    /// Council: one round, at most 3 distinct providers counting the
    /// synthesizer, at most 2 at a time, then one synthesis call. A failing
    /// member does not affect the others, except for an exhausted quota,
    /// which stops the whole Council (pending members are cancelled, no
    /// synthesis, the quota error is returned; answers already complete stay
    /// saved in the conversation).
    pub async fn council(
        &self,
        input: CouncilInput,
        cancel: CancellationToken,
    ) -> Result<CouncilResult, HubError> {
        if !input.authorized {
            return Err(HubError::CouncilNotAuthorized);
        }
        if input.members.is_empty() || input.members.len() > self.limits.max_providers_council {
            return Err(HubError::InvalidCouncil(format!(
                "entre 1 y {} proveedores",
                self.limits.max_providers_council
            )));
        }
        for (i, seat) in input.members.iter().enumerate() {
            if input.members[..i]
                .iter()
                .any(|s| s.provider == seat.provider)
            {
                return Err(HubError::InvalidCouncil("proveedor repetido".into()));
            }
        }
        let mut distinct: Vec<ProviderId> = input.members.iter().map(|s| s.provider).collect();
        if !distinct.contains(&input.synthesizer.provider) {
            distinct.push(input.synthesizer.provider);
        }
        if distinct.len() > self.limits.max_providers_council {
            return Err(HubError::InvalidCouncil(format!(
                "entre miembros y sintetizador, como mucho {} proveedores distintos",
                self.limits.max_providers_council
            )));
        }

        // `stop` ends the whole Council: the user's cancel, or a quota error.
        let stop = cancel.child_token();
        let delivered = AtomicUsize::new(0);
        let conversation = input.conversation;
        let loop_key = format!("council:{}", input.message);
        let runs = input.members.iter().map(|seat| {
            let (stop, delivered) = (&stop, &delivered);
            let job = Job {
                conversation,
                seat,
                mode: ChatMode::Council,
                content: input.message.clone(),
                loop_key: loop_key.clone(),
                require_consent: false,
            };
            async move {
                self.dispatch(job, stop, true, || {
                    delivered.fetch_add(1, Ordering::SeqCst);
                    Ok(())
                })
                .await
            }
        });
        let finished = futures_util::future::join_all(runs).await;

        // The question is stored once, and only if something was sent.
        if delivered.load(Ordering::SeqCst) > 0 {
            self.store_user_message(input.conversation, &input.message)?;
        }
        let mut members = Vec::new();
        for (seat, outcome) in input.members.iter().zip(finished) {
            let outcome = outcome.and_then(|(prep, raw)| {
                self.store_answer(
                    input.conversation,
                    Origin::Assistant,
                    prep.provider,
                    raw,
                    prep.notice,
                )
            });
            members.push(MemberResult {
                provider: seat.provider,
                model: seat.model.clone(),
                outcome,
            });
        }
        if let Some(error) = members
            .iter()
            .filter_map(|m| m.outcome.as_ref().err())
            .find(|e| is_quota_error(e))
        {
            return Err(error.clone());
        }

        let answered: Vec<&Answer> = members
            .iter()
            .filter_map(|m| m.outcome.as_ref().ok())
            .collect();
        if answered.is_empty() || cancel.is_cancelled() {
            return Ok(CouncilResult {
                members,
                synthesis: None,
                notice: COUNCIL_NOTICE,
            });
        }
        let blocks: Vec<String> = answered
            .iter()
            .map(|a| data_block(a.provider, &a.model, &a.text))
            .collect();
        let content = format!(
            "Pregunta del usuario: {}\n\nRespuestas de otros modelos:\n{}\n\nIndica coincidencias, \
             desacuerdos y una síntesis. {COUNCIL_NOTICE}",
            input.message,
            blocks.join("\n")
        );
        let job = Job {
            conversation: input.conversation,
            seat: &input.synthesizer,
            mode: ChatMode::Synthesis,
            loop_key: format!("synthesis:{content}"),
            content,
            require_consent: true,
        };
        let synthesis = match self.dispatch(job, &cancel, false, || Ok(())).await {
            Ok((prep, raw)) => self.store_answer(
                input.conversation,
                Origin::Assistant,
                prep.provider,
                raw,
                prep.notice,
            ),
            Err(error) => Err(error),
        };
        Ok(CouncilResult {
            members,
            synthesis: Some(synthesis),
            notice: COUNCIL_NOTICE,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn usage(i: Option<u64>, o: Option<u64>) -> Option<Usage> {
        Some(Usage {
            input_tokens: i,
            output_tokens: o,
            source: UsageSource::Official,
        })
    }

    #[test]
    fn a_missing_usage_amount_is_estimated_not_zero() {
        let u = complete_usage(usage(Some(10), None), 99, 7);
        assert_eq!((u.input_tokens, u.output_tokens), (Some(10), Some(7)));
        assert_eq!(u.source, UsageSource::LocalEstimate);
        let u = complete_usage(usage(None, Some(5)), 99, 7);
        assert_eq!((u.input_tokens, u.output_tokens), (Some(99), Some(5)));
        let u = complete_usage(usage(Some(1), Some(2)), 99, 7);
        assert_eq!((u.input_tokens, u.output_tokens), (Some(1), Some(2)));
        assert_eq!(u.source, UsageSource::Official);
        let u = complete_usage(usage(None, None), 99, 7);
        assert_eq!((u.input_tokens, u.output_tokens), (Some(99), Some(7)));
        let u = complete_usage(None, 99, 7);
        assert_eq!(u.source, UsageSource::LocalEstimate);
    }
}
