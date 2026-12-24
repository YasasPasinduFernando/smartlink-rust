//! IPC error types.

use thiserror::Error;

pub type Result<T> = std::result::Result<T, IpcError>;

#[derive(Debug, Error)]
pub enum IpcError {
    #[error("I/O error: {0}")]
    Io(#[from] std::io::Error),

    #[error("JSON error: {0}")]
    Json(#[from] serde_json::Error),

    #[error("protocol error: {0}")]
    Protocol(String),

    #[error("validation error: {0}")]
    Validation(String),

    #[error("daemon not running (socket missing at {0})")]
    DaemonDown(String),

    #[error("another SmartLink daemon instance holds the lock at {0}")]
    AlreadyRunning(String),

    #[error("connection closed")]
    ConnectionClosed,

    #[error("path error: {0}")]
    Path(String),
}
