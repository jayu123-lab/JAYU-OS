//! What may leave this computer. The context of a request is built here and
//! only here, always through `Memory::provider_context_for`, so a provider
//! gets history only if the user consented for that conversation and
//! provider. Files are never attached.

use norbanner_orion::{Error as MemoryError, Memory};
use serde::{Deserialize, Serialize};

use crate::provider::ProviderId;

/// What a provider is allowed to receive for one conversation.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct ConsentScope {
    pub conversation: i64,
    pub provider: String,
    /// Recent messages and summary of the conversation.
    pub history: bool,
    /// Project decisions and open tasks. They travel inside the same memory
    /// context, so they are shared exactly when `history` is.
    pub project_memory: bool,
}

/// The context to put in `ChatRequest::context`, and what to tell the user.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ContextBuild {
    pub context: String,
    pub shared: bool,
    /// Set when nothing was shared, for the UI to show.
    pub notice: Option<String>,
}

pub const NO_CONSENT_NOTICE: &str = "Sin consentimiento para este proveedor: solo se envía el mensaje actual, sin historial ni memoria del proyecto.";

pub fn scope(
    memory: &Memory,
    conversation: i64,
    provider: ProviderId,
) -> Result<ConsentScope, MemoryError> {
    let shared = memory.provider_consent(conversation, provider)?;
    Ok(ConsentScope {
        conversation,
        provider: provider.as_str().to_owned(),
        history: shared,
        project_memory: shared,
    })
}

/// Builds the context for `provider`. Without consent the context is empty
/// and `notice` says so; other memory errors are returned.
pub fn build_context(
    memory: &Memory,
    conversation: i64,
    provider: ProviderId,
    budget_chars: usize,
) -> Result<ContextBuild, MemoryError> {
    let denied = || ContextBuild {
        context: String::new(),
        shared: false,
        notice: Some(NO_CONSENT_NOTICE.to_owned()),
    };
    if !memory.provider_consent(conversation, provider)? {
        return Ok(denied());
    }
    match memory.provider_context_for(conversation, provider, budget_chars) {
        Ok(context) => Ok(ContextBuild {
            context,
            shared: true,
            notice: None,
        }),
        Err(MemoryError::ConsentRequired(_) | MemoryError::SharingNotAllowed) => Ok(denied()),
        Err(other) => Err(other),
    }
}
