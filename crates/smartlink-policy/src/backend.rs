//! Network backend port used by the switching engine.

use smartlink_core::{ConnectionProfile, Error, Result};
use uuid::Uuid;

/// Abstraction over NetworkManager / simulation backends.
pub trait NetworkBackend {
    fn list_connections(&self) -> Result<Vec<ConnectionProfile>>;

    fn get_active(&self) -> Result<Option<ConnectionProfile>>;

    /// Attempt to activate `id`.
    ///
    /// Returns `(success, rolled_back)`. On failure, implementations should try
    /// to restore `rollback_to` when provided.
    fn switch_to(
        &mut self,
        id: &Uuid,
        timeout_seconds: f64,
        rollback_to: Option<&Uuid>,
    ) -> Result<(bool, bool)>;

    /// Optional dry-run / mode label for event metadata.
    fn mode(&self) -> &str {
        "unknown"
    }
}

/// Simple error helper for backends that need a typed failure.
pub fn backend_error(msg: impl Into<String>) -> Error {
    Error::Config(msg.into())
}
