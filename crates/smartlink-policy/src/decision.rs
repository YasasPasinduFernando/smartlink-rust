//! Switch decision types.

use std::collections::HashMap;

use serde::{Deserialize, Serialize};
use smartlink_core::SwitchReason;
use uuid::Uuid;

/// High-level action recommended by the switching engine.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SwitchAction {
    Stay,
    Switch,
    Pause,
}

/// Outcome of a single policy evaluation.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct SwitchDecision {
    pub action: SwitchAction,
    pub target_id: Option<Uuid>,
    pub reason: Option<SwitchReason>,
    pub detail: String,
    pub scores: HashMap<Uuid, f64>,
}

impl SwitchDecision {
    pub fn stay(detail: impl Into<String>) -> Self {
        Self {
            action: SwitchAction::Stay,
            target_id: None,
            reason: None,
            detail: detail.into(),
            scores: HashMap::new(),
        }
    }

    pub fn pause(detail: impl Into<String>) -> Self {
        Self {
            action: SwitchAction::Pause,
            target_id: None,
            reason: None,
            detail: detail.into(),
            scores: HashMap::new(),
        }
    }

    pub fn switch(
        target_id: Uuid,
        reason: SwitchReason,
        detail: impl Into<String>,
        scores: HashMap<Uuid, f64>,
    ) -> Self {
        Self {
            action: SwitchAction::Switch,
            target_id: Some(target_id),
            reason: Some(reason),
            detail: detail.into(),
            scores,
        }
    }

    pub fn with_scores(mut self, scores: HashMap<Uuid, f64>) -> Self {
        self.scores = scores;
        self
    }
}
