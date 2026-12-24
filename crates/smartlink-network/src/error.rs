//! Error types for network backends.

use thiserror::Error;

pub type Result<T> = std::result::Result<T, NetworkError>;

#[derive(Debug, Error)]
pub enum NetworkError {
    #[error("connection not found: {0}")]
    NotFound(String),

    #[error("switch already in progress")]
    SwitchInProgress,

    #[error("live NetworkManager mutations are disabled (enable live_mode)")]
    LiveModeDisabled,

    #[error("NetworkManager D-Bus error: {0}")]
    Dbus(String),

    #[error("I/O error: {0}")]
    Io(#[from] std::io::Error),

    #[error("operation failed: {0}")]
    Failed(String),
}
