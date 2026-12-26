//! Quality monitoring: history, idle≠capacity, stale marking, consecutive helpers.

use std::collections::{HashMap, VecDeque};
use std::time::Duration;

use chrono::{DateTime, Utc};
use smartlink_core::{MonitoringConfig, NetworkMeasurement, ReachabilityState};
use uuid::Uuid;

use crate::probe::{MockProbe, ReachabilityProbe};

const HISTORY_CAP: usize = 64;

/// Tracks measurement history per connection and runs lightweight probes.
pub struct QualityMonitor<P: ReachabilityProbe = MockProbe> {
    pub settings: MonitoringConfig,
    probe: P,
    history: HashMap<Uuid, VecDeque<NetworkMeasurement>>,
    bytes_used_by_tests: u64,
    /// Last capacity-sample timestamps for limited-link probe minimization.
    last_limited_probe: HashMap<Uuid, DateTime<Utc>>,
}

impl QualityMonitor<MockProbe> {
    pub fn new(settings: MonitoringConfig) -> Self {
        Self::with_probe(settings, MockProbe::default())
    }
}

impl<P: ReachabilityProbe> QualityMonitor<P> {
    pub fn with_probe(settings: MonitoringConfig, probe: P) -> Self {
        Self {
            settings,
            probe,
            history: HashMap::new(),
            bytes_used_by_tests: 0,
            last_limited_probe: HashMap::new(),
        }
    }

    pub fn test_bytes_consumed(&self) -> u64 {
        self.bytes_used_by_tests
    }

    pub fn history(&self, connection_id: &Uuid) -> Vec<NetworkMeasurement> {
        self.history
            .get(connection_id)
            .map(|d| d.iter().cloned().collect())
            .unwrap_or_default()
    }

    pub fn latest(&self, connection_id: &Uuid) -> Option<NetworkMeasurement> {
        self.history
            .get(connection_id)
            .and_then(|d| d.back().cloned())
    }

    pub fn record(&mut self, mut measurement: NetworkMeasurement) -> NetworkMeasurement {
        self.record_at(Utc::now(), &mut measurement);
        measurement
    }

    pub fn record_at(&mut self, now: DateTime<Utc>, measurement: &mut NetworkMeasurement) {
        measurement.mark_stale_if_old(self.settings.measurement_stale_after_seconds, now);
        self.bytes_used_by_tests = self
            .bytes_used_by_tests
            .saturating_add(measurement.bytes_consumed_by_test);
        let deque = self
            .history
            .entry(measurement.connection_id)
            .or_insert_with(|| VecDeque::with_capacity(HISTORY_CAP));
        if deque.len() >= HISTORY_CAP {
            deque.pop_front();
        }
        deque.push_back(measurement.clone());
    }

    /// Lightweight reachability probe — never treats idle rates as capacity.
    pub fn probe_reachability(
        &mut self,
        connection_id: Uuid,
        interface: Option<String>,
        host: &str,
        port: u16,
        timeout: Duration,
    ) -> NetworkMeasurement {
        let (state, latency) = self
            .probe
            .probe_on_interface_sync(host, port, interface.as_deref(), timeout)
            .unwrap_or((ReachabilityState::Unknown, None));
        let mut m = NetworkMeasurement::new(connection_id);
        m.interface = interface;
        m.latency_ms = latency;
        m.reachability = state;
        m.is_capacity_estimate = false;
        m.bytes_consumed_by_test = 0;
        m.download_mbps = None;
        m.upload_mbps = None;
        m.notes = "reachability probe (idle traffic is not capacity)".into();
        self.record(m)
    }

    /// Adaptive capacity sample. On limited links, minimizes probes.
    pub fn sample_capacity(
        &mut self,
        connection_id: Uuid,
        interface: Option<String>,
        limited: bool,
        capacity: Option<(f64, f64)>,
    ) -> NetworkMeasurement {
        if limited && self.settings.minimize_tests_on_limited {
            let now = Utc::now();
            let min_gap = chrono::Duration::seconds(
                self.settings.capacity_sample_interval_seconds.max(1.0) as i64,
            );
            if let Some(last) = self.last_limited_probe.get(&connection_id) {
                if now - *last < min_gap {
                    let mut m = self.probe_reachability(
                        connection_id,
                        interface,
                        "1.1.1.1",
                        443,
                        Duration::from_secs(2),
                    );
                    m.notes = "capacity sample skipped on limited link".into();
                    return m;
                }
            }
            self.last_limited_probe.insert(connection_id, now);
        }

        if let Some((down, up)) = capacity {
            let mut m = NetworkMeasurement::new(connection_id);
            m.interface = interface;
            m.download_mbps = Some(down);
            m.upload_mbps = Some(up);
            m.reachability = ReachabilityState::Ok;
            m.is_capacity_estimate = true;
            m.bytes_consumed_by_test = 50_000.min(self.settings.capacity_sample_max_bytes);
            m.notes = "capacity estimate".into();
            return self.record(m);
        }

        // Without an active sampler backend, leave download_mbps unset rather than
        // inventing capacity from idle counters (idle ≠ capacity, including 0 Mbps).
        let mut reach = self.probe_reachability(
            connection_id,
            interface,
            "1.1.1.1",
            443,
            Duration::from_secs(2),
        );
        reach.notes =
            "Live capacity sampling uses lightweight probes; idle traffic is not treated as speed."
                .into();
        reach
    }

    /// Annotate a measurement with idle rates without promoting them to capacity.
    pub fn annotate_idle_rates(
        measurement: &mut NetworkMeasurement,
        idle_rx_mbps: f64,
        idle_tx_mbps: f64,
    ) {
        measurement.idle_rx_mbps = idle_rx_mbps;
        measurement.idle_tx_mbps = idle_tx_mbps;
        // Explicitly do not set download_mbps from idle rates.
        if !measurement.is_capacity_estimate {
            measurement.download_mbps = None;
            measurement.upload_mbps = None;
        }
    }

    pub fn consecutive_below(
        &self,
        connection_id: &Uuid,
        threshold_mbps: f64,
        count: usize,
    ) -> bool {
        let hist: Vec<_> = self
            .history(connection_id)
            .into_iter()
            .filter(|m| m.is_capacity_estimate && m.download_mbps.is_some() && !m.is_stale)
            .collect();
        if hist.len() < count {
            return false;
        }
        hist[hist.len() - count..]
            .iter()
            .all(|m| m.download_mbps.unwrap_or(0.0) < threshold_mbps)
    }

    pub fn consecutive_above(
        &self,
        connection_id: &Uuid,
        threshold_mbps: f64,
        count: usize,
    ) -> bool {
        let hist: Vec<_> = self
            .history(connection_id)
            .into_iter()
            .filter(|m| m.is_capacity_estimate && m.download_mbps.is_some() && !m.is_stale)
            .collect();
        if hist.len() < count {
            return false;
        }
        hist[hist.len() - count..]
            .iter()
            .all(|m| m.download_mbps.unwrap_or(0.0) >= threshold_mbps)
    }

    /// Refresh stale flags on stored history.
    pub fn refresh_stale(&mut self, now: DateTime<Utc>) {
        let max_age = self.settings.measurement_stale_after_seconds;
        for deque in self.history.values_mut() {
            for m in deque.iter_mut() {
                m.mark_stale_if_old(max_age, now);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use chrono::Duration as ChronoDuration;

    #[test]
    fn idle_zero_is_not_slow_capacity() {
        let mut mon = QualityMonitor::new(MonitoringConfig::default());
        let id = Uuid::new_v4();
        let mut m = NetworkMeasurement::new(id);
        m.idle_rx_mbps = 0.0;
        m.idle_tx_mbps = 0.0;
        m.is_capacity_estimate = false;
        m.reachability = ReachabilityState::Ok;
        QualityMonitor::<MockProbe>::annotate_idle_rates(&mut m, 0.0, 0.0);
        mon.record(m.clone());
        assert!(m.download_mbps.is_none());
        assert!(!m.is_capacity_estimate);
        // consecutive_below must ignore non-capacity / missing download
        assert!(!mon.consecutive_below(&id, 7.0, 1));
    }

    #[test]
    fn stale_marking_after_age() {
        let settings = MonitoringConfig {
            measurement_stale_after_seconds: 30.0,
            ..Default::default()
        };
        let mut mon = QualityMonitor::new(settings);
        let id = Uuid::new_v4();
        let mut m = NetworkMeasurement::new(id);
        m.download_mbps = Some(20.0);
        m.is_capacity_estimate = true;
        m.reachability = ReachabilityState::Ok;
        m.timestamp = Utc::now() - ChronoDuration::seconds(60);
        mon.record_at(Utc::now(), &mut m);
        assert!(m.is_stale);
        let latest = mon.latest(&id).unwrap();
        assert!(latest.is_stale);
    }

    #[test]
    fn consecutive_helpers() {
        let mut mon = QualityMonitor::new(MonitoringConfig::default());
        let id = Uuid::new_v4();
        for speed in [5.0, 4.0, 3.0] {
            let mut m = NetworkMeasurement::new(id);
            m.download_mbps = Some(speed);
            m.is_capacity_estimate = true;
            m.reachability = ReachabilityState::Ok;
            mon.record(m);
        }
        assert!(mon.consecutive_below(&id, 7.0, 3));
        assert!(!mon.consecutive_above(&id, 7.0, 3));

        for speed in [12.0, 15.0, 18.0] {
            let mut m = NetworkMeasurement::new(id);
            m.download_mbps = Some(speed);
            m.is_capacity_estimate = true;
            m.reachability = ReachabilityState::Ok;
            mon.record(m);
        }
        assert!(mon.consecutive_above(&id, 10.0, 3));
    }

    #[test]
    fn limited_minimizes_capacity_probes() {
        let settings = MonitoringConfig {
            minimize_tests_on_limited: true,
            capacity_sample_interval_seconds: 120.0,
            ..Default::default()
        };
        let mut mon = QualityMonitor::new(settings);
        let id = Uuid::new_v4();
        let first = mon.sample_capacity(id, None, true, Some((150.0, 40.0)));
        assert!(first.is_capacity_estimate);
        let second = mon.sample_capacity(id, None, true, Some((150.0, 40.0)));
        assert!(!second.is_capacity_estimate);
        assert!(second.notes.contains("skipped"));
    }
}
