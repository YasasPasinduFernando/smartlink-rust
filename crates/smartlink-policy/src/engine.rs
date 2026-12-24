//! Intelligent switching with hysteresis, cooldown, fallback, and rollback.

use std::collections::HashMap;
use std::time::Instant;

use smartlink_core::{
    score_connection, ConnectionProfile, NetworkMeasurement, ReachabilityState, SwitchEvent,
    SwitchReason, SwitchingConfig,
};
use tracing::{debug, info};
use uuid::Uuid;

use crate::backend::NetworkBackend;
use crate::decision::{SwitchAction, SwitchDecision};

/// Prefer unlimited networks when performance is acceptable.
/// Use limited data as last-resort fallback; fail back when unlimited recovers.
pub struct SwitchingEngine {
    pub settings: SwitchingConfig,
    pub auto_enabled: bool,
    pub paused: bool,
    pub locked_connection_id: Option<Uuid>,
    /// When true, hard-limited budgets may still be used.
    pub emergency_override: bool,
    /// Bytes used this billing cycle, keyed by connection id (for hard-limit checks).
    pub usage_bytes: HashMap<Uuid, u64>,
    last_switch_at: Option<Instant>,
    events: Vec<SwitchEvent>,
    low_streak: HashMap<Uuid, u32>,
    recovery_streak: HashMap<Uuid, u32>,
}

impl SwitchingEngine {
    pub fn new(settings: SwitchingConfig) -> Self {
        Self {
            settings,
            auto_enabled: true,
            paused: false,
            locked_connection_id: None,
            emergency_override: false,
            usage_bytes: HashMap::new(),
            last_switch_at: None,
            events: Vec::new(),
            low_streak: HashMap::new(),
            recovery_streak: HashMap::new(),
        }
    }

    pub fn with_defaults() -> Self {
        Self::new(SwitchingConfig::default())
    }

    pub fn events(&self) -> &[SwitchEvent] {
        &self.events
    }

    pub fn pause(&mut self) {
        self.paused = true;
    }

    pub fn resume(&mut self) {
        self.paused = false;
    }

    pub fn lock(&mut self, connection_id: Option<Uuid>) {
        self.locked_connection_id = connection_id;
    }

    pub fn set_emergency_override(&mut self, active: bool) {
        self.emergency_override = active;
    }

    pub fn set_usage(&mut self, connection_id: Uuid, used_bytes: u64) {
        self.usage_bytes.insert(connection_id, used_bytes);
    }

    pub fn in_cooldown(&self, now: Instant) -> bool {
        match self.last_switch_at {
            Some(at) => now.duration_since(at).as_secs_f64() < self.settings.cooldown_seconds,
            None => false,
        }
    }

    /// Evaluate the best action given current profiles and measurements.
    pub fn evaluate(
        &mut self,
        profiles: &[ConnectionProfile],
        measurements: &HashMap<Uuid, NetworkMeasurement>,
        now: Instant,
    ) -> SwitchDecision {
        let usable: Vec<&ConnectionProfile> = profiles
            .iter()
            .filter(|p| p.is_usable() && !self.is_budget_blocked(p))
            .collect();
        let active = profiles.iter().find(|p| p.is_active);

        if !self.auto_enabled || self.paused {
            return SwitchDecision::pause("automatic switching paused");
        }

        if let Some(locked) = self.locked_connection_id {
            if active.map(|a| a.id) == Some(locked) {
                return SwitchDecision::stay("connection locked");
            }
            return SwitchDecision::switch(
                locked,
                SwitchReason::Manual,
                "enforce locked connection",
                HashMap::new(),
            );
        }

        let scores = self.compute_scores(&usable, measurements);

        // Connectivity loss → accelerated failover (no consecutive wait).
        if let Some(active) = active {
            if let Some(active_m) = measurements.get(&active.id) {
                if !matches!(
                    active_m.reachability,
                    ReachabilityState::Ok | ReachabilityState::Unknown
                ) {
                    if let Some(target) =
                        self.best_candidate(&usable, &scores, Some(&active.id), measurements)
                    {
                        return SwitchDecision::switch(
                            target.id,
                            SwitchReason::ConnectivityLoss,
                            "active connection unreachable",
                            scores,
                        );
                    }
                }
            }
        }

        let unlimited: Vec<&ConnectionProfile> =
            usable.iter().copied().filter(|p| !p.is_limited()).collect();
        let limited: Vec<&ConnectionProfile> =
            usable.iter().copied().filter(|p| p.is_limited()).collect();

        self.update_streaks(active, measurements);

        // If on limited, try failback to recovered unlimited.
        if let Some(active) = active {
            if active.is_limited() {
                if let Some(recovered) = self.recovered_unlimited(&unlimited, measurements, &scores)
                {
                    if !self.in_cooldown(now) {
                        return SwitchDecision::switch(
                            recovered.id,
                            SwitchReason::FailbackUnlimited,
                            "unlimited network recovered above threshold",
                            scores,
                        );
                    }
                }
                return SwitchDecision::stay(
                    "using limited fallback; waiting for unlimited recovery",
                )
                .with_scores(scores);
            }
        }

        // Prefer staying on acceptable unlimited.
        if let Some(active) = active {
            if !active.is_limited() {
                let active_m = measurements.get(&active.id);
                let streak = self.low_streak.get(&active.id).copied().unwrap_or(0);
                let poor_needed = self.settings.consecutive_poor;

                let acceptable = active_m.is_some_and(|m| {
                    !m.is_stale
                        && m.is_capacity_estimate
                        && m.reachability == ReachabilityState::Ok
                        && m.download_mbps
                            .is_some_and(|s| s >= self.settings.min_acceptable_mbps)
                });

                if acceptable || streak < poor_needed {
                    if let Some(better) = self.significantly_better_unlimited(
                        active,
                        &unlimited,
                        &scores,
                        measurements,
                    ) {
                        if !self.in_cooldown(now) {
                            return SwitchDecision::switch(
                                better.id,
                                SwitchReason::Priority,
                                "higher-priority unlimited network available",
                                scores,
                            );
                        }
                    }
                    return SwitchDecision::stay("active unlimited network acceptable")
                        .with_scores(scores);
                }

                // Low speed confirmed — try other unlimited first.
                if let Some(alt) =
                    self.best_unlimited_meeting_min(&unlimited, measurements, Some(&active.id))
                {
                    if !self.in_cooldown(now) {
                        return SwitchDecision::switch(
                            alt.id,
                            SwitchReason::LowSpeed,
                            "switching to another unlimited network",
                            scores,
                        );
                    }
                }

                // No unlimited meets minimum → limited fallback.
                if let Some(fallback) = self.best_candidate(&limited, &scores, None, measurements) {
                    if !self.in_cooldown(now) {
                        return SwitchDecision::switch(
                            fallback.id,
                            SwitchReason::FallbackLimited,
                            "no unlimited network meets minimum speed",
                            scores,
                        );
                    }
                }

                return SwitchDecision::stay(
                    "low speed detected but cooldown active or no better candidate",
                )
                .with_scores(scores);
            }
        }

        // No active connection — pick best unlimited then limited.
        let target = self
            .best_unlimited_meeting_min(&unlimited, measurements, None)
            .or_else(|| self.best_candidate(&limited, &scores, None, measurements));

        if let Some(target) = target {
            if !self.in_cooldown(now) {
                return SwitchDecision::switch(
                    target.id,
                    SwitchReason::Priority,
                    "selecting best available network",
                    scores,
                );
            }
        }

        SwitchDecision::stay("no usable networks").with_scores(scores)
    }

    /// Apply a switch decision via the network backend.
    pub fn apply_decision<B: NetworkBackend>(
        &mut self,
        backend: &mut B,
        decision: &SwitchDecision,
    ) -> smartlink_core::Result<Option<SwitchEvent>> {
        if decision.action != SwitchAction::Switch {
            return Ok(None);
        }
        let Some(target_id) = decision.target_id else {
            return Ok(None);
        };

        let active = backend.get_active()?;
        let from_id = active.as_ref().map(|a| a.id);
        let (success, rolled_back) = backend.switch_to(
            &target_id,
            self.settings.switch_timeout_seconds,
            from_id.as_ref(),
        )?;

        let dry_run = backend.mode().contains("dry-run");
        let mut event = SwitchEvent::new(
            from_id,
            Some(target_id),
            decision.reason.unwrap_or(SwitchReason::Priority),
            success,
        );
        event.rolled_back = rolled_back;
        event.detail = decision.detail.clone();
        event.dry_run = dry_run;

        if success {
            self.last_switch_at = Some(Instant::now());
            self.low_streak.clear();
            info!(
                target = %target_id,
                reason = ?decision.reason,
                "switch applied successfully"
            );
        } else {
            debug!(
                target = %target_id,
                rolled_back,
                "switch failed"
            );
        }

        self.events.push(event.clone());
        Ok(Some(event))
    }

    pub fn evaluate_and_apply<B: NetworkBackend>(
        &mut self,
        backend: &mut B,
        profiles: &[ConnectionProfile],
        measurements: &HashMap<Uuid, NetworkMeasurement>,
        now: Instant,
    ) -> smartlink_core::Result<(SwitchDecision, Option<SwitchEvent>)> {
        let decision = self.evaluate(profiles, measurements, now);
        let event = self.apply_decision(backend, &decision)?;
        Ok((decision, event))
    }

    /// Force the cooldown clock (tests / simulation).
    pub fn set_last_switch_at(&mut self, at: Instant) {
        self.last_switch_at = Some(at);
    }

    fn is_budget_blocked(&self, profile: &ConnectionProfile) -> bool {
        if !profile.is_limited() || !profile.hard_limit {
            return false;
        }
        if self.emergency_override {
            return false;
        }
        let Some(limit) = profile.monthly_data_limit_bytes else {
            return false;
        };
        let used = self.usage_bytes.get(&profile.id).copied().unwrap_or(0);
        used >= limit
    }

    fn compute_scores(
        &self,
        usable: &[&ConnectionProfile],
        measurements: &HashMap<Uuid, NetworkMeasurement>,
    ) -> HashMap<Uuid, f64> {
        let mut scores = HashMap::new();
        for p in usable {
            let score = match measurements.get(&p.id) {
                Some(m) => score_connection(
                    m,
                    self.settings.preferred_target_mbps,
                    self.settings.min_acceptable_mbps,
                    p.is_limited(),
                ),
                None => -5.0,
            };
            scores.insert(p.id, score);
        }
        scores
    }

    fn update_streaks(
        &mut self,
        active: Option<&ConnectionProfile>,
        measurements: &HashMap<Uuid, NetworkMeasurement>,
    ) {
        // Update low-streak for the active connection (switch-away gating).
        if let Some(active) = active {
            if let Some(m) = measurements.get(&active.id) {
                if m.is_capacity_estimate && !m.is_stale {
                    if let Some(speed) = m.download_mbps {
                        if speed < self.settings.min_acceptable_mbps {
                            *self.low_streak.entry(active.id).or_insert(0) += 1;
                        } else {
                            // At/above min (including hysteresis band) — clear poor streak.
                            self.low_streak.insert(active.id, 0);
                        }
                    }
                }
            }
        }

        // Track recovery streaks for failback (one increment per evaluate).
        for (id, m) in measurements {
            if m.is_stale || !m.is_capacity_estimate {
                continue;
            }
            let Some(speed) = m.download_mbps else {
                continue;
            };
            if m.reachability != ReachabilityState::Ok {
                self.recovery_streak.insert(*id, 0);
                continue;
            }
            if speed >= self.settings.recovery_threshold_mbps {
                *self.recovery_streak.entry(*id).or_insert(0) += 1;
            } else {
                self.recovery_streak.insert(*id, 0);
            }
        }
    }

    fn recovered_unlimited<'a>(
        &self,
        unlimited: &[&'a ConnectionProfile],
        measurements: &HashMap<Uuid, NetworkMeasurement>,
        scores: &HashMap<Uuid, f64>,
    ) -> Option<&'a ConnectionProfile> {
        let needed = self.settings.consecutive_healthy;

        let mut candidates: Vec<(f64, &ConnectionProfile)> = Vec::new();
        for p in unlimited {
            let Some(m) = measurements.get(&p.id) else {
                continue;
            };
            if m.is_stale || !m.is_capacity_estimate || m.download_mbps.is_none() {
                continue;
            }
            if m.reachability != ReachabilityState::Ok {
                continue;
            }
            let Some(speed) = m.download_mbps else {
                continue;
            };
            let streak = self.recovery_streak.get(&p.id).copied().unwrap_or(0);

            if speed >= self.settings.recovery_threshold_mbps && streak >= needed {
                candidates.push((scores.get(&p.id).copied().unwrap_or(0.0), *p));
            }
        }

        candidates.sort_by(|a, b| {
            b.0.partial_cmp(&a.0)
                .unwrap_or(std::cmp::Ordering::Equal)
                .then_with(|| a.1.priority.cmp(&b.1.priority))
                .then_with(|| a.1.name.cmp(&b.1.name))
        });
        candidates.into_iter().next().map(|(_, p)| p)
    }

    fn best_unlimited_meeting_min<'a>(
        &self,
        unlimited: &[&'a ConnectionProfile],
        measurements: &HashMap<Uuid, NetworkMeasurement>,
        exclude: Option<&Uuid>,
    ) -> Option<&'a ConnectionProfile> {
        let mut candidates: Vec<(f64, i32, &ConnectionProfile)> = Vec::new();
        for p in unlimited {
            if exclude == Some(&p.id) {
                continue;
            }
            let Some(m) = measurements.get(&p.id) else {
                continue;
            };
            if m.is_stale || m.download_mbps.is_none() {
                continue;
            }
            if m.reachability != ReachabilityState::Ok {
                continue;
            }
            let Some(speed) = m.download_mbps else {
                continue;
            };
            if speed >= self.settings.min_acceptable_mbps {
                let score = score_connection(
                    m,
                    self.settings.preferred_target_mbps,
                    self.settings.min_acceptable_mbps,
                    false,
                );
                candidates.push((score, p.priority, *p));
            }
        }
        candidates.sort_by(|a, b| {
            b.0.partial_cmp(&a.0)
                .unwrap_or(std::cmp::Ordering::Equal)
                .then_with(|| a.1.cmp(&b.1))
                .then_with(|| a.2.name.cmp(&b.2.name))
        });
        candidates.into_iter().next().map(|(_, _, p)| p)
    }

    fn significantly_better_unlimited<'a>(
        &self,
        active: &ConnectionProfile,
        unlimited: &[&'a ConnectionProfile],
        scores: &HashMap<Uuid, f64>,
        measurements: &HashMap<Uuid, NetworkMeasurement>,
    ) -> Option<&'a ConnectionProfile> {
        let active_score = scores.get(&active.id).copied().unwrap_or(0.0);
        let best = self.best_unlimited_meeting_min(unlimited, measurements, Some(&active.id))?;
        let best_score = scores.get(&best.id).copied().unwrap_or(0.0);

        if best.priority < active.priority && best_score >= active_score {
            return Some(best);
        }
        if best_score >= active_score + 15.0 {
            return Some(best);
        }
        None
    }

    fn best_candidate<'a>(
        &self,
        profiles: &[&'a ConnectionProfile],
        scores: &HashMap<Uuid, f64>,
        exclude: Option<&Uuid>,
        _measurements: &HashMap<Uuid, NetworkMeasurement>,
    ) -> Option<&'a ConnectionProfile> {
        let mut ranked: Vec<(f64, i32, &ConnectionProfile)> = profiles
            .iter()
            .copied()
            .filter(|p| exclude != Some(&p.id))
            .filter(|p| !self.is_budget_blocked(p))
            .map(|p| (scores.get(&p.id).copied().unwrap_or(-999.0), p.priority, p))
            .collect();
        if ranked.is_empty() {
            return None;
        }
        ranked.sort_by(|a, b| {
            b.0.partial_cmp(&a.0)
                .unwrap_or(std::cmp::Ordering::Equal)
                .then_with(|| a.1.cmp(&b.1))
                .then_with(|| a.2.name.cmp(&b.2.name))
        });
        ranked.into_iter().next().map(|(_, _, p)| p)
    }

    pub fn export_state(&self) -> EngineState {
        EngineState {
            auto_enabled: self.auto_enabled,
            paused: self.paused,
            locked_connection_id: self.locked_connection_id,
            event_count: self.events.len(),
            emergency_override: self.emergency_override,
        }
    }
}

/// Serializable snapshot of engine control flags.
#[derive(Debug, Clone)]
pub struct EngineState {
    pub auto_enabled: bool,
    pub paused: bool,
    pub locked_connection_id: Option<Uuid>,
    pub event_count: usize,
    pub emergency_override: bool,
}
