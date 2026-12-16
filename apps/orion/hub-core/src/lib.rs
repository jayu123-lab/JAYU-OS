//! ORION AI HUB core. Independent of the JAYU OS shell: if this crate or the
//! app built on it fails, the desktop is unaffected.
//!
//! Module ownership (one writer per module):
//! - `provider`: the shared contract (stable; change only with the lead's OK).
//! - `cost`, `consent`, `personality`, `secrets`, `vault`, `orchestrator`,
//!   `redact`, `mock`: core.
//! - `providers::*`, `procs`, `lifecycle`: adapters, child-process hygiene and
//!   the detached start/stop state machine of their servers.

pub mod consent;
pub mod cost;
pub mod lifecycle;
pub mod orchestrator;
pub mod personality;
pub mod procs;
pub mod provider;
pub mod providers;
pub mod redact;
pub mod secrets;
pub mod vault;

#[cfg(any(test, feature = "mocks"))]
pub mod mock;

pub use provider::*;
