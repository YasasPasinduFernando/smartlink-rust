//! Length-prefixed JSON request/response protocol.

use serde::{Deserialize, Serialize};
use smartlink_core::{
    AppConfig, ConnectionCategory, ConnectionProfile, NetworkStatus, SwitchEvent,
};
use uuid::Uuid;

/// Client → daemon commands.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "cmd", rename_all = "snake_case", deny_unknown_fields)]
pub enum Request {
    Status,
    Networks,
    Connect {
        uuid: Uuid,
    },
    AutoEnable,
    AutoDisable,
    Pause,
    Resume,
    Usage,
    History,
    ConfigGet,
    ConfigSet {
        config: AppConfig,
    },
    Doctor,
    Simulate {
        scenario: String,
    },
    /// Lock to a specific connection, or unlock when `uuid` is `None`.
    Lock {
        #[serde(default)]
        uuid: Option<Uuid>,
    },
    Emergency5g,
    Shutdown,
    /// Update category and/or priority for a known connection.
    SetNetwork {
        uuid: Uuid,
        #[serde(default)]
        category: Option<ConnectionCategory>,
        #[serde(default)]
        priority: Option<i32>,
    },
}

impl Request {
    /// Extra semantic validation beyond serde decoding.
    pub fn validate(&self) -> Result<(), String> {
        match self {
            Request::Connect { uuid } if uuid.is_nil() => {
                Err("connect uuid must not be nil".into())
            }
            Request::Simulate { scenario } if scenario.trim().is_empty() => {
                Err("simulate scenario must not be empty".into())
            }
            Request::Lock { uuid: Some(u) } if u.is_nil() => {
                Err("lock uuid must not be nil (use null to unlock)".into())
            }
            Request::SetNetwork {
                uuid,
                category,
                priority,
            } if uuid.is_nil() || (category.is_none() && priority.is_none()) => Err(
                "set_network requires a non-nil uuid and at least one of category/priority".into(),
            ),
            _ => Ok(()),
        }
    }
}

/// Daemon → client replies.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum Response {
    Ok {
        #[serde(default)]
        message: String,
    },
    Status {
        status: Box<NetworkStatus>,
    },
    Networks {
        networks: Vec<ConnectionProfile>,
    },
    Usage {
        usage: serde_json::Value,
    },
    History {
        events: Vec<SwitchEvent>,
    },
    Config {
        config: Box<AppConfig>,
    },
    Doctor {
        report: DoctorReport,
    },
    Error {
        code: String,
        message: String,
    },
}

impl Response {
    pub fn ok(message: impl Into<String>) -> Self {
        Self::Ok {
            message: message.into(),
        }
    }

    pub fn err(code: impl Into<String>, message: impl Into<String>) -> Self {
        Self::Error {
            code: code.into(),
            message: message.into(),
        }
    }

    pub fn is_error(&self) -> bool {
        matches!(self, Self::Error { .. })
    }
}

/// Structured doctor / self-check output.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, Default)]
pub struct DoctorReport {
    pub daemon_reachable: bool,
    pub socket_path: String,
    pub lock_path: String,
    pub config_ok: bool,
    pub mode: String,
    pub issues: Vec<String>,
    pub notes: Vec<String>,
}

impl DoctorReport {
    pub fn healthy(&self) -> bool {
        self.issues.is_empty()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn request_roundtrip_and_reject_unknown() {
        let req = Request::Connect { uuid: Uuid::nil() };
        let json = serde_json::to_string(&req).unwrap();
        assert!(json.contains("connect"));
        let bad = r#"{"cmd":"connect","uuid":"00000000-0000-0000-0000-000000000000","extra":1}"#;
        assert!(serde_json::from_str::<Request>(bad).is_err());
    }

    #[test]
    fn validate_rejects_nil_connect() {
        let req = Request::Connect { uuid: Uuid::nil() };
        assert!(req.validate().is_err());
    }
}
