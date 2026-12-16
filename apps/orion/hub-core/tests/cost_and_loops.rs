//! Cost guard, no fallback and loop prevention.
#![allow(clippy::unwrap_used, clippy::expect_used)]

mod common;

use common::*;
use orion_hub_core::{
    cost::{CostGuard, UserAuthorizations},
    mock::{MockProvider, Scenario},
    orchestrator::{ChatInput, HubError, Limits},
    provider::{CostClass, ProviderError},
};
use tokio_util::sync::CancellationToken;

fn blocked(error: &HubError) -> bool {
    matches!(error, HubError::Provider(ProviderError::CostBlocked(_)))
}

async fn chat_model(h: &Harness, model: &str) -> Result<(), HubError> {
    h.orch
        .chat(
            ChatInput {
                conversation: h.conversation,
                provider: GPT,
                model: model.into(),
                message: "hola".into(),
            },
            CancellationToken::new(),
        )
        .await
        .map(|_| ())
}

fn models_provider() -> std::sync::Arc<MockProvider> {
    MockProvider::with_models(
        GPT,
        Scenario::ok("ok"),
        vec![
            MockProvider::model("mock-free", CostClass::Free),
            MockProvider::model("mock-plan", CostClass::PlanIncluded),
            MockProvider::model("mock-paid", CostClass::Paid),
            MockProvider::model("mock-unknown", CostClass::Unknown),
            MockProvider::model("mock-free-unauthorized", CostClass::Free),
        ],
    )
}

#[tokio::test]
async fn paid_and_unknown_cost_models_are_always_blocked_and_never_sent() {
    let mock = models_provider();
    let alternative = ok(GEMINI, "alternativa");
    let h = harness(&[mock.clone(), alternative.clone()], &[], Limits::default());
    h.orch.set_authorizations({
        let mut auth = UserAuthorizations::default();
        // Even if the user authorizes them, paid and unknown stay blocked.
        for model in ["mock-free", "mock-plan", "mock-paid", "mock-unknown"] {
            auth.allow(GPT, model);
        }
        auth
    });
    assert!(blocked(&chat_model(&h, "mock-paid").await.unwrap_err()));
    assert!(blocked(&chat_model(&h, "mock-unknown").await.unwrap_err()));
    assert!(blocked(
        &chat_model(&h, "mock-no-existe").await.unwrap_err()
    ));
    assert_eq!(mock.calls(), 0);
    assert_eq!(alternative.calls(), 0, "no hay fallback a otro proveedor");
    chat_model(&h, "mock-free").await.unwrap();
    chat_model(&h, "mock-plan").await.unwrap();
    assert_eq!(mock.calls(), 2);
}

#[tokio::test]
async fn a_free_model_the_user_did_not_authorize_is_blocked() {
    let mock = models_provider();
    let h = harness(std::slice::from_ref(&mock), &[], Limits::default());
    assert!(blocked(
        &chat_model(&h, "mock-free-unauthorized").await.unwrap_err()
    ));
    assert_eq!(mock.calls(), 0);
}

#[test]
fn authorizations_round_trip_through_json() {
    let mut auth = UserAuthorizations::default();
    auth.allow(GPT, "mock-free");
    let json = serde_json::to_string(&auth).unwrap();
    let back: UserAuthorizations = serde_json::from_str(&json).unwrap();
    assert_eq!(auth, back);
    let model = MockProvider::model("mock-free", CostClass::Free);
    assert!(CostGuard.check(GPT, &model, &back).is_ok());
    assert!(CostGuard.check(GEMINI, &model, &back).is_err());
}

#[tokio::test]
async fn a_repeated_identical_request_is_stopped_as_a_loop() {
    let mock = ok(GPT, "ok");
    let limits = Limits {
        loop_threshold: 2,
        ..Limits::default()
    };
    let h = harness(std::slice::from_ref(&mock), &[], limits);
    chat(&h, GPT, "lo mismo").await.unwrap();
    chat(&h, GPT, "lo mismo").await.unwrap();
    assert_eq!(
        chat(&h, GPT, "lo mismo").await.unwrap_err(),
        HubError::LoopDetected
    );
    assert_eq!(mock.calls(), 2);
    chat(&h, GPT, "otra cosa").await.unwrap();
}

#[tokio::test]
async fn too_many_requests_per_minute_are_refused() {
    let mock = ok(GPT, "ok");
    let limits = Limits {
        max_requests_per_minute: 2,
        ..Limits::default()
    };
    let h = harness(std::slice::from_ref(&mock), &[], limits);
    chat(&h, GPT, "uno").await.unwrap();
    chat(&h, GPT, "dos").await.unwrap();
    assert_eq!(
        chat(&h, GPT, "tres").await.unwrap_err(),
        HubError::RateLimited
    );
    assert_eq!(mock.calls(), 2);
}

#[tokio::test]
async fn official_usage_is_kept_when_the_provider_reports_it() {
    use orion_hub_core::provider::UsageSource;
    let h = harness(&[ok(GPT, "ok")], &[], Limits::default());
    assert_eq!(
        chat(&h, GPT, "hola").await.unwrap().usage.source,
        UsageSource::Official
    );
}
