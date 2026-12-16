//! Cost guard: nothing paid or of unknown cost is ever sent, and nothing is
//! sent to a model the user has not explicitly authorized. There is no
//! fallback to another model or provider: a blocked call simply stops.

use std::collections::{BTreeMap, BTreeSet};

use serde::{Deserialize, Serialize};

use crate::provider::{CostClass, ModelInfo, ProviderError, ProviderId};

/// Models the user has explicitly allowed, per provider (by `Provider::as_str`).
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct UserAuthorizations {
    #[serde(default)]
    pub allowed_models: BTreeMap<String, BTreeSet<String>>,
}

impl UserAuthorizations {
    pub fn allow(&mut self, provider: ProviderId, model: &str) {
        self.allowed_models
            .entry(provider.as_str().to_owned())
            .or_default()
            .insert(model.to_owned());
    }

    pub fn revoke(&mut self, provider: ProviderId, model: &str) {
        if let Some(models) = self.allowed_models.get_mut(provider.as_str()) {
            models.remove(model);
        }
    }

    #[must_use]
    pub fn is_allowed(&self, provider: ProviderId, model: &str) -> bool {
        self.allowed_models
            .get(provider.as_str())
            .is_some_and(|models| models.contains(model))
    }
}

#[derive(Clone, Copy, Debug, Default)]
pub struct CostGuard;

impl CostGuard {
    /// `Ok` only for `Free` or `PlanIncluded` models the user authorized.
    pub fn check(
        &self,
        provider: ProviderId,
        model: &ModelInfo,
        auth: &UserAuthorizations,
    ) -> Result<(), ProviderError> {
        match model.cost {
            CostClass::Free | CostClass::PlanIncluded => {}
            CostClass::Paid => {
                return Err(ProviderError::CostBlocked(format!(
                    "el modelo {} es de pago y no se usa nunca",
                    model.id
                )));
            }
            CostClass::Unknown => {
                return Err(ProviderError::CostBlocked(format!(
                    "no se pudo confirmar que el modelo {} sea gratuito o esté incluido en el plan ({})",
                    model.id, model.cost_evidence
                )));
            }
        }
        if !auth.is_allowed(provider, &model.id) {
            return Err(ProviderError::CostBlocked(format!(
                "el modelo {} no está autorizado por el usuario",
                model.id
            )));
        }
        Ok(())
    }
}
