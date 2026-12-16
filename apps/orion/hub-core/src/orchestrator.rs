//! The orchestrator: one request in, at most the calls the user asked for.
//!
//! Rules enforced here, in code:
//! - Individual: one provider chosen by the user.
//! - Cross-review: only when the user asks for it for one concrete answer.
//! - Council: only with explicit authorization, at most 3 providers, at most
//!   2 at a time, one single round, plus one synthesis call to the provider
//!   the user picked. No model talks to another model beyond that.
//! - There is no code that switches provider or account by itself: a blocked,
//!   failed or out-of-quota call stops and reports.
//! - Cancelled or incomplete answers are NOT saved: a cut-off text must not
//!   pollute the context of later requests (the UI already showed it live).

use std::{
    collections::VecDeque,
    panic::AssertUnwindSafe,
    sync::{
        Arc, Mutex,
        atomic::{AtomicU64, Ordering},
    },
    time::{Duration, Instant, SystemTime, UNIX_EPOCH},
};

use futures_util::FutureExt;
use norbanner_orion::{Error as MemoryError, Memory, Origin, Verdict};
use serde::{Deserialize, Serialize};
use tokio::sync::{Semaphore, mpsc};
use tokio_util::sync::CancellationToken;

use crate::{
    consent::{self, ContextBuild},
    cost::{CostGuard, UserAuthorizations},
    personality::{ChatMode, Personality, provider_display},
    provider::{
        ChatMessage, ChatRequest, ProviderAdapter, ProviderError, ProviderId, StreamEvent, Usage,
        UsageSource,
    },
    redact::redact,
};

pub const COUNCIL_NOTICE: &str = "El consenso entre modelos no garantiza la verdad.";
const CANCEL_GRACE: Duration = Duration::from_millis(300);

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

struct Prepared {
    request_id: u64,
    provider: ProviderId,
    adapter: Arc<dyn ProviderAdapter>,
    request: ChatRequest,
    notice: Option<String>,
}

struct Raw {
    model: String,
    text: String,
    usage: Usage,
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
}

fn estimate_tokens(chars: usize) -> u64 {
    (u64::try_from(chars).unwrap_or(u64::MAX) / 4).max(1)
}

/// UTC date as YYYY-MM-DD, for the daily token budget.
fn today_utc() -> String {
    let secs = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |d| i64::try_from(d.as_secs()).unwrap_or(0));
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

/// Wraps text from another model so a provider treats it as data.
fn data_block(provider: ProviderId, model: &str, text: &str) -> String {
    // The closing tag inside the text must not be able to end the block.
    let safe = text.replace("</data", "<\\/data");
    format!(
        "<data origin=\"other-model\" provider=\"{}\" model=\"{}\">\n{}\n</data>",
        provider.as_str(),
        model.replace('"', "'"),
        safe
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
    ) -> Self {
        Self {
            adapters,
            memory,
            guard,
            personality,
            limits: limits.normalized(),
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

    fn mem<T>(&self, f: impl FnOnce(&Memory) -> Result<T, MemoryError>) -> Result<T, HubError> {
        let guard = self
            .memory
            .lock()
            .map_err(|_| HubError::Memory("la memoria quedó bloqueada".into()))?;
        f(&guard).map_err(memory_error)
    }

    fn adapter(&self, provider: ProviderId) -> Result<Arc<dyn ProviderAdapter>, HubError> {
        self.adapters
            .iter()
            .find(|a| a.id() == provider)
            .cloned()
            .ok_or_else(|| HubError::UnknownProvider(provider.as_str().to_owned()))
    }

    async fn emit(&self, request_id: u64, provider: ProviderId, model: &str, kind: HubEventKind) {
        let sink = self.sink.lock().ok().and_then(|g| g.clone());
        let Some(sink) = sink else { return };
        let event = HubEvent {
            request_id,
            provider: provider.as_str().to_owned(),
            model: model.to_owned(),
            kind,
        };
        if matches!(event.kind, HubEventKind::Delta { .. }) {
            let _ = sink.try_send(event);
        } else {
            let _ = sink.send(event).await;
        }
    }

    fn rate_limit(&self) -> Result<(), HubError> {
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
        Ok(())
    }

    /// Every check that must pass before anything is sent. Nothing is stored
    /// and nothing leaves the computer here.
    async fn prepare(
        &self,
        conversation: i64,
        seat: &Seat,
        mode: ChatMode,
        content: String,
        loop_key: &str,
        require_consent: bool,
    ) -> Result<Prepared, HubError> {
        let provider = seat.provider;
        let adapter = self.adapter(provider)?;
        let models = adapter.models().await?;
        let info = models.iter().find(|m| m.id == seat.model).ok_or_else(|| {
            HubError::Provider(ProviderError::CostBlocked(format!(
                "el modelo {} no figura en la lista del proveedor",
                seat.model
            )))
        })?;
        let auth = self
            .authorizations
            .lock()
            .map_err(|_| HubError::Memory("autorizaciones bloqueadas".into()))?
            .clone();
        self.guard.check(provider, info, &auth)?;

        let quota = adapter.quota().await;
        if quota.exhausted {
            return Err(HubError::Provider(ProviderError::QuotaExhausted(redact(
                &quota.summary,
            ))));
        }
        let day = today_utc();
        if let Some(left) = self.mem(|m| m.remaining_tokens(provider, &day))?
            && left <= 0
        {
            return Err(HubError::Provider(ProviderError::QuotaExhausted(
                "presupuesto diario local agotado".into(),
            )));
        }
        self.rate_limit()?;
        let fingerprint = format!(
            "{}|{}|{}|{}",
            provider.as_str(),
            seat.model,
            conversation,
            loop_key
        );
        self.mem(|m| {
            m.register_call(
                provider,
                &fingerprint,
                self.limits.loop_threshold,
                self.limits.loop_window_secs,
            )
        })?;

        let ContextBuild {
            context,
            shared,
            notice,
        } = self.mem(|m| {
            consent::build_context(m, conversation, provider, self.limits.max_context_chars)
        })?;
        if require_consent && !shared {
            return Err(HubError::ConsentRequired);
        }
        let request = ChatRequest {
            model: seat.model.clone(),
            instructions: self.personality.instructions(provider, &seat.model, mode),
            context,
            messages: vec![ChatMessage {
                role: "user".into(),
                content,
            }],
            max_output_tokens: Some(self.limits.max_output_tokens),
        };
        Ok(Prepared {
            request_id: self.next_request.fetch_add(1, Ordering::SeqCst),
            provider,
            adapter,
            request,
            notice,
        })
    }

    /// Sends one prepared request and streams events. Does not touch the
    /// stored conversation (callers do), but does charge the token budget.
    async fn execute(
        &self,
        prepared: &Prepared,
        cancel: &CancellationToken,
    ) -> Result<Raw, HubError> {
        let Prepared {
            request_id,
            provider,
            adapter,
            request,
            ..
        } = prepared;
        let (id, provider) = (*request_id, *provider);
        let model = request.model.clone();
        self.emit(id, provider, &model, HubEventKind::Started).await;
        if cancel.is_cancelled() {
            self.emit(id, provider, &model, HubEventKind::Cancelled)
                .await;
            return Err(HubError::Cancelled);
        }
        let input_chars = request.instructions.chars().count()
            + request.context.chars().count()
            + request
                .messages
                .iter()
                .map(|m| m.content.chars().count())
                .sum::<usize>();

        let (tx, mut rx) = mpsc::channel::<StreamEvent>(64);
        let forward = async {
            let mut usage = None;
            while let Some(event) = rx.recv().await {
                match event {
                    StreamEvent::Delta { text } => {
                        self.emit(id, provider, &model, HubEventKind::Delta { text })
                            .await;
                    }
                    StreamEvent::Usage(u) => usage = Some(u),
                    StreamEvent::Done => {}
                }
            }
            usage
        };
        let work =
            async { tokio::join!(adapter.send(request.clone(), tx, cancel.clone()), forward) };
        let work = AssertUnwindSafe(work).catch_unwind();
        tokio::pin!(work);
        let finished = tokio::select! {
            r = &mut work => Some(r),
            () = cancel.cancelled() => tokio::time::timeout(CANCEL_GRACE, &mut work).await.ok(),
        };
        let result = match finished {
            None => Err(ProviderError::Cancelled),
            Some(Err(_panic)) => Err(ProviderError::Protocol(
                "el adaptador falló internamente".into(),
            )),
            Some(Ok((outcome, streamed))) => outcome.map(|o| (o, streamed)),
        };

        match result {
            Ok((outcome, streamed)) => {
                let usage = match outcome.usage.or(streamed) {
                    Some(u) if u.input_tokens.is_some() || u.output_tokens.is_some() => u,
                    _ => Usage {
                        input_tokens: Some(estimate_tokens(input_chars)),
                        output_tokens: Some(estimate_tokens(outcome.text.chars().count())),
                        source: UsageSource::LocalEstimate,
                    },
                };
                let tokens = usage.input_tokens.unwrap_or(0) + usage.output_tokens.unwrap_or(0);
                let day = today_utc();
                let _ = self.mem(|m| {
                    m.charge_tokens(provider, &day, i64::try_from(tokens).unwrap_or(i64::MAX))
                });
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
            Err(ProviderError::Cancelled) => {
                self.emit(id, provider, &model, HubEventKind::Cancelled)
                    .await;
                Err(HubError::Cancelled)
            }
            Err(error) => {
                let message = redact(&error.to_string());
                let _ = self.mem(|m| m.log_error(Some(provider), &message, None));
                self.emit(id, provider, &model, HubEventKind::Error { message })
                    .await;
                Err(HubError::Provider(error))
            }
        }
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
        let prepared = self
            .prepare(
                input.conversation,
                &seat,
                ChatMode::Individual,
                input.message.clone(),
                &input.message,
                false,
            )
            .await?;
        self.mem(|m| {
            m.add_message(
                input.conversation,
                "user",
                Origin::User,
                None,
                None,
                &input.message,
            )
        })?;
        let raw = self.execute(&prepared, &cancel).await?;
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
        let prepared = self
            .prepare(
                input.conversation,
                &input.reviewer,
                ChatMode::CrossReview,
                content,
                &format!("review:{}:{question}", input.message_id),
                true,
            )
            .await?;
        let raw = self.execute(&prepared, &cancel).await?;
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

    /// Council: one round, at most 3 providers, at most 2 at a time, then one
    /// synthesis call. A failing member does not affect the others.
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

        let mut prepared: Vec<(Seat, Result<Prepared, HubError>)> = Vec::new();
        for seat in &input.members {
            let result = self
                .prepare(
                    input.conversation,
                    seat,
                    ChatMode::Council,
                    input.message.clone(),
                    &format!("council:{}", input.message),
                    false,
                )
                .await;
            prepared.push((seat.clone(), result));
        }
        if prepared.iter().any(|(_, p)| p.is_ok()) {
            self.mem(|m| {
                m.add_message(
                    input.conversation,
                    "user",
                    Origin::User,
                    None,
                    None,
                    &input.message,
                )
            })?;
        }

        let semaphore = Arc::new(Semaphore::new(self.limits.max_concurrency));
        let runs = prepared.into_iter().map(|(seat, prep)| {
            let semaphore = Arc::clone(&semaphore);
            let cancel = cancel.clone();
            async move {
                let outcome = match prep {
                    Err(e) => Err(e),
                    Ok(prep) => match semaphore.acquire().await {
                        Err(_) => Err(HubError::Cancelled),
                        Ok(_permit) => self.execute(&prep, &cancel).await.map(|raw| (prep, raw)),
                    },
                };
                (seat, outcome)
            }
        });
        let finished = futures_util::future::join_all(runs).await;

        let mut members = Vec::new();
        for (seat, outcome) in finished {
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
                model: seat.model,
                outcome,
            });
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
        let synthesis = async {
            let prep = self
                .prepare(
                    input.conversation,
                    &input.synthesizer,
                    ChatMode::Synthesis,
                    content.clone(),
                    &format!("synthesis:{content}"),
                    true,
                )
                .await?;
            let raw = self.execute(&prep, &cancel).await?;
            self.store_answer(
                input.conversation,
                Origin::Assistant,
                prep.provider,
                raw,
                prep.notice,
            )
        }
        .await;
        Ok(CouncilResult {
            members,
            synthesis: Some(synthesis),
            notice: COUNCIL_NOTICE,
        })
    }
}
