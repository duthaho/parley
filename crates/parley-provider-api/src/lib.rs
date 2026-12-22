//! Adapter contracts from DUTH-240 §3.4, frozen at design revision 2598dcc.
//! Content types intentionally do not implement Debug or Serialize: they must
//! never be logged or exposed by IPC accidentally. Core owns IPC projections.
mod contracts;
mod error;
mod models;
mod network;
mod secrets;

pub use async_trait::async_trait;
pub use contracts::*;
pub use error::*;
pub use inventory;
pub use models::*;
pub use network::*;
pub use secrets::*;
