#![allow(dead_code, clippy::unwrap_used, clippy::expect_used)]

use std::sync::{Arc, Mutex};

use norbanner_orion::Memory;
use orion_hub_core::{
    cost::{CostGuard, UserAuthorizations},
    mock::{MockProvider, Scenario},
    orchestrator::{ChatInput, DispatchGuard, Limits, Orchestrator},
    personality::Personality,
    provider::{ProviderAdapter, ProviderId},
};
use tokio_util::sync::CancellationToken;

pub const GPT: ProviderId = ProviderId::OpenAiGpt;
pub const GEMINI: ProviderId = ProviderId::GoogleGemini;
pub const CODEX: ProviderId = ProviderId::OpenAiCodex;
pub const OPENCODE: ProviderId = ProviderId::OpenCode;

pub struct Harness {
    pub orch: Arc<Orchestrator>,
    pub dispatch: Arc<DispatchGuard>,
    pub auth: UserAuthorizations,
    pub adapters: Vec<Arc<dyn ProviderAdapter>>,
    pub memory: Arc<Mutex<Memory>>,
    pub conversation: i64,
}

/// Every mock's `mock-free` model is authorized; `consent` lists the
/// providers the user allowed to see the conversation.
pub fn harness(mocks: &[Arc<MockProvider>], consent: &[ProviderId], limits: Limits) -> Harness {
    let memory = Arc::new(Mutex::new(Memory::in_memory().unwrap()));
    let conversation = {
        let m = memory.lock().unwrap();
        let project = m.project("proyecto-a").unwrap();
        let conversation = m.conversation(Some(project), "prueba").unwrap();
        if !consent.is_empty() {
            m.allow_sharing(conversation, true).unwrap();
        }
        for provider in consent {
            m.set_provider_consent(conversation, *provider, true)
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
    let dispatch = DispatchGuard::new(limits.max_concurrency);
    let orch = Arc::new(Orchestrator::new(
        adapters.clone(),
        Arc::clone(&memory),
        CostGuard,
        Personality::default(),
        limits,
        auth.clone(),
        Arc::clone(&dispatch),
    ));
    Harness {
        orch,
        dispatch,
        auth,
        adapters,
        memory,
        conversation,
    }
}

/// A fresh orchestrator over the same adapters, memory and guard (what the
/// app does when the personality or a declaration changes).
pub fn rebuild(h: &Harness) -> Arc<Orchestrator> {
    Arc::new(Orchestrator::new(
        h.adapters.clone(),
        Arc::clone(&h.memory),
        CostGuard,
        Personality::default(),
        Limits::default(),
        h.auth.clone(),
        Arc::clone(&h.dispatch),
    ))
}

pub fn ok(provider: ProviderId, text: &str) -> Arc<MockProvider> {
    MockProvider::new(provider, Scenario::ok(text))
}

pub fn input(h: &Harness, provider: ProviderId, message: &str) -> ChatInput {
    ChatInput {
        conversation: h.conversation,
        provider,
        model: "mock-free".into(),
        message: message.into(),
    }
}

pub async fn chat(
    h: &Harness,
    provider: ProviderId,
    message: &str,
) -> Result<orion_hub_core::orchestrator::Answer, orion_hub_core::orchestrator::HubError> {
    h.orch
        .chat(input(h, provider, message), CancellationToken::new())
        .await
}

pub fn stored(h: &Harness) -> Vec<norbanner_orion::Message> {
    h.memory.lock().unwrap().messages(h.conversation).unwrap()
}
