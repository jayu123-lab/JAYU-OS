//! Errors as the UI reads them: always `{kind, detail}` with `kind` in
//! snake_case and `detail` a redacted string (never an object, never a key).

use norbanner_orion::Error as MemoryError;
use orion_hub_core::{
    orchestrator::HubError, provider::ProviderError, redact::redact, secrets::SecretError,
};
use serde::Serialize;

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct UiError {
    pub kind: String,
    pub detail: String,
}

impl UiError {
    #[must_use]
    pub fn new(kind: &str, detail: &str) -> Self {
        Self {
            kind: kind.to_owned(),
            detail: redact(detail),
        }
    }

    #[must_use]
    pub fn invalid(detail: &str) -> Self {
        Self::new("invalid_request", detail)
    }

    /// A request is running (or an adapter still holds its slot).
    #[must_use]
    pub fn busy() -> Self {
        Self::new("busy", "hay una petición en curso; espera a que termine")
    }

    #[must_use]
    pub fn internal(detail: &str) -> Self {
        Self::new("internal", detail)
    }
}

impl From<&ProviderError> for UiError {
    fn from(error: &ProviderError) -> Self {
        match error {
            ProviderError::NotInstalled(d) => Self::new("not_installed", d),
            ProviderError::NotConnected => Self::new("not_connected", ""),
            ProviderError::AuthFailed(d) => Self::new("auth_failed", d),
            ProviderError::AuthExpired => Self::new("auth_expired", ""),
            ProviderError::QuotaExhausted(d) => Self::new("quota_exhausted", d),
            ProviderError::Offline => Self::new("offline", ""),
            ProviderError::Http { status, message } => {
                Self::new("http", &format!("{status}: {message}"))
            }
            ProviderError::Incomplete(d) => Self::new("incomplete", d),
            ProviderError::Cancelled => Self::new("cancelled", ""),
            ProviderError::CostBlocked(d) => Self::new("cost_blocked", d),
            ProviderError::Blocked(d) => Self::new("blocked", d),
            ProviderError::Protocol(d) => Self::new("protocol", d),
            ProviderError::StopUnconfirmed(d) => Self::new("stop_unconfirmed", d),
        }
    }
}

impl From<&HubError> for UiError {
    fn from(error: &HubError) -> Self {
        match error {
            HubError::Provider(e) => Self::from(e),
            HubError::Cancelled => Self::new("cancelled", ""),
            HubError::LoopDetected => Self::new("loop_detected", ""),
            HubError::RateLimited => Self::new("rate_limited", ""),
            HubError::ConsentRequired => Self::new("consent", ""),
            HubError::CouncilNotAuthorized | HubError::CrossReviewNotRequested => {
                Self::invalid(&error.to_string())
            }
            HubError::InvalidCouncil(d) => Self::new("invalid_council", d),
            HubError::UnknownProvider(_) | HubError::UnknownMessage(_) => {
                Self::invalid(&error.to_string())
            }
            HubError::Memory(_) => Self::internal(&error.to_string()),
        }
    }
}

impl From<&SecretError> for UiError {
    fn from(error: &SecretError) -> Self {
        match error {
            SecretError::MissingMemoryKey => Self::new("missing_memory_key", &error.to_string()),
            other => Self::internal(&other.to_string()),
        }
    }
}

impl From<MemoryError> for UiError {
    fn from(error: MemoryError) -> Self {
        match error {
            MemoryError::LoopDetected => Self::new("loop_detected", ""),
            MemoryError::ConsentRequired(_) | MemoryError::SharingNotAllowed => {
                Self::new("consent", "")
            }
            other => Self::internal(&other.to_string()),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_provider_error_has_a_flat_shape() {
        let cases = [
            (ProviderError::NotInstalled("x".into()), "not_installed"),
            (ProviderError::NotConnected, "not_connected"),
            (ProviderError::AuthFailed("x".into()), "auth_failed"),
            (ProviderError::AuthExpired, "auth_expired"),
            (ProviderError::QuotaExhausted("x".into()), "quota_exhausted"),
            (ProviderError::Offline, "offline"),
            (
                ProviderError::Http {
                    status: 500,
                    message: "m".into(),
                },
                "http",
            ),
            (ProviderError::Incomplete("x".into()), "incomplete"),
            (ProviderError::Cancelled, "cancelled"),
            (ProviderError::CostBlocked("x".into()), "cost_blocked"),
            (ProviderError::Blocked("x".into()), "blocked"),
            (ProviderError::Protocol("x".into()), "protocol"),
            (
                ProviderError::StopUnconfirmed("x".into()),
                "stop_unconfirmed",
            ),
        ];
        for (error, kind) in cases {
            let ui = UiError::from(&error);
            assert_eq!(ui.kind, kind);
            let json = serde_json::to_value(&ui).unwrap_or_default();
            assert!(json["detail"].is_string());
        }
    }

    #[test]
    fn new_errors_have_their_own_kind() {
        let council = UiError::from(&HubError::InvalidCouncil("3 proveedores máximo".into()));
        assert_eq!(council.kind, "invalid_council");
        assert!(council.detail.contains("3 proveedores"));
        assert_eq!(UiError::busy().kind, "busy");
        assert_eq!(
            UiError::from(&SecretError::MissingMemoryKey).kind,
            "missing_memory_key"
        );
    }

    #[test]
    fn details_are_redacted() {
        let ui = UiError::from(&ProviderError::AuthFailed(
            "falló con Bearer abcdef1234567890abcdef".into(),
        ));
        assert!(!ui.detail.contains("abcdef1234567890abcdef"));
    }
}
