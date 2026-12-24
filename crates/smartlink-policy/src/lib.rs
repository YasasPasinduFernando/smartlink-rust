//! SmartLink switching policy: evaluate and apply network switch decisions.

pub mod backend;
pub mod decision;
pub mod engine;

pub use backend::NetworkBackend;
pub use decision::{SwitchAction, SwitchDecision};
pub use engine::SwitchingEngine;
