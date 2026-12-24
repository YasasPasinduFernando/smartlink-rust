//! Connection quality scoring.

use tracing::trace;

use crate::models::{NetworkMeasurement, ReachabilityState};

/// Score a connection measurement. Higher is better.
///
/// Limited networks are penalized so unlimited links are preferred even when
/// the limited link is numerically faster.
pub fn score_connection(
    measurement: &NetworkMeasurement,
    preferred_mbps: f64,
    min_mbps: f64,
    limited: bool,
) -> f64 {
    if measurement.is_stale {
        return -1.0;
    }
    if measurement.reachability != ReachabilityState::Ok {
        return -10.0;
    }

    let speed = measurement.download_mbps.unwrap_or(0.0);
    let latency = measurement.latency_ms.unwrap_or(999.0);
    let loss = measurement.packet_loss_pct.unwrap_or(100.0);
    let signal = f64::from(measurement.signal_strength.unwrap_or(50));

    let preferred = preferred_mbps.max(0.001);
    let mut speed_score = (speed / preferred).min(1.5) * 50.0;
    if speed < min_mbps {
        speed_score *= 0.35;
    }

    let latency_score = (20.0 - (latency / 10.0)).max(0.0);
    let loss_score = (15.0 - loss).max(0.0);
    let signal_score = (signal / 100.0) * 15.0;

    let mut total = speed_score + latency_score + loss_score + signal_score;
    if limited {
        total *= 0.45;
    }

    let rounded = (total * 1000.0).round() / 1000.0;
    trace!(
        connection_id = %measurement.connection_id,
        limited,
        score = rounded,
        "scored connection"
    );
    rounded
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::models::ReachabilityState;
    use uuid::Uuid;

    fn measurement(
        download: Option<f64>,
        latency: Option<f64>,
        loss: Option<f64>,
        signal: Option<u8>,
        reachability: ReachabilityState,
        stale: bool,
    ) -> NetworkMeasurement {
        let mut m = NetworkMeasurement::new(Uuid::nil());
        m.download_mbps = download;
        m.latency_ms = latency;
        m.packet_loss_pct = loss;
        m.signal_strength = signal;
        m.reachability = reachability;
        m.is_stale = stale;
        m.is_capacity_estimate = true;
        m
    }

    #[test]
    fn unlimited_preferred_over_faster_limited() {
        let unlimited = measurement(
            Some(12.0),
            Some(30.0),
            Some(0.0),
            Some(70),
            ReachabilityState::Ok,
            false,
        );
        let limited = measurement(
            Some(150.0),
            Some(18.0),
            Some(0.0),
            Some(95),
            ReachabilityState::Ok,
            false,
        );
        let unlimited_score = score_connection(&unlimited, 20.0, 7.0, false);
        let limited_score = score_connection(&limited, 20.0, 7.0, true);
        assert!(
            unlimited_score > limited_score,
            "unlimited {unlimited_score} should beat limited {limited_score}"
        );
    }

    #[test]
    fn stale_and_unreachable_score_poorly() {
        let stale = measurement(Some(50.0), None, None, None, ReachabilityState::Ok, true);
        let down = measurement(
            Some(0.0),
            None,
            None,
            None,
            ReachabilityState::Timeout,
            false,
        );
        assert!(score_connection(&stale, 20.0, 7.0, false) < 0.0);
        assert!(score_connection(&down, 20.0, 7.0, false) < 0.0);
    }

    #[test]
    fn idle_traffic_not_treated_as_capacity() {
        let mut m = measurement(None, None, None, None, ReachabilityState::Ok, false);
        m.idle_rx_mbps = 40.0;
        m.is_capacity_estimate = false;
        m.notes = "idle is not capacity".into();
        let score = score_connection(&m, 20.0, 7.0, false);
        assert!(score >= 0.0);
        assert!(m.download_mbps.is_none());
    }
}
