//! Switching engine scenarios A–I (ported from Python unit tests).

use std::collections::{HashMap, HashSet};
use std::time::{Duration, Instant};

use smartlink_core::{
    ConnectionCategory, ConnectionProfile, DeviceType, NetworkMeasurement, ReachabilityState,
    SwitchReason, SwitchingConfig,
};
use smartlink_policy::{NetworkBackend, SwitchAction, SwitchingEngine};
use uuid::Uuid;

fn id(name: &str) -> Uuid {
    Uuid::new_v5(&Uuid::NAMESPACE_DNS, name.as_bytes())
}

fn primary() -> Uuid {
    id("primary-unlimited")
}
fn secondary() -> Uuid {
    id("secondary-unlimited")
}
fn limited() -> Uuid {
    id("limited-5g")
}

#[derive(Clone)]
struct SimNet {
    profile: ConnectionProfile,
    download_mbps: f64,
    upload_mbps: f64,
    latency_ms: f64,
    packet_loss_pct: f64,
    signal_strength: u8,
    online: bool,
}

struct MockBackend {
    networks: HashMap<Uuid, SimNet>,
    active_id: Option<Uuid>,
    fail_ids: HashSet<Uuid>,
}

impl MockBackend {
    fn demo() -> Self {
        let mut backend = Self {
            networks: HashMap::new(),
            active_id: None,
            fail_ids: HashSet::new(),
        };
        backend.add(
            ConnectionProfile {
                id: primary(),
                name: "Primary Unlimited".into(),
                ssid: Some("Primary Unlimited".into()),
                device_type: DeviceType::Wifi,
                interface: Some("wlan0".into()),
                category: ConnectionCategory::Unlimited,
                priority: 10,
                auto_switch_enabled: true,
                is_active: false,
                is_saved: true,
                signal_strength: Some(75),
                monthly_data_limit_bytes: None,
                hard_limit: false,
            },
            18.0,
            8.0,
            28.0,
            75,
        );
        backend.add(
            ConnectionProfile {
                id: secondary(),
                name: "Secondary Unlimited Wi-Fi".into(),
                ssid: Some("Secondary Unlimited".into()),
                device_type: DeviceType::Wifi,
                interface: Some("wlan0".into()),
                category: ConnectionCategory::Unlimited,
                priority: 20,
                auto_switch_enabled: true,
                is_active: false,
                is_saved: true,
                signal_strength: Some(60),
                monthly_data_limit_bytes: None,
                hard_limit: false,
            },
            12.0,
            5.0,
            35.0,
            60,
        );
        backend.add(
            ConnectionProfile {
                id: limited(),
                name: "Limited 5G".into(),
                ssid: Some("Limited 5G".into()),
                device_type: DeviceType::UsbTether,
                interface: Some("usb0".into()),
                category: ConnectionCategory::Limited,
                priority: 90,
                auto_switch_enabled: true,
                is_active: false,
                is_saved: true,
                signal_strength: Some(95),
                monthly_data_limit_bytes: Some(20 * 1024 * 1024 * 1024),
                hard_limit: false,
            },
            150.0,
            40.0,
            18.0,
            95,
        );
        backend.connect_ok(primary());
        backend
    }

    fn add(
        &mut self,
        profile: ConnectionProfile,
        download_mbps: f64,
        upload_mbps: f64,
        latency_ms: f64,
        signal_strength: u8,
    ) {
        self.networks.insert(
            profile.id,
            SimNet {
                profile,
                download_mbps,
                upload_mbps,
                latency_ms,
                packet_loss_pct: 0.0,
                signal_strength,
                online: true,
            },
        );
    }

    fn connect_ok(&mut self, connection_id: Uuid) {
        self.active_id = Some(connection_id);
    }

    fn set_speed(&mut self, connection_id: Uuid, download_mbps: f64) {
        if let Some(net) = self.networks.get_mut(&connection_id) {
            net.download_mbps = download_mbps;
        }
    }

    fn set_online(&mut self, connection_id: Uuid, online: bool) {
        if let Some(net) = self.networks.get_mut(&connection_id) {
            net.online = online;
        }
    }

    fn force_switch_failure(&mut self, connection_id: Uuid, fail: bool) {
        if fail {
            self.fail_ids.insert(connection_id);
        } else {
            self.fail_ids.remove(&connection_id);
        }
    }

    fn measure(&self, connection_id: Uuid) -> NetworkMeasurement {
        let Some(net) = self.networks.get(&connection_id) else {
            let mut m = NetworkMeasurement::new(connection_id);
            m.reachability = ReachabilityState::NoRoute;
            return m;
        };
        if !net.online {
            let mut m = NetworkMeasurement::new(connection_id);
            m.interface = net.profile.interface.clone();
            m.download_mbps = Some(0.0);
            m.upload_mbps = Some(0.0);
            m.packet_loss_pct = Some(100.0);
            m.signal_strength = Some(net.signal_strength);
            m.reachability = ReachabilityState::Timeout;
            m.is_capacity_estimate = true;
            return m;
        }
        let mut m = NetworkMeasurement::new(connection_id);
        m.interface = net.profile.interface.clone();
        m.download_mbps = Some(net.download_mbps);
        m.upload_mbps = Some(net.upload_mbps);
        m.latency_ms = Some(net.latency_ms);
        m.packet_loss_pct = Some(net.packet_loss_pct);
        m.signal_strength = Some(net.signal_strength);
        m.reachability = ReachabilityState::Ok;
        m.is_capacity_estimate = true;
        m.bytes_consumed_by_test = 50_000;
        m
    }

    fn measure_all(&self) -> HashMap<Uuid, NetworkMeasurement> {
        self.networks
            .keys()
            .map(|cid| (*cid, self.measure(*cid)))
            .collect()
    }

    fn profiles(&self) -> Vec<ConnectionProfile> {
        self.networks
            .values()
            .map(|net| {
                let mut p = net.profile.clone();
                p.is_active = Some(net.profile.id) == self.active_id;
                p.signal_strength = Some(net.signal_strength);
                p.interface = net.profile.interface.clone();
                p
            })
            .collect()
    }
}

impl NetworkBackend for MockBackend {
    fn list_connections(&self) -> smartlink_core::Result<Vec<ConnectionProfile>> {
        Ok(self.profiles())
    }

    fn get_active(&self) -> smartlink_core::Result<Option<ConnectionProfile>> {
        Ok(self
            .active_id
            .and_then(|id| self.networks.get(&id))
            .map(|net| {
                let mut p = net.profile.clone();
                p.is_active = true;
                p.signal_strength = Some(net.signal_strength);
                p.interface = net.profile.interface.clone();
                p
            }))
    }

    fn switch_to(
        &mut self,
        id: &Uuid,
        _timeout_seconds: f64,
        rollback_to: Option<&Uuid>,
    ) -> smartlink_core::Result<(bool, bool)> {
        if !self.networks.contains_key(id) {
            return Ok((false, false));
        }
        if self.fail_ids.contains(id) {
            if let Some(prev) = rollback_to {
                if self.networks.contains_key(prev) && !self.fail_ids.contains(prev) {
                    self.active_id = Some(*prev);
                    return Ok((false, true));
                }
            }
            return Ok((false, false));
        }
        self.active_id = Some(*id);
        Ok((true, false))
    }

    fn mode(&self) -> &str {
        "simulation"
    }
}

fn test_engine() -> SwitchingEngine {
    let settings = SwitchingConfig {
        cooldown_seconds: 0.0,
        ..Default::default()
    };
    SwitchingEngine::new(settings)
}

#[test]
fn prefer_unlimited_when_acceptable() {
    let sim = MockBackend::demo();
    let mut engine = test_engine();
    let decision = engine.evaluate(&sim.profiles(), &sim.measure_all(), Instant::now());
    assert_eq!(decision.action, SwitchAction::Stay);
    assert!(decision.detail.contains("acceptable"));
}

#[test]
fn low_speed_switches_to_other_unlimited() {
    let mut sim = MockBackend::demo();
    sim.set_speed(primary(), 4.0);
    let mut engine = test_engine();
    let profiles = sim.profiles();
    let mut decision = engine.evaluate(&profiles, &sim.measure_all(), Instant::now());
    for _ in 0..3 {
        decision = engine.evaluate(&profiles, &sim.measure_all(), Instant::now());
    }
    assert_eq!(decision.action, SwitchAction::Switch);
    assert_eq!(decision.target_id, Some(secondary()));
    assert_eq!(decision.reason, Some(SwitchReason::LowSpeed));
}

#[test]
fn fallback_to_limited_5g() {
    let mut sim = MockBackend::demo();
    sim.set_speed(primary(), 3.0);
    sim.set_speed(secondary(), 2.0);
    let mut engine = test_engine();
    let profiles = sim.profiles();
    let mut decision = engine.evaluate(&profiles, &sim.measure_all(), Instant::now());
    for _ in 0..4 {
        decision = engine.evaluate(&profiles, &sim.measure_all(), Instant::now());
    }
    assert_eq!(decision.action, SwitchAction::Switch);
    assert_eq!(decision.target_id, Some(limited()));
    assert_eq!(decision.reason, Some(SwitchReason::FallbackLimited));
}

#[test]
fn failback_to_unlimited_when_recovered() {
    let mut sim = MockBackend::demo();
    sim.connect_ok(limited());
    sim.set_speed(primary(), 15.0);
    let mut engine = test_engine();
    let profiles = sim.profiles();
    let mut decision = engine.evaluate(&profiles, &sim.measure_all(), Instant::now());
    for _ in 0..5 {
        decision = engine.evaluate(&profiles, &sim.measure_all(), Instant::now());
    }
    assert_eq!(decision.action, SwitchAction::Switch);
    assert_eq!(decision.target_id, Some(primary()));
    assert_eq!(decision.reason, Some(SwitchReason::FailbackUnlimited));
}

#[test]
fn connectivity_loss_accelerated_failover() {
    let mut sim = MockBackend::demo();
    sim.set_online(primary(), false);
    let mut engine = test_engine();
    let decision = engine.evaluate(&sim.profiles(), &sim.measure_all(), Instant::now());
    assert_eq!(decision.action, SwitchAction::Switch);
    assert_eq!(decision.reason, Some(SwitchReason::ConnectivityLoss));
    assert!(decision.target_id == Some(secondary()) || decision.target_id == Some(limited()));
}

#[test]
fn cooldown_prevents_thrashing() {
    let mut sim = MockBackend::demo();
    let mut engine = test_engine();
    engine.settings.cooldown_seconds = 60.0;
    engine.set_last_switch_at(Instant::now());
    sim.set_speed(primary(), 3.0);
    sim.set_speed(secondary(), 2.0);
    let profiles = sim.profiles();
    let mut decision = engine.evaluate(&profiles, &sim.measure_all(), Instant::now());
    for _ in 0..4 {
        decision = engine.evaluate(&profiles, &sim.measure_all(), Instant::now());
    }
    assert!(
        decision.action == SwitchAction::Stay || decision.target_id.is_none(),
        "cooldown should block switch, got {decision:?}"
    );
}

#[test]
fn hysteresis_band_avoids_flip_flop() {
    let mut sim = MockBackend::demo();
    sim.set_speed(primary(), 8.5);
    let mut engine = test_engine();
    let profiles = sim.profiles();
    let mut decision = engine.evaluate(&profiles, &sim.measure_all(), Instant::now());
    for _ in 0..3 {
        decision = engine.evaluate(&profiles, &sim.measure_all(), Instant::now());
    }
    assert_eq!(decision.action, SwitchAction::Stay);
}

#[test]
fn pause_and_lock() {
    let sim = MockBackend::demo();
    let mut engine = test_engine();
    engine.pause();
    let d = engine.evaluate(&sim.profiles(), &sim.measure_all(), Instant::now());
    assert_eq!(d.action, SwitchAction::Pause);
    engine.resume();
    engine.lock(Some(limited()));
    let d = engine.evaluate(&sim.profiles(), &sim.measure_all(), Instant::now());
    assert_eq!(d.action, SwitchAction::Switch);
    assert_eq!(d.target_id, Some(limited()));
    assert_eq!(d.reason, Some(SwitchReason::Manual));
}

#[test]
fn failed_switch_rollback() {
    let mut sim = MockBackend::demo();
    sim.force_switch_failure(secondary(), true);
    sim.set_speed(primary(), 2.0);
    let mut engine = test_engine();
    let profiles = sim.profiles();
    let mut decision = engine.evaluate(&profiles, &sim.measure_all(), Instant::now());
    for _ in 0..4 {
        decision = engine.evaluate(&profiles, &sim.measure_all(), Instant::now());
    }
    assert_eq!(decision.action, SwitchAction::Switch);
    assert_eq!(decision.target_id, Some(secondary()));
    let event = engine
        .apply_decision(&mut sim, &decision)
        .expect("apply")
        .expect("event");
    assert!(!event.success);
    assert!(event.rolled_back);
    assert_eq!(
        sim.get_active().expect("active").expect("some").id,
        primary()
    );
}

#[test]
fn stale_measurement_does_not_keep_unlimited_acceptable() {
    let sim = MockBackend::demo();
    let mut engine = test_engine();
    let profiles = sim.profiles();
    let mut measurements = sim.measure_all();
    // Stale high speed on primary must not keep it locked as "acceptable".
    if let Some(m) = measurements.get_mut(&primary()) {
        m.download_mbps = Some(25.0);
        m.is_capacity_estimate = true;
        m.reachability = ReachabilityState::Ok;
        m.is_stale = true;
    }
    if let Some(m) = measurements.get_mut(&secondary()) {
        m.download_mbps = Some(15.0);
        m.is_capacity_estimate = true;
        m.reachability = ReachabilityState::Ok;
        m.is_stale = false;
    }

    let decision = engine.evaluate(&profiles, &measurements, Instant::now());
    assert_eq!(decision.action, SwitchAction::Switch);
    assert_eq!(decision.target_id, Some(secondary()));
}

#[test]
fn apply_successful_switch() {
    let mut sim = MockBackend::demo();
    sim.set_speed(primary(), 2.0);
    let mut engine = test_engine();
    let profiles = sim.profiles();
    let mut decision = engine.evaluate(&profiles, &sim.measure_all(), Instant::now());
    for _ in 0..4 {
        decision = engine.evaluate(&profiles, &sim.measure_all(), Instant::now());
    }
    let event = engine
        .apply_decision(&mut sim, &decision)
        .expect("apply")
        .expect("event");
    assert!(event.success);
    assert_eq!(
        sim.get_active().expect("active").expect("some").id,
        decision.target_id.expect("target")
    );
}

#[test]
fn hard_limit_blocks_limited_unless_override() {
    let mut sim = MockBackend::demo();
    sim.set_speed(primary(), 2.0);
    sim.set_speed(secondary(), 2.0);
    if let Some(net) = sim.networks.get_mut(&limited()) {
        net.profile.hard_limit = true;
        net.profile.monthly_data_limit_bytes = Some(1_000_000);
    }
    let mut engine = test_engine();
    engine.set_usage(limited(), 1_000_000);
    let profiles = sim.profiles();
    let mut decision = engine.evaluate(&profiles, &sim.measure_all(), Instant::now());
    for _ in 0..4 {
        decision = engine.evaluate(&profiles, &sim.measure_all(), Instant::now());
    }
    // Limited is budget-blocked; should stay (no usable better candidate).
    assert!(
        decision.target_id != Some(limited()),
        "hard limit should block limited fallback"
    );

    engine.set_emergency_override(true);
    for _ in 0..4 {
        decision = engine.evaluate(&profiles, &sim.measure_all(), Instant::now());
    }
    assert_eq!(decision.action, SwitchAction::Switch);
    assert_eq!(decision.target_id, Some(limited()));
    assert_eq!(decision.reason, Some(SwitchReason::FallbackLimited));
}

#[test]
fn cooldown_expires_after_duration() {
    let mut sim = MockBackend::demo();
    let mut engine = test_engine();
    engine.settings.cooldown_seconds = 0.05;
    engine.set_last_switch_at(Instant::now());
    assert!(engine.in_cooldown(Instant::now()));
    std::thread::sleep(Duration::from_millis(80));
    assert!(!engine.in_cooldown(Instant::now()));

    sim.set_speed(primary(), 3.0);
    sim.set_speed(secondary(), 2.0);
    let profiles = sim.profiles();
    let mut decision = engine.evaluate(&profiles, &sim.measure_all(), Instant::now());
    for _ in 0..4 {
        decision = engine.evaluate(&profiles, &sim.measure_all(), Instant::now());
    }
    assert_eq!(decision.action, SwitchAction::Switch);
    assert_eq!(decision.target_id, Some(limited()));
}
