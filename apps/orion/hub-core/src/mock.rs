//! Simulated providers for tests. Everything here is labelled MOCK and its
//! model ids start with `mock-`; it never talks to a network or a real
//! account. Compiled only for tests or with the `mocks` feature.
#![allow(clippy::unwrap_used, clippy::expect_used)]

use std::{
    sync::{
        Arc, Mutex,
        atomic::{AtomicBool, AtomicUsize, Ordering},
    },
    time::Duration,
};

use async_trait::async_trait;
use tokio::sync::mpsc;
use tokio_util::sync::CancellationToken;

use crate::provider::{
    AuthState, ChatOutcome, ChatRequest, ConnectFlow, CostClass, ModelInfo, ProviderAdapter,
    ProviderError, ProviderId, ProviderResult, ProviderStatus, QuotaInfo, StreamEvent, Usage,
    UsageSource,
};

#[derive(Clone, Debug)]
pub enum Scenario {
    /// Streams `text` in `chunks` pieces, then reports usage.
    Ok {
        text: String,
        chunks: usize,
    },
    AuthFailed,
    AuthExpired,
    QuotaExhausted,
    Offline,
    Http(u16),
    Incomplete,
    /// Sends one delta, then waits until cancelled.
    Slow,
    /// Simulates an internal failure: returns a protocol error.
    Fail,
    /// Really panics inside `send` (the orchestrator must survive it).
    Panic,
}

impl Scenario {
    #[must_use]
    pub fn ok(text: &str) -> Self {
        Scenario::Ok {
            text: text.to_owned(),
            chunks: 3,
        }
    }
}

/// Tracks how many calls run at once across several mocks.
#[derive(Default)]
pub struct Gauge {
    current: AtomicUsize,
    max: AtomicUsize,
}

impl Gauge {
    #[must_use]
    pub fn max_seen(&self) -> usize {
        self.max.load(Ordering::SeqCst)
    }
}

pub struct MockProvider {
    id: ProviderId,
    models: Vec<ModelInfo>,
    scenario: Mutex<Scenario>,
    calls: AtomicUsize,
    last_request: Mutex<Option<ChatRequest>>,
    quota_exhausted: AtomicBool,
    delay: Mutex<Duration>,
    gauge: Mutex<Option<Arc<Gauge>>>,
}

impl MockProvider {
    #[must_use]
    pub fn new(id: ProviderId, scenario: Scenario) -> Arc<Self> {
        Arc::new(Self::build(
            id,
            scenario,
            vec![Self::model("mock-free", CostClass::Free)],
        ))
    }

    #[must_use]
    pub fn with_models(id: ProviderId, scenario: Scenario, models: Vec<ModelInfo>) -> Arc<Self> {
        Arc::new(Self::build(id, scenario, models))
    }

    fn build(id: ProviderId, scenario: Scenario, models: Vec<ModelInfo>) -> Self {
        Self {
            id,
            models,
            scenario: Mutex::new(scenario),
            calls: AtomicUsize::new(0),
            last_request: Mutex::new(None),
            quota_exhausted: AtomicBool::new(false),
            delay: Mutex::new(Duration::ZERO),
            gauge: Mutex::new(None),
        }
    }

    /// A MOCK model. Ids always start with `mock-`.
    #[must_use]
    pub fn model(id: &str, cost: CostClass) -> ModelInfo {
        ModelInfo {
            id: id.to_owned(),
            display_name: format!("MOCK {id}"),
            cost,
            cost_evidence: "MOCK: coste simulado para pruebas".to_owned(),
            is_default: false,
        }
    }

    pub fn set_scenario(&self, scenario: Scenario) {
        *self.scenario.lock().unwrap() = scenario;
    }

    pub fn set_delay(&self, delay: Duration) {
        *self.delay.lock().unwrap() = delay;
    }

    pub fn set_gauge(&self, gauge: Arc<Gauge>) {
        *self.gauge.lock().unwrap() = Some(gauge);
    }

    /// Makes `quota()` report the quota as already spent.
    pub fn set_quota_exhausted(&self, exhausted: bool) {
        self.quota_exhausted.store(exhausted, Ordering::SeqCst);
    }

    #[must_use]
    pub fn calls(&self) -> usize {
        self.calls.load(Ordering::SeqCst)
    }

    #[must_use]
    pub fn last_request(&self) -> Option<ChatRequest> {
        self.last_request.lock().unwrap().clone()
    }
}

fn split_chunks(text: &str, chunks: usize) -> Vec<String> {
    let chars: Vec<char> = text.chars().collect();
    let n = chunks.max(1);
    let size = chars.len().div_ceil(n).max(1);
    chars.chunks(size).map(|c| c.iter().collect()).collect()
}

#[async_trait]
impl ProviderAdapter for MockProvider {
    fn id(&self) -> ProviderId {
        self.id
    }

    async fn status(&self) -> ProviderStatus {
        ProviderStatus {
            provider: self.id,
            auth: AuthState::Connected {
                account: Some("MOCK".into()),
                plan: Some("MOCK".into()),
            },
            detail: Some("MOCK: proveedor simulado, no es real".into()),
        }
    }

    async fn connect(&self) -> ProviderResult<ConnectFlow> {
        Ok(ConnectFlow::AlreadyConnected)
    }

    async fn disconnect(&self) -> ProviderResult<()> {
        Ok(())
    }

    async fn models(&self) -> ProviderResult<Vec<ModelInfo>> {
        Ok(self.models.clone())
    }

    async fn quota(&self) -> QuotaInfo {
        QuotaInfo {
            source: UsageSource::Unknown,
            summary: "MOCK: sin datos".into(),
            used_percent: None,
            resets_at: None,
            exhausted: self.quota_exhausted.load(Ordering::SeqCst),
        }
    }

    async fn send(
        &self,
        request: ChatRequest,
        events: mpsc::Sender<StreamEvent>,
        cancel: CancellationToken,
    ) -> ProviderResult<ChatOutcome> {
        self.calls.fetch_add(1, Ordering::SeqCst);
        let model = request.model.clone();
        *self.last_request.lock().unwrap() = Some(request);
        let gauge = self.gauge.lock().unwrap().clone();
        if let Some(g) = &gauge {
            let now = g.current.fetch_add(1, Ordering::SeqCst) + 1;
            g.max.fetch_max(now, Ordering::SeqCst);
        }
        let result = self.run(model, events, cancel).await;
        if let Some(g) = &gauge {
            g.current.fetch_sub(1, Ordering::SeqCst);
        }
        result
    }

    async fn shutdown(&self) {}
}

impl MockProvider {
    async fn run(
        &self,
        model: String,
        events: mpsc::Sender<StreamEvent>,
        cancel: CancellationToken,
    ) -> ProviderResult<ChatOutcome> {
        let scenario = self.scenario.lock().unwrap().clone();
        let delay = *self.delay.lock().unwrap();
        match scenario {
            Scenario::Ok { text, chunks } => {
                if !delay.is_zero() {
                    tokio::select! {
                        () = tokio::time::sleep(delay) => {}
                        () = cancel.cancelled() => return Err(ProviderError::Cancelled),
                    }
                }
                for chunk in split_chunks(&text, chunks) {
                    if cancel.is_cancelled() {
                        return Err(ProviderError::Cancelled);
                    }
                    let _ = events.send(StreamEvent::Delta { text: chunk }).await;
                }
                let usage = Usage {
                    input_tokens: Some(10),
                    output_tokens: Some(u64::try_from(text.chars().count()).unwrap_or(0) / 4 + 1),
                    source: UsageSource::Official,
                };
                let _ = events.send(StreamEvent::Usage(usage.clone())).await;
                let _ = events.send(StreamEvent::Done).await;
                Ok(ChatOutcome {
                    model,
                    text,
                    usage: Some(usage),
                })
            }
            Scenario::AuthFailed => Err(ProviderError::AuthFailed("MOCK: rechazado".into())),
            Scenario::AuthExpired => Err(ProviderError::AuthExpired),
            Scenario::QuotaExhausted => {
                Err(ProviderError::QuotaExhausted("MOCK: sin cuota".into()))
            }
            Scenario::Offline => Err(ProviderError::Offline),
            Scenario::Http(status) => Err(ProviderError::Http {
                status,
                message: "MOCK: fallo del servidor".into(),
            }),
            Scenario::Incomplete => {
                let _ = events
                    .send(StreamEvent::Delta {
                        text: "texto cortado".into(),
                    })
                    .await;
                Err(ProviderError::Incomplete("MOCK: el flujo se cortó".into()))
            }
            Scenario::Slow => {
                let _ = events
                    .send(StreamEvent::Delta {
                        text: "parcial".into(),
                    })
                    .await;
                cancel.cancelled().await;
                Err(ProviderError::Cancelled)
            }
            Scenario::Fail => Err(ProviderError::Protocol(
                "MOCK: fallo interno simulado".into(),
            )),
            Scenario::Panic => panic!("MOCK: pánico simulado"),
        }
    }
}
