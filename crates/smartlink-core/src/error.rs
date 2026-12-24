//! Error types for SmartLink core operations.

use thiserror::Error;

/// Convenient result alias for SmartLink core.
pub type Result<T> = std::result::Result<T, Error>;

/// Errors that can occur in configuration, I/O, or domain validation.
#[derive(Debug, Error)]
pub enum Error {
    #[error("configuration error: {0}")]
    Config(String),

    #[error("I/O error: {0}")]
    Io(#[from] std::io::Error),

    #[error("TOML parse error: {0}")]
    TomlParse(#[from] toml::de::Error),

    #[error("TOML serialize error: {0}")]
    TomlSerialize(#[from] toml::ser::Error),

    #[error("invalid value: {0}")]
    InvalidValue(String),

    #[error("path error: {0}")]
    Path(String),
}
