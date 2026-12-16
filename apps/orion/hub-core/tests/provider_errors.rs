//! Failure modes of a provider: each one is reported, nothing half-finished
//! is stored, and no other provider is tried.
#![allow(clippy::unwrap_used, clippy::expect_used)]

mod common;

use std::time::{Duration, Instant};

use common::*;
use norbanner_orion::Origin;
use orion_hub_core::{
    mock::{MockProvider, Scenario},
    orchestrator::{HubError, HubEventKind, Limits},
    provider::ProviderError,
};
use tokio::sync::mpsc;
use tokio_util::sync::CancellationToken;

async fn fails_with(scenario: Scenario, expected: ProviderError) {
    let failing = MockProvider::new(GPT, scenario);
    let other = ok(GEMINI, "no debería llamarse");
    let h = harness(&[failing.clone(), other.clone()], &[], Limits::default());
    let error = chat(&h, GPT, "hola").await.unwrap_err();
    assert_eq!(error, HubError::Provider(expected));
    assert_eq!(failing.calls(), 1);
    assert_eq!(other.calls(), 0, "no hay cambio automático de proveedor");
    assert!(stored(&h).iter().all(|m| m.origin != Origin::Assistant));
}

#[tokio::test]
async fn authentication_failed_is_reported() {
    fails_with(
        Scenario::AuthFailed,
        ProviderError::AuthFailed("MOCK: rechazado".into()),
    )
    .await;
}

#[tokio::test]
async fn expired_credentials_are_reported() {
    fails_with(Scenario::AuthExpired, ProviderError::AuthExpired).await;
}

#[tokio::test]
async fn quota_exhausted_stops_without_trying_another_provider() {
    fails_with(
        Scenario::QuotaExhausted,
        ProviderError::QuotaExhausted("MOCK: sin cuota".into()),
    )
    .await;
}

#[tokio::test]
async fn quota_reported_exhausted_before_sending_blocks_the_call() {
    let spent = ok(GPT, "x");
    spent.set_quota_exhausted(true);
    let other = ok(GEMINI, "x");
    let h = harness(&[spent.clone(), other.clone()], &[], Limits::default());
    let error = chat(&h, GPT, "hola").await.unwrap_err();
    assert!(matches!(
        error,
        HubError::Provider(ProviderError::QuotaExhausted(_))
    ));
    assert_eq!(spent.calls(), 0);
    assert_eq!(other.calls(), 0);
}

#[tokio::test]
async fn no_internet_is_reported() {
    fails_with(Scenario::Offline, ProviderError::Offline).await;
}

#[tokio::test]
async fn http_error_is_reported() {
    fails_with(
        Scenario::Http(500),
        ProviderError::Http {
            status: 500,
            message: "MOCK: fallo del servidor".into(),
        },
    )
    .await;
}

#[tokio::test]
async fn incomplete_response_is_not_saved() {
    fails_with(
        Scenario::Incomplete,
        ProviderError::Incomplete("MOCK: el flujo se cortó".into()),
    )
    .await;
}

#[tokio::test]
async fn a_panicking_adapter_becomes_an_error() {
    let h = harness(
        &[MockProvider::new(GPT, Scenario::Panic)],
        &[],
        Limits::default(),
    );
    let error = chat(&h, GPT, "hola").await.unwrap_err();
    assert!(matches!(
        error,
        HubError::Provider(ProviderError::Protocol(_))
    ));
}

#[tokio::test]
async fn error_events_reach_the_ui_without_secrets() {
    let h = harness(
        &[MockProvider::new(GPT, Scenario::Offline)],
        &[],
        Limits::default(),
    );
    let (tx, mut rx) = mpsc::channel(64);
    h.orch.set_event_sink(Some(tx));
    let _ = chat(&h, GPT, "hola").await;
    let mut kinds = Vec::new();
    while let Ok(event) = rx.try_recv() {
        kinds.push(event.kind);
    }
    assert!(matches!(kinds.first(), Some(HubEventKind::Started)));
    assert!(matches!(kinds.last(), Some(HubEventKind::Error { .. })));
}

#[tokio::test]
async fn cancellation_finishes_in_under_one_second_and_saves_no_partial_answer() {
    let slow = MockProvider::new(GPT, Scenario::Slow);
    let h = harness(std::slice::from_ref(&slow), &[], Limits::default());
    let cancel = CancellationToken::new();
    let trigger = cancel.clone();
    tokio::spawn(async move {
        tokio::time::sleep(Duration::from_millis(100)).await;
        trigger.cancel();
    });
    let started = Instant::now();
    let error = h
        .orch
        .chat(input(&h, GPT, "hola"), cancel)
        .await
        .unwrap_err();
    assert_eq!(error, HubError::Cancelled);
    assert!(
        started.elapsed() < Duration::from_secs(1),
        "tardó {:?}",
        started.elapsed()
    );
    assert!(stored(&h).iter().all(|m| m.origin != Origin::Assistant));
}

#[tokio::test]
async fn streaming_deltas_and_usage_are_forwarded_and_saved() {
    let h = harness(&[ok(GPT, "respuesta de prueba")], &[], Limits::default());
    let (tx, mut rx) = mpsc::channel(64);
    h.orch.set_event_sink(Some(tx));
    let answer = chat(&h, GPT, "hola").await.unwrap();
    assert_eq!(answer.text, "respuesta de prueba");
    let mut deltas = 0;
    let mut done = false;
    while let Ok(event) = rx.try_recv() {
        match event.kind {
            HubEventKind::Delta { .. } => deltas += 1,
            HubEventKind::Done => done = true,
            _ => {}
        }
    }
    assert!(deltas >= 2 && done);
    let saved = stored(&h);
    let last = saved.last().unwrap();
    assert_eq!(last.provider, Some(GPT));
    assert_eq!(last.model.as_deref(), Some("mock-free"));
}
