//! Domain models and enumerations for SmartLink.

use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use uuid::Uuid;

/// Physical or logical device classification.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize, Default)]
#[serde(rename_all = "snake_case")]
pub enum DeviceType {
    Wifi,
    Ethernet,
    UsbTether,
    UsbWifi,
    Modem,
    Bridge,
    Loopback,
    #[default]
    Unknown,
}

/// How SmartLink should treat a connection for switching decisions.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize, Default)]
#[serde(rename_all = "snake_case")]
pub enum ConnectionCategory {
    #[default]
    Unlimited,
    Limited,
    Preferred,
    Backup,
    Disabled,
}

/// Result of a reachability / connectivity probe.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize, Default)]
#[serde(rename_all = "snake_case")]
pub enum ReachabilityState {
    Ok,
    CaptivePortal,
    DnsFailure,
    NoRoute,
    Timeout,
    #[default]
    Unknown,
    Stale,
}

/// Why a switch was requested or performed.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SwitchReason {
    Manual,
    LowSpeed,
    ConnectivityLoss,
    FallbackLimited,
    FailbackUnlimited,
    Priority,
    BudgetExceeded,
    Rollback,
    Simulation,
}

/// Physical or virtual network adapter.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct AdapterInfo {
    pub name: String,
    pub device_type: DeviceType,
    #[serde(default)]
    pub mac_address: Option<String>,
    #[serde(default)]
    pub driver: Option<String>,
    #[serde(default)]
    pub is_up: bool,
    #[serde(default)]
    pub supports_wifi: bool,
    #[serde(default)]
    pub is_usb: bool,
    #[serde(default)]
    pub vendor: Option<String>,
    #[serde(default)]
    pub product: Option<String>,
}

impl AdapterInfo {
    /// Whether this adapter is a managed switching candidate.
    pub fn is_managed_candidate(&self) -> bool {
        matches!(
            self.device_type,
            DeviceType::Wifi
                | DeviceType::Ethernet
                | DeviceType::UsbTether
                | DeviceType::UsbWifi
                | DeviceType::Modem
        )
    }
}

/// A NetworkManager connection profile or simulated network.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ConnectionProfile {
    pub id: Uuid,
    pub name: String,
    #[serde(default)]
    pub ssid: Option<String>,
    #[serde(default)]
    pub device_type: DeviceType,
    #[serde(default)]
    pub interface: Option<String>,
    #[serde(default)]
    pub category: ConnectionCategory,
    #[serde(default = "default_priority")]
    pub priority: i32,
    #[serde(default = "default_true")]
    pub auto_switch_enabled: bool,
    #[serde(default)]
    pub is_active: bool,
    #[serde(default = "default_true")]
    pub is_saved: bool,
    #[serde(default)]
    pub signal_strength: Option<u8>,
    #[serde(default)]
    pub monthly_data_limit_bytes: Option<u64>,
    #[serde(default)]
    pub hard_limit: bool,
}

fn default_priority() -> i32 {
    100
}

fn default_true() -> bool {
    true
}

impl ConnectionProfile {
    pub fn new(id: Uuid, name: impl Into<String>) -> Self {
        Self {
            id,
            name: name.into(),
            ssid: None,
            device_type: DeviceType::Wifi,
            interface: None,
            category: ConnectionCategory::Unlimited,
            priority: 100,
            auto_switch_enabled: true,
            is_active: false,
            is_saved: true,
            signal_strength: None,
            monthly_data_limit_bytes: None,
            hard_limit: false,
        }
    }

    pub fn is_limited(&self) -> bool {
        self.category == ConnectionCategory::Limited
    }

    pub fn is_usable(&self) -> bool {
        self.category != ConnectionCategory::Disabled && self.auto_switch_enabled
    }
}

/// A single quality sample for a connection/interface.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct NetworkMeasurement {
    pub connection_id: Uuid,
    #[serde(default)]
    pub interface: Option<String>,
    #[serde(default)]
    pub download_mbps: Option<f64>,
    #[serde(default)]
    pub upload_mbps: Option<f64>,
    #[serde(default)]
    pub latency_ms: Option<f64>,
    #[serde(default)]
    pub packet_loss_pct: Option<f64>,
    #[serde(default)]
    pub jitter_ms: Option<f64>,
    #[serde(default)]
    pub signal_strength: Option<u8>,
    #[serde(default)]
    pub reachability: ReachabilityState,
    #[serde(default)]
    pub idle_rx_mbps: f64,
    #[serde(default)]
    pub idle_tx_mbps: f64,
    #[serde(default)]
    pub bytes_consumed_by_test: u64,
    #[serde(default)]
    pub is_capacity_estimate: bool,
    #[serde(default)]
    pub is_stale: bool,
    #[serde(default = "utc_now")]
    pub timestamp: DateTime<Utc>,
    #[serde(default)]
    pub notes: String,
}

fn utc_now() -> DateTime<Utc> {
    Utc::now()
}

impl NetworkMeasurement {
    pub fn new(connection_id: Uuid) -> Self {
        Self {
            connection_id,
            interface: None,
            download_mbps: None,
            upload_mbps: None,
            latency_ms: None,
            packet_loss_pct: None,
            jitter_ms: None,
            signal_strength: None,
            reachability: ReachabilityState::Unknown,
            idle_rx_mbps: 0.0,
            idle_tx_mbps: 0.0,
            bytes_consumed_by_test: 0,
            is_capacity_estimate: false,
            is_stale: false,
            timestamp: Utc::now(),
            notes: String::new(),
        }
    }

    pub fn age_seconds(&self, now: DateTime<Utc>) -> f64 {
        (now - self.timestamp).num_milliseconds().max(0) as f64 / 1000.0
    }

    pub fn mark_stale_if_old(&mut self, max_age_seconds: f64, now: DateTime<Utc>) {
        if self.age_seconds(now) > max_age_seconds {
            self.is_stale = true;
        }
    }
}

/// Aggregated live status for the dashboard / controller.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, Default)]
pub struct NetworkStatus {
    #[serde(default)]
    pub active_connection: Option<ConnectionProfile>,
    #[serde(default)]
    pub adapters: Vec<AdapterInfo>,
    #[serde(default)]
    pub available: Vec<ConnectionProfile>,
    #[serde(default)]
    pub latest_measurement: Option<NetworkMeasurement>,
    #[serde(default = "default_true")]
    pub auto_switch_enabled: bool,
    #[serde(default)]
    pub auto_switch_paused: bool,
    #[serde(default)]
    pub locked_connection_id: Option<Uuid>,
    #[serde(default)]
    pub dry_run: bool,
    #[serde(default)]
    pub simulation: bool,
    #[serde(default)]
    pub message: String,
}

/// Record of a connection switch attempt.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct SwitchEvent {
    pub from_connection_id: Option<Uuid>,
    pub to_connection_id: Option<Uuid>,
    pub reason: SwitchReason,
    pub success: bool,
    #[serde(default)]
    pub dry_run: bool,
    #[serde(default)]
    pub rolled_back: bool,
    #[serde(default)]
    pub detail: String,
    #[serde(default = "utc_now")]
    pub timestamp: DateTime<Utc>,
}

impl SwitchEvent {
    pub fn new(from: Option<Uuid>, to: Option<Uuid>, reason: SwitchReason, success: bool) -> Self {
        Self {
            from_connection_id: from,
            to_connection_id: to,
            reason,
            success,
            dry_run: false,
            rolled_back: false,
            detail: String::new(),
            timestamp: Utc::now(),
        }
    }
}
