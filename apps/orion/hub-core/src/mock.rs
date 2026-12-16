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
use futures_util::future::BoxFuture;
use tokio::sync::{Notify, mpsc};
use tokio_util::sync::CancellationToken;

use crate::lifecycle::{Lifecycle, StartError, Stoppable};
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
    /// Sends one delta; once cancelled it takes this long to acknowledge.
    SlowAck(Duration),
    /// Sends one delta and ignores cancellation until `shutdown()` is called.
    Stubborn,
    /// Sends one delta and never returns, not even after `shutdown()`.
    Unkillable,
    /// Returns at once, saying its process could not be confirmed stopped.
    StopUnconfirmed,
    /// Sends one delta, starts a stop of its (simulated) server that never
    /// ends, and ignores the cancellation. Its `shutdown()` is the real
    /// `Lifecycle::shutdown` (with its deadline) on that hanging stop.
    SlowStop,
}

/// A simulated server whose stop never finishes.
struct HangingServer;

impl Stoppable for HangingServer {
    fn stop(&self) -> BoxFuture<'_, bool> {
        Box::pin(async {
            std::future::pending::<()>().await;
            false
        })
    }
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
    models_stop_unconfirmed: AtomicBool,
    delay: Mutex<Duration>,
    gauge: Mutex<Option<Arc<Gauge>>>,
    in_flight: AtomicUsize,
    shutdowns: AtomicUsize,
    shutdown_signal: Notify,
    life: Arc<Lifecycle<HangingServer>>,
    usage_override: Mutex<Option<(u64, u64)>>,
    resets_at: Mutex<Option<String>>,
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
            models_stop_unconfirmed: AtomicBool::new(false),
            delay: Mutex::new(Duration::ZERO),
            gauge: Mutex::new(None),
            in_flight: AtomicUsize::new(0),
            shutdowns: AtomicUsize::new(0),
            shutdown_signal: Notify::new(),
            life: Lifecycle::new("el servidor simulado"),
            usage_override: Mutex::new(None),
            resets_at: Mutex::new(None),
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
            output_limit: None,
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

    /// Makes `models()` fail with `StopUnconfirmed`.
    pub fn set_models_stop_unconfirmed(&self, on: bool) {
        self.models_stop_unconfirmed.store(on, Ordering::SeqCst);
    }

    /// Makes the `Ok` scenario report this (input, output) usage.
    pub fn set_reported_usage(&self, input: u64, output: u64) {
        *self.usage_override.lock().unwrap() = Some((input, output));
    }

    /// The `resets_at` that `quota()` reports.
    pub fn set_resets_at(&self, resets_at: Option<&str>) {
        *self.resets_at.lock().unwrap() = resets_at.map(str::to_owned);
    }

    /// Calls to `send` that have not returned yet.
    #[must_use]
    pub fn in_flight(&self) -> usize {
        self.in_flight.load(Ordering::SeqCst)
    }

    /// The life cycle of the `SlowStop` scenario ended in `StopFailed`.
    #[must_use]
    pub fn lifecycle_failed(&self) -> bool {
        self.life.is_failed()
    }

    /// How many times `shutdown()` was called.
    #[must_use]
    pub fn shutdowns(&self) -> usize {
        self.shutdowns.load(Ordering::SeqCst)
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
        if self.models_stop_unconfirmed.load(Ordering::SeqCst) {
            return Err(ProviderError::StopUnconfirmed(
                "MOCK: el proceso no se pudo parar".into(),
            ));
        }
        Ok(self.models.clone())
    }

    async fn quota(&self) -> QuotaInfo {
        QuotaInfo {
            source: UsageSource::Unknown,
            summary: "MOCK: sin datos".into(),
            used_percent: None,
            resets_at: self.resets_at.lock().unwrap().clone(),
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
        self.in_flight.fetch_add(1, Ordering::SeqCst);
        let result = self.run(model, events, cancel).await;
        self.in_flight.fetch_sub(1, Ordering::SeqCst);
        if let Some(g) = &gauge {
            g.current.fetch_sub(1, Ordering::SeqCst);
        }
        result
    }

    async fn shutdown(&self) {
        self.shutdowns.fetch_add(1, Ordering::SeqCst);
        self.shutdown_signal.notify_waiters();
        self.life.shutdown().await;
    }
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
                let (input, output) = self
                    .usage_override
                    .lock()
                    .unwrap()
                    .unwrap_or((10, u64::try_from(text.chars().count()).unwrap_or(0) / 4 + 1));
                let usage = Usage {
                    input_tokens: Some(input),
                    output_tokens: Some(output),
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
            Scenario::StopUnconfirmed => {
                let _ = events
                    .send(StreamEvent::Delta {
                        text: "parcial".into(),
                    })
                    .await;
                Err(ProviderError::StopUnconfirmed(
                    "MOCK: el proceso no se pudo parar".into(),
                ))
            }
            Scenario::Panic => panic!("MOCK: pánico simulado"),
            Scenario::SlowAck(ack) => {
                let _ = events
                    .send(StreamEvent::Delta {
                        text: "parcial".into(),
                    })
                    .await;
                cancel.cancelled().await;
                tokio::time::sleep(ack).await;
                Err(ProviderError::Cancelled)
            }
            Scenario::Unkillable => {
                let _ = events
                    .send(StreamEvent::Delta {
                        text: "parcial".into(),
                    })
                    .await;
                std::future::pending::<()>().await;
                Err(ProviderError::Cancelled)
            }
            Scenario::SlowStop => {
                self.life
                    .acquire(
                        || -> BoxFuture<'static, Result<Arc<HangingServer>, StartError>> {
                            Box::pin(async { Ok(Arc::new(HangingServer)) })
                        },
                        |_| Box::pin(async { true }),
                    )
                    .await?;
                let _ = events
                    .send(StreamEvent::Delta {
                        text: "parcial".into(),
                    })
                    .await;
                // A stop (idle timer, health failure...) is already running.
                self.life.request_stop();
                cancel.cancelled().await;
                std::future::pending::<()>().await;
                Err(ProviderError::Cancelled)
            }
            Scenario::Stubborn => {
                let _ = events
                    .send(StreamEvent::Delta {
                        text: "parcial".into(),
                    })
                    .await;
                cancel.cancelled().await;
                // Ignores the cancellation; only a shutdown ends it.
                self.shutdown_signal.notified().await;
                Err(ProviderError::Cancelled)
            }
        }
    }
}
