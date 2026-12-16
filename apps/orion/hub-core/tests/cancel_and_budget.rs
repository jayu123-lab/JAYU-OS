//! Cancellation keeps the slot busy until the adapter really stops, the
//! token budget is reserved and settled, quota renewal and call registration.
#![allow(clippy::unwrap_used, clippy::expect_used)]

mod common;

use std::{sync::Arc, time::Duration};

use common::*;
use orion_hub_core::{
    mock::{MockProvider, Scenario},
    orchestrator::{HubError, Limits, today_utc},
    provider::ProviderError,
};
use tokio_util::sync::CancellationToken;

fn remaining(h: &Harness, provider: orion_hub_core::provider::ProviderId) -> i64 {
    h.memory
        .lock()
        .unwrap()
        .remaining_tokens(provider, &today_utc())
        .unwrap()
        .unwrap()
}

fn set_limit(h: &Harness, provider: orion_hub_core::provider::ProviderId, limit: i64) {
    h.memory
        .lock()
        .unwrap()
        .set_daily_limit(provider, &today_utc(), limit)
        .unwrap();
}

fn small_output() -> Limits {
    Limits {
        max_output_tokens: 50,
        ..Limits::default()
    }
}

#[tokio::test]
async fn the_slot_stays_busy_until_a_slow_adapter_acknowledges_the_cancel() {
    let slow = MockProvider::new(GPT, Scenario::SlowAck(Duration::from_millis(1200)));
    let h = harness(std::slice::from_ref(&slow), &[], Limits::default());
    let cancel = CancellationToken::new();
    let orch = Arc::clone(&h.orch);
    let request = input(&h, GPT, "hola");
    let run = tokio::spawn({
        let cancel = cancel.clone();
        async move { orch.chat(request, cancel).await }
    });
    tokio::time::sleep(Duration::from_millis(100)).await;
    assert!(h.orch.is_busy());
    cancel.cancel();
    // Well past the old 300 ms grace: the adapter has not returned yet.
    tokio::time::sleep(Duration::from_millis(600)).await;
    assert!(h.orch.is_busy(), "la plaza no se libera antes de tiempo");
    assert_eq!(slow.in_flight(), 1);
    assert_eq!(run.await.unwrap().unwrap_err(), HubError::Cancelled);
    assert!(!h.orch.is_busy());
    assert_eq!(slow.in_flight(), 0);
    assert_eq!(
        slow.shutdowns(),
        0,
        "reconoció a tiempo: no hace falta matarlo"
    );
    assert!(
        stored(&h)
            .iter()
            .all(|m| m.origin != norbanner_orion::Origin::Assistant)
    );
}

#[tokio::test(start_paused = true)]
async fn an_adapter_that_ignores_the_cancel_is_shut_down_before_cancelled_is_returned() {
    let stubborn = MockProvider::new(GPT, Scenario::Stubborn);
    let h = harness(std::slice::from_ref(&stubborn), &[], Limits::default());
    let cancel = CancellationToken::new();
    let orch = Arc::clone(&h.orch);
    let request = input(&h, GPT, "hola");
    let run = tokio::spawn({
        let cancel = cancel.clone();
        async move { orch.chat(request, cancel).await }
    });
    tokio::time::sleep(Duration::from_millis(100)).await;
    cancel.cancel();
    tokio::time::sleep(Duration::from_secs(3)).await;
    assert!(h.orch.is_busy());
    assert_eq!(stubborn.shutdowns(), 0, "todavía dentro del plazo");
    assert_eq!(run.await.unwrap().unwrap_err(), HubError::Cancelled);
    assert_eq!(stubborn.shutdowns(), 1, "se mató el servidor");
    assert_eq!(stubborn.in_flight(), 0);
    assert!(!h.orch.is_busy());
}

#[tokio::test]
async fn the_budget_is_reserved_and_settled_with_the_real_usage() {
    let mock = ok(GPT, "ok");
    let h = harness(std::slice::from_ref(&mock), &[], small_output());
    set_limit(&h, GPT, 5000);
    let answer = chat(&h, GPT, "hola").await.unwrap();
    let used = 5000 - remaining(&h, GPT);
    let real =
        i64::try_from(answer.usage.input_tokens.unwrap() + answer.usage.output_tokens.unwrap())
            .unwrap();
    assert_eq!(used, real, "se concilia con el uso real, no con la reserva");
}

#[tokio::test]
async fn a_reservation_that_does_not_fit_blocks_the_call_before_sending() {
    let mock = ok(GPT, "ok");
    let h = harness(std::slice::from_ref(&mock), &[], Limits::default());
    set_limit(&h, GPT, 10);
    let error = chat(&h, GPT, "hola").await.unwrap_err();
    assert!(matches!(
        error,
        HubError::Provider(ProviderError::QuotaExhausted(_))
    ));
    assert_eq!(mock.calls(), 0);
    assert_eq!(remaining(&h, GPT), 10, "nada quedó reservado");
}

#[tokio::test]
async fn a_budget_overrun_blocks_the_next_call() {
    let mock = ok(GPT, "ok");
    mock.set_reported_usage(4000, 4000);
    let h = harness(std::slice::from_ref(&mock), &[], small_output());
    set_limit(&h, GPT, 3000);
    chat(&h, GPT, "uno").await.unwrap();
    assert_eq!(
        remaining(&h, GPT),
        0,
        "el exceso se anota, el saldo queda a 0"
    );
    let error = chat(&h, GPT, "dos").await.unwrap_err();
    assert!(matches!(
        error,
        HubError::Provider(ProviderError::QuotaExhausted(_))
    ));
    assert_eq!(mock.calls(), 1);
}

#[tokio::test]
async fn cancelled_and_failed_calls_are_settled_too() {
    // Failed before reaching the provider: nothing is charged.
    let offline = MockProvider::new(GPT, Scenario::Offline);
    let h = harness(std::slice::from_ref(&offline), &[], small_output());
    set_limit(&h, GPT, 5000);
    chat(&h, GPT, "hola").await.unwrap_err();
    assert_eq!(remaining(&h, GPT), 5000);

    // Cut off after streaming: the input and the partial text are charged,
    // but not the whole reservation.
    let slow = MockProvider::new(GEMINI, Scenario::Slow);
    let h = harness(std::slice::from_ref(&slow), &[], small_output());
    set_limit(&h, GEMINI, 5000);
    let cancel = CancellationToken::new();
    let trigger = cancel.clone();
    tokio::spawn(async move {
        tokio::time::sleep(Duration::from_millis(100)).await;
        trigger.cancel();
    });
    let error = h
        .orch
        .chat(input(&h, GEMINI, "hola"), cancel)
        .await
        .unwrap_err();
    assert_eq!(error, HubError::Cancelled);
    let left = remaining(&h, GEMINI);
    assert!(left < 5000, "se cobró lo consumido");
    assert!(left > 5000 - 50 - 1000, "pero no una reserva entera");

    // A panic inside the adapter charges the whole reservation (worst case).
    let panic = MockProvider::new(CODEX, Scenario::Panic);
    let h = harness(std::slice::from_ref(&panic), &[], small_output());
    set_limit(&h, CODEX, 5000);
    chat(&h, CODEX, "hola").await.unwrap_err();
    assert!(remaining(&h, CODEX) < 5000 - 50);
}

#[tokio::test]
async fn an_exhausted_quota_is_released_once_its_reset_time_has_passed() {
    let mock = ok(GPT, "ok");
    let h = harness(std::slice::from_ref(&mock), &[], Limits::default());
    mock.set_quota_exhausted(true);
    let blocked = |e: &HubError| matches!(e, HubError::Provider(ProviderError::QuotaExhausted(_)));

    mock.set_resets_at(Some("2999-01-01T00:00:00Z"));
    assert!(blocked(&chat(&h, GPT, "a").await.unwrap_err()));
    mock.set_resets_at(Some("no es una fecha"));
    assert!(blocked(&chat(&h, GPT, "b").await.unwrap_err()));
    mock.set_resets_at(None);
    assert!(blocked(&chat(&h, GPT, "c").await.unwrap_err()));
    assert_eq!(mock.calls(), 0);

    mock.set_resets_at(Some("2020-05-06T07:08:09.5+02:00"));
    chat(&h, GPT, "d").await.unwrap();
    mock.set_resets_at(Some("1600000000"));
    chat(&h, GPT, "e").await.unwrap();
    assert_eq!(mock.calls(), 2);

    // No reset time: the UI asks for a fresh reading.
    mock.set_resets_at(None);
    assert!(h.orch.refresh_quota(GPT).await.unwrap().exhausted);
    mock.set_quota_exhausted(false);
    assert!(!h.orch.refresh_quota(GPT).await.unwrap().exhausted);
    chat(&h, GPT, "f").await.unwrap();
}

#[tokio::test]
async fn refused_calls_leave_no_trace_in_the_pace_or_loop_counters() {
    let mock = ok(GPT, "ok");
    let limits = Limits {
        loop_threshold: 1,
        max_requests_per_minute: 1,
        ..Limits::default()
    };
    let h = harness(std::slice::from_ref(&mock), &[], limits);
    // Blocked by cost (unknown model) many times with the same text.
    for _ in 0..4 {
        let error = h
            .orch
            .chat(
                orion_hub_core::orchestrator::ChatInput {
                    conversation: h.conversation,
                    provider: GPT,
                    model: "mock-no-existe".into(),
                    message: "hola".into(),
                },
                CancellationToken::new(),
            )
            .await
            .unwrap_err();
        assert!(matches!(
            error,
            HubError::Provider(ProviderError::CostBlocked(_))
        ));
    }
    // The single allowed call of the minute and the single allowed repetition
    // are still available.
    chat(&h, GPT, "hola").await.unwrap();
    assert_eq!(
        chat(&h, GPT, "otra").await.unwrap_err(),
        HubError::RateLimited
    );
}

#[tokio::test(start_paused = true)]
async fn an_adapter_that_never_returns_poisons_its_provider_and_keeps_the_slot() {
    let stuck = MockProvider::new(GPT, Scenario::Unkillable);
    let other = ok(GEMINI, "ok");
    let h = harness(
        &[Arc::clone(&stuck), Arc::clone(&other)],
        &[],
        Limits::default(),
    );
    let cancel = CancellationToken::new();
    let orch = Arc::clone(&h.orch);
    let request = input(&h, GPT, "hola");
    let run = tokio::spawn({
        let cancel = cancel.clone();
        async move { orch.chat(request, cancel).await }
    });
    tokio::time::sleep(Duration::from_millis(100)).await;
    cancel.cancel();
    assert_eq!(run.await.unwrap().unwrap_err(), HubError::Cancelled);
    assert_eq!(stuck.shutdowns(), 1);
    assert!(
        h.orch.is_busy(),
        "la plaza NO se libera si no hubo confirmación"
    );
    // New sends to that provider are refused with a clear message.
    let error = chat(&h, GPT, "otra").await.unwrap_err();
    assert!(
        matches!(&error, HubError::Provider(ProviderError::Blocked(m)) if m.contains("reinicia ORION")),
        "{error:?}"
    );
    assert_eq!(stuck.calls(), 1);
    // The other provider still works with the remaining slot.
    assert!(chat(&h, GEMINI, "hola").await.is_ok());
}

#[tokio::test]
async fn the_reservation_uses_the_model_output_limit_when_the_cap_cannot_be_enforced() {
    let mut model = MockProvider::model("mock-free", orion_hub_core::provider::CostClass::Free);
    model.output_limit = Some(10_000);
    let mock = MockProvider::with_models(OPENCODE, Scenario::ok("ok"), vec![model]);
    let h = harness(std::slice::from_ref(&mock), &[], small_output());
    set_limit(&h, OPENCODE, 5000);
    // Cap 50 would fit, but the model may answer up to 10 000 tokens.
    let error = chat(&h, OPENCODE, "hola").await.unwrap_err();
    assert!(matches!(
        error,
        HubError::Provider(ProviderError::QuotaExhausted(_))
    ));
    assert_eq!(mock.calls(), 0);
}

#[tokio::test]
async fn a_poisoned_provider_stays_blocked_after_the_orchestrator_is_rebuilt() {
    let stuck = MockProvider::new(GPT, Scenario::StopUnconfirmed);
    let h = harness(std::slice::from_ref(&stuck), &[], Limits::default());
    let error = chat(&h, GPT, "hola").await.unwrap_err();
    assert!(
        matches!(error, HubError::Provider(ProviderError::StopUnconfirmed(_))),
        "{error:?}"
    );
    // The stop was not confirmed: provider blocked and slot retained.
    assert!(h.orch.is_busy(), "la plaza se retiene");
    // A rebuilt orchestrator (personality or declaration change) shares the guard.
    let fresh = rebuild(&h);
    assert!(
        fresh.is_busy(),
        "la plaza retenida sobrevive a la reconstrucción"
    );
    let request = input(&h, GPT, "otra");
    let error = fresh
        .chat(request, CancellationToken::new())
        .await
        .unwrap_err();
    assert!(
        matches!(&error, HubError::Provider(ProviderError::Blocked(m)) if m.contains("reinicia ORION")),
        "{error:?}"
    );
    assert_eq!(stuck.calls(), 1);
}

#[tokio::test]
async fn stop_unconfirmed_from_models_poisons_and_keeps_the_slot() {
    let stuck = MockProvider::new(GPT, Scenario::ok("ok"));
    stuck.set_models_stop_unconfirmed(true);
    let h = harness(std::slice::from_ref(&stuck), &[], Limits::default());
    let error = chat(&h, GPT, "hola").await.unwrap_err();
    assert!(
        matches!(error, HubError::Provider(ProviderError::StopUnconfirmed(_))),
        "{error:?}"
    );
    assert!(h.orch.is_busy(), "la plaza se retiene");
    let request = input(&h, GPT, "otra");
    let error = rebuild(&h)
        .chat(request, CancellationToken::new())
        .await
        .unwrap_err();
    assert!(
        matches!(&error, HubError::Provider(ProviderError::Blocked(m)) if m.contains("reinicia ORION")),
        "{error:?}"
    );
    assert_eq!(stuck.calls(), 0);
}

/// (b) A hanging stop in progress when the user cancels: `shutdown()` returns
/// within its own deadline (no deadlock), the provider ends up poisoned and the
/// slot stays taken because nothing confirmed the stop.
#[tokio::test(start_paused = true)]
async fn a_hanging_stop_during_a_cancel_poisons_the_provider_without_deadlock() {
    let slow = MockProvider::new(GPT, Scenario::SlowStop);
    let h = harness(std::slice::from_ref(&slow), &[], Limits::default());
    let cancel = CancellationToken::new();
    let orch = Arc::clone(&h.orch);
    let request = input(&h, GPT, "hola");
    let run = tokio::spawn({
        let cancel = cancel.clone();
        async move { orch.chat(request, cancel).await }
    });
    tokio::time::sleep(Duration::from_millis(100)).await;
    cancel.cancel();
    let result = tokio::time::timeout(Duration::from_secs(60), run)
        .await
        .expect("interbloqueo: el cancel no terminó")
        .unwrap();
    assert_eq!(result.unwrap_err(), HubError::Cancelled);
    assert_eq!(slow.shutdowns(), 1);
    assert!(slow.lifecycle_failed(), "la parada no se confirmó");
    assert!(
        h.orch.is_busy(),
        "la plaza NO se libera si no hubo confirmación"
    );
    let error = chat(&h, GPT, "otra").await.unwrap_err();
    assert!(
        matches!(&error, HubError::Provider(ProviderError::Blocked(m)) if m.contains("reinicia ORION")),
        "{error:?}"
    );
}
