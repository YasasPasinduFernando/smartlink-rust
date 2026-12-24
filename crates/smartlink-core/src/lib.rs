//! SmartLink core: domain models, configuration, and connection scoring.

pub mod config;
pub mod error;
pub mod models;
pub mod scoring;

pub use config::{
    AppConfig, DataBudgetConfig, MonitoringConfig, SwitchingConfig, ThemePreference, XdgPaths,
};
pub use error::{Error, Result};
pub use models::{
    AdapterInfo, ConnectionCategory, ConnectionProfile, DeviceType, NetworkMeasurement,
    NetworkStatus, ReachabilityState, SwitchEvent, SwitchReason,
};
pub use scoring::score_connection;
