//! Turns what the orchestrator does into the events the UI reads
//! ("hub-event"). Free of Tauri on purpose: the caller passes an `Emit`
//! function, so the rules below can be tested with mock providers.
//!
//! Rules:
//! - The orchestrator's own `Done`, `Cancelled` and `Error` events are dropped:
//!   `Done` fires before the answer is stored and in a Council it fires once
//!   per call, and `Error` has no kind. The single terminal event is built
//!   here from the returned result, after everything is stored.
//! - Terminal events: `done`, `cancelled`, or `error` with an empty provider.
//!   Exactly one per request.
//! - Council: member text and the synthesis are emitted from the result
//!   (`council_member`, `council_synthesis`), one event each, keyed by the
//!   model that answered. A failing member is an `error` event with its
//!   provider; the request goes on.

use std::sync::Arc;

use orion_hub_core::{
    orchestrator::{
        Answer, ChatInput, CouncilInput, CouncilResult, CrossReviewInput, HubError, HubEvent,
        HubEventKind, Orchestrator,
    },
    provider::UsageSource,
};
use serde_json::{Value, json};
use tokio::sync::mpsc;
use tokio_util::sync::CancellationToken;

use crate::error::UiError;

pub type Emit = Arc<dyn Fn(Value) + Send + Sync>;

/// What to run. Built (and validated) by the command.
pub enum Plan {
    Chat(ChatInput),
    Review(CrossReviewInput),
    Council(CouncilInput),
}

const SINK_CAPACITY: usize = 8192;

struct Out {
    request_id: String,
    message_id: Option<i64>,
    emit: Emit,
}

impl Out {
    fn send(&self, kind: &str, provider: &str, model: &str, extra: Value) {
        let mut payload = json!({
            "requestId": self.request_id,
            "provider": provider,
            "model": model,
            "kind": kind,
        });
        if let (Some(target), Value::Object(more)) = (payload.as_object_mut(), extra) {
            target.extend(more);
        }
        if let Some(id) = self.message_id
            && payload.get("messageId").is_none()
            && let Some(target) = payload.as_object_mut()
        {
            target.insert("messageId".into(), json!(id));
        }
        (self.emit)(payload);
    }

    fn error(&self, provider: &str, model: &str, error: &UiError) {
        self.send(
            "error",
            provider,
            model,
            json!({"error": {"kind": error.kind, "detail": error.detail}}),
        );
    }

    fn live(&self, event: HubEvent) {
        match event.kind {
            HubEventKind::Started => self.send("started", &event.provider, &event.model, json!({})),
            HubEventKind::Delta { text } => {
                self.send(
                    "delta",
                    &event.provider,
                    &event.model,
                    json!({"text": text}),
                );
            }
            HubEventKind::Usage {
                input_tokens,
                output_tokens,
                source,
            } => {
                let source = match source {
                    UsageSource::Official => "official",
                    UsageSource::LocalEstimate => "local_estimate",
                    UsageSource::Unknown => "unknown",
                };
                self.send(
                    "usage",
                    &event.provider,
                    &event.model,
                    json!({"usage": {
                        "input_tokens": input_tokens,
                        "output_tokens": output_tokens,
                        "source": source,
                    }}),
                );
            }
            // Dropped on purpose (see the module docs).
            HubEventKind::Done | HubEventKind::Cancelled | HubEventKind::Error { .. } => {}
        }
    }
}

enum Terminal {
    Done(Option<i64>),
    Cancelled,
    Failed(UiError),
}

fn single_failure(error: &HubError, cancel: &CancellationToken) -> Terminal {
    if matches!(error, HubError::Cancelled) || cancel.is_cancelled() {
        Terminal::Cancelled
    } else {
        Terminal::Failed(UiError::from(error))
    }
}

/// Runs the plan, forwards its events and ends with exactly one terminal
/// event. The orchestrator's global sink is used by one request at a time
/// (the caller enforces that).
pub async fn run(
    orch: Arc<Orchestrator>,
    plan: Plan,
    cancel: CancellationToken,
    request_id: String,
    message_id: Option<i64>,
    emit: Emit,
) {
    let out = Arc::new(Out {
        request_id,
        message_id,
        emit,
    });
    let is_council = matches!(plan, Plan::Council(_));
    let (tx, mut rx) = mpsc::channel::<HubEvent>(SINK_CAPACITY);
    orch.set_event_sink(Some(tx));
    let forwarder = {
        let out = Arc::clone(&out);
        tokio::spawn(async move {
            while let Some(event) = rx.recv().await {
                // Council text arrives complete from the result; streaming it
                // as well would make the UI show it twice.
                if is_council && matches!(event.kind, HubEventKind::Delta { .. }) {
                    continue;
                }
                out.live(event);
            }
        })
    };

    let terminal = match plan {
        Plan::Chat(input) => match orch.chat(input, cancel.clone()).await {
            Ok(answer) => Terminal::Done(Some(answer.message_id)),
            Err(error) => single_failure(&error, &cancel),
        },
        Plan::Review(input) => match orch.cross_review(input, cancel.clone()).await {
            Ok(outcome) => Terminal::Done(Some(outcome.reviewed_message_id)),
            Err(error) => single_failure(&error, &cancel),
        },
        Plan::Council(input) => match orch.council(input, cancel.clone()).await {
            Ok(result) => council_terminal(&out, result, &cancel),
            Err(error) => single_failure(&error, &cancel),
        },
    };

    // No event can follow the terminal one: close the sink and drain it.
    orch.set_event_sink(None);
    let _ = forwarder.await;
    finish(&out, terminal);
}

fn finish(out: &Out, terminal: Terminal) {
    match terminal {
        Terminal::Done(id) => {
            let extra = id.map_or_else(|| json!({}), |id| json!({"messageId": id}));
            out.send("done", "", "", extra);
        }
        Terminal::Cancelled => out.send("cancelled", "", "", json!({})),
        Terminal::Failed(e) => out.error("", "", &e),
    }
}

fn answer_text(answer: &Answer) -> Value {
    json!({"text": answer.text})
}

fn council_terminal(out: &Out, result: CouncilResult, cancel: &CancellationToken) -> Terminal {
    let mut first_failure: Option<UiError> = None;
    let mut answered = false;
    for member in &result.members {
        let provider = member.provider.as_str();
        match &member.outcome {
            Ok(answer) => {
                answered = true;
                out.send(
                    "council_member",
                    provider,
                    &answer.model,
                    answer_text(answer),
                );
            }
            Err(HubError::Cancelled) => {}
            Err(error) => {
                let ui = UiError::from(error);
                out.error(provider, &member.model, &ui);
                first_failure.get_or_insert(ui);
            }
        }
    }
    match result.synthesis {
        Some(Ok(answer)) => {
            out.send(
                "council_synthesis",
                answer.provider.as_str(),
                &answer.model,
                answer_text(&answer),
            );
            Terminal::Done(Some(answer.message_id))
        }
        Some(Err(error)) => single_failure(&error, cancel),
        None if cancel.is_cancelled() => Terminal::Cancelled,
        None if answered => Terminal::Done(None),
        None => Terminal::Failed(
            first_failure.unwrap_or_else(|| UiError::new("incomplete", "ningún miembro respondió")),
        ),
    }
}

#[cfg(test)]
mod tests {
    use std::{sync::Mutex, time::Duration};

    use norbanner_orion::Memory;
    use orion_hub_core::{
        cost::{CostGuard, UserAuthorizations},
        mock::{MockProvider, Scenario},
        orchestrator::{Limits, Seat},
        personality::Personality,
        provider::{ProviderAdapter, ProviderId},
    };

    use super::*;

    const GPT: ProviderId = ProviderId::OpenAiGpt;
    const GEMINI: ProviderId = ProviderId::GoogleGemini;
    const CODEX: ProviderId = ProviderId::OpenAiCodex;

    struct Rig {
        orch: Arc<Orchestrator>,
        conversation: i64,
        events: Arc<Mutex<Vec<Value>>>,
    }

    fn rig(mocks: &[Arc<MockProvider>]) -> Rig {
        let memory = Arc::new(Mutex::new(Memory::in_memory().unwrap()));
        let conversation = {
            let m = memory.lock().unwrap();
            let project = m.project("p").unwrap();
            let conversation = m.conversation(Some(project), "c").unwrap();
            m.allow_sharing(conversation, true).unwrap();
            for mock in mocks {
                m.set_provider_consent(conversation, mock.id(), true)
                    .unwrap();
            }
            conversation
        };
        let mut auth = UserAuthorizations::default();
        for mock in mocks {
            auth.allow(mock.id(), "mock-free");
        }
        let adapters: Vec<Arc<dyn ProviderAdapter>> = mocks
            .iter()
            .map(|m| Arc::clone(m) as Arc<dyn ProviderAdapter>)
            .collect();
        Rig {
            orch: Arc::new(Orchestrator::new(
                adapters,
                memory,
                CostGuard,
                Personality::default(),
                Limits::default(),
                auth,
                orion_hub_core::orchestrator::DispatchGuard::new(Limits::default().max_concurrency),
            )),
            conversation,
            events: Arc::new(Mutex::new(Vec::new())),
        }
    }

    impl Rig {
        fn emit(&self) -> Emit {
            let events = Arc::clone(&self.events);
            Arc::new(move |v| events.lock().unwrap().push(v))
        }

        fn kinds(&self) -> Vec<String> {
            self.events
                .lock()
                .unwrap()
                .iter()
                .map(|e| e["kind"].as_str().unwrap_or("").to_owned())
                .collect()
        }

        fn terminals(&self) -> usize {
            self.events
                .lock()
                .unwrap()
                .iter()
                .filter(|e| match e["kind"].as_str() {
                    Some("done" | "cancelled") => true,
                    Some("error") => e["provider"] == "",
                    _ => false,
                })
                .count()
        }
    }

    fn seat(p: ProviderId) -> Seat {
        Seat {
            provider: p,
            model: "mock-free".into(),
        }
    }

    fn chat(rig: &Rig, p: ProviderId) -> Plan {
        Plan::Chat(ChatInput {
            conversation: rig.conversation,
            provider: p,
            model: "mock-free".into(),
            message: "hola".into(),
        })
    }

    #[tokio::test]
    async fn chat_streams_then_one_done() {
        let rig = rig(&[MockProvider::new(
            GPT,
            Scenario::ok("respuesta larga de prueba"),
        )]);
        run(
            Arc::clone(&rig.orch),
            chat(&rig, GPT),
            CancellationToken::new(),
            "r1".into(),
            None,
            rig.emit(),
        )
        .await;
        let kinds = rig.kinds();
        assert_eq!(kinds.first().map(String::as_str), Some("started"));
        assert!(kinds.iter().any(|k| k == "delta"));
        assert_eq!(kinds.last().map(String::as_str), Some("done"));
        assert_eq!(rig.terminals(), 1);
        let events = rig.events.lock().unwrap();
        assert!(events.iter().all(|e| e["requestId"] == "r1"));
        let last = events.last().unwrap();
        assert!(last["messageId"].is_number());
    }

    #[tokio::test]
    async fn chat_failure_is_one_error_with_kind_and_string_detail() {
        let rig = rig(&[MockProvider::new(GPT, Scenario::QuotaExhausted)]);
        run(
            Arc::clone(&rig.orch),
            chat(&rig, GPT),
            CancellationToken::new(),
            "r2".into(),
            None,
            rig.emit(),
        )
        .await;
        let events = rig.events.lock().unwrap();
        let errors: Vec<&Value> = events.iter().filter(|e| e["kind"] == "error").collect();
        assert_eq!(errors.len(), 1);
        assert_eq!(errors[0]["error"]["kind"], "quota_exhausted");
        assert!(errors[0]["error"]["detail"].is_string());
        assert!(!events.iter().any(|e| e["kind"] == "done"));
    }

    #[tokio::test]
    async fn cancel_gives_a_single_cancelled() {
        let rig = rig(&[MockProvider::new(GPT, Scenario::Slow)]);
        let cancel = CancellationToken::new();
        let stopper = cancel.clone();
        tokio::spawn(async move {
            tokio::time::sleep(Duration::from_millis(150)).await;
            stopper.cancel();
        });
        run(
            Arc::clone(&rig.orch),
            chat(&rig, GPT),
            cancel,
            "r3".into(),
            None,
            rig.emit(),
        )
        .await;
        let kinds = rig.kinds();
        assert_eq!(kinds.iter().filter(|k| *k == "cancelled").count(), 1);
        assert!(!kinds.iter().any(|k| k == "done" || k == "error"));
        assert_eq!(rig.terminals(), 1);
    }

    #[tokio::test]
    async fn council_member_error_does_not_stop_the_request() {
        let rig = rig(&[
            MockProvider::new(GPT, Scenario::ok("uno")),
            MockProvider::new(GEMINI, Scenario::Offline),
            MockProvider::new(CODEX, Scenario::ok("síntesis")),
        ]);
        let plan = Plan::Council(CouncilInput {
            conversation: rig.conversation,
            message: "pregunta".into(),
            members: vec![seat(GPT), seat(GEMINI)],
            synthesizer: seat(CODEX),
            authorized: true,
        });
        run(
            Arc::clone(&rig.orch),
            plan,
            CancellationToken::new(),
            "r4".into(),
            None,
            rig.emit(),
        )
        .await;
        let kinds = rig.kinds();
        assert_eq!(kinds.iter().filter(|k| *k == "council_member").count(), 1);
        assert_eq!(
            kinds.iter().filter(|k| *k == "council_synthesis").count(),
            1
        );
        assert_eq!(kinds.last().map(String::as_str), Some("done"));
        assert_eq!(rig.terminals(), 1);
        let events = rig.events.lock().unwrap();
        let member_error = events.iter().find(|e| e["kind"] == "error").unwrap();
        assert_eq!(member_error["provider"], "google-gemini");
        assert_eq!(member_error["error"]["kind"], "offline");
        // Council text is never streamed as deltas.
        assert!(!events.iter().any(|e| e["kind"] == "delta"));
    }

    #[tokio::test]
    async fn unauthorized_council_is_one_error() {
        let rig = rig(&[MockProvider::new(GPT, Scenario::ok("uno"))]);
        let plan = Plan::Council(CouncilInput {
            conversation: rig.conversation,
            message: "pregunta".into(),
            members: vec![seat(GPT)],
            synthesizer: seat(GPT),
            authorized: false,
        });
        run(
            Arc::clone(&rig.orch),
            plan,
            CancellationToken::new(),
            "r5".into(),
            None,
            rig.emit(),
        )
        .await;
        assert_eq!(rig.kinds(), vec!["error"]);
        assert_eq!(rig.terminals(), 1);
    }
}
