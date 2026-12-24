//! Simulated multi-network environment with dynamic speeds and budgets.

use std::collections::{HashMap, HashSet};
use std::sync::{Arc, Mutex};

use smartlink_core::{
    AdapterInfo, ConnectionCategory, ConnectionProfile, DeviceType, NetworkMeasurement,
    ReachabilityState,
};
use uuid::Uuid;

use crate::error::{NetworkError, Result};
use crate::ids::{connection_id, keys};
use crate::service::NetworkService;

#[derive(Debug, Clone)]
pub struct SimulatedNetwork {
    pub key: String,
    pub profile: ConnectionProfile,
    pub download_mbps: f64,
    pub upload_mbps: f64,
    pub latency_ms: f64,
    pub packet_loss_pct: f64,
    pub jitter_ms: f64,
    pub signal_strength: u8,
    pub online: bool,
    pub interface: String,
    /// Bytes consumed within the current simulated billing window.
    pub consumed_bytes: u64,
}

#[derive(Debug, Default)]
struct SimState {
    networks: HashMap<String, SimulatedNetwork>,
    active_key: Option<String>,
    adapters: Vec<AdapterInfo>,
    switch_fail_keys: HashSet<String>,
    switching: bool,
}

/// Thread-safe simulation backend implementing [`NetworkService`].
#[derive(Clone, Default)]
pub struct SimulationBackend {
    state: Arc<Mutex<SimState>>,
}

impl SimulationBackend {
    pub fn new() -> Self {
        Self::default()
    }

    /// Standard three-network demo used by tests and docs.
    pub fn demo() -> Self {
        let backend = Self::new();
        backend.add_network(SimulatedNetwork {
            key: keys::PRIMARY_UNLIMITED.into(),
            profile: {
                let mut p = ConnectionProfile::new(
                    connection_id(keys::PRIMARY_UNLIMITED),
                    "Primary Unlimited",
                );
                p.ssid = Some("Primary Unlimited".into());
                p.category = ConnectionCategory::Unlimited;
                p.priority = 10;
                p.device_type = DeviceType::Wifi;
                p.interface = Some("wlan0".into());
                p.signal_strength = Some(75);
                p
            },
            download_mbps: 18.59,
            upload_mbps: 8.0,
            latency_ms: 28.0,
            packet_loss_pct: 0.0,
            jitter_ms: 2.0,
            signal_strength: 75,
            online: true,
            interface: "wlan0".into(),
            consumed_bytes: 0,
        });
        backend.add_network(SimulatedNetwork {
            key: keys::SECONDARY_UNLIMITED.into(),
            profile: {
                let mut p = ConnectionProfile::new(
                    connection_id(keys::SECONDARY_UNLIMITED),
                    "Secondary Unlimited Wi-Fi",
                );
                p.ssid = Some("Secondary Unlimited".into());
                p.category = ConnectionCategory::Unlimited;
                p.priority = 20;
                p.device_type = DeviceType::Wifi;
                p.interface = Some("wlan0".into());
                p.signal_strength = Some(60);
                p
            },
            download_mbps: 12.0,
            upload_mbps: 5.0,
            latency_ms: 35.0,
            packet_loss_pct: 0.0,
            jitter_ms: 3.0,
            signal_strength: 60,
            online: true,
            interface: "wlan0".into(),
            consumed_bytes: 0,
        });
        backend.add_network(SimulatedNetwork {
            key: keys::LIMITED_5G.into(),
            profile: {
                let mut p = ConnectionProfile::new(connection_id(keys::LIMITED_5G), "Limited 5G");
                p.ssid = Some("Limited 5G".into());
                p.category = ConnectionCategory::Limited;
                p.priority = 90;
                p.device_type = DeviceType::UsbTether;
                p.interface = Some("usb0".into());
                p.signal_strength = Some(95);
                p.monthly_data_limit_bytes = Some(20 * 1024 * 1024 * 1024);
                p.hard_limit = false;
                p
            },
            download_mbps: 150.0,
            upload_mbps: 40.0,
            latency_ms: 18.0,
            packet_loss_pct: 0.0,
            jitter_ms: 1.5,
            signal_strength: 95,
            online: true,
            interface: "usb0".into(),
            consumed_bytes: 0,
        });
        backend.set_adapters(vec![
            AdapterInfo {
                name: "wlan0".into(),
                device_type: DeviceType::Wifi,
                mac_address: None,
                driver: Some("sim_iwlwifi".into()),
                is_up: true,
                supports_wifi: true,
                is_usb: false,
                vendor: None,
                product: None,
            },
            AdapterInfo {
                name: "usb0".into(),
                device_type: DeviceType::UsbTether,
                mac_address: None,
                driver: Some("rndis_host".into()),
                is_up: true,
                supports_wifi: false,
                is_usb: true,
                vendor: None,
                product: None,
            },
        ]);
        let _ = backend.connect_key(keys::PRIMARY_UNLIMITED);
        backend
    }

    pub fn add_network(&self, network: SimulatedNetwork) {
        let mut state = self.state.lock().expect("simulation lock");
        state.networks.insert(network.key.clone(), network);
    }

    pub fn set_adapters(&self, adapters: Vec<AdapterInfo>) {
        let mut state = self.state.lock().expect("simulation lock");
        state.adapters = adapters;
    }

    /// Update category and/or priority for a simulated profile.
    pub fn update_meta(
        &self,
        id: Uuid,
        category: Option<ConnectionCategory>,
        priority: Option<i32>,
    ) {
        let mut state = self.state.lock().expect("simulation lock");
        for net in state.networks.values_mut() {
            if net.profile.id == id {
                if let Some(c) = category {
                    net.profile.category = c;
                }
                if let Some(p) = priority {
                    net.profile.priority = p;
                }
                break;
            }
        }
    }

    fn key_for_uuid(state: &SimState, id: &Uuid) -> Option<String> {
        state
            .networks
            .iter()
            .find(|(_, n)| n.profile.id == *id)
            .map(|(k, _)| k.clone())
    }

    pub fn set_speed(&self, key: &str, download_mbps: f64, upload_mbps: Option<f64>) -> Result<()> {
        let mut state = self.state.lock().expect("simulation lock");
        let net = state
            .networks
            .get_mut(key)
            .ok_or_else(|| NetworkError::NotFound(key.into()))?;
        net.download_mbps = download_mbps;
        if let Some(up) = upload_mbps {
            net.upload_mbps = up;
        }
        Ok(())
    }

    pub fn set_online(&self, key: &str, online: bool) -> Result<()> {
        let mut state = self.state.lock().expect("simulation lock");
        let net = state
            .networks
            .get_mut(key)
            .ok_or_else(|| NetworkError::NotFound(key.into()))?;
        net.online = online;
        Ok(())
    }

    pub fn set_latency(&self, key: &str, latency_ms: f64) -> Result<()> {
        let mut state = self.state.lock().expect("simulation lock");
        let net = state
            .networks
            .get_mut(key)
            .ok_or_else(|| NetworkError::NotFound(key.into()))?;
        net.latency_ms = latency_ms;
        Ok(())
    }

    pub fn set_packet_loss(&self, key: &str, packet_loss_pct: f64) -> Result<()> {
        let mut state = self.state.lock().expect("simulation lock");
        let net = state
            .networks
            .get_mut(key)
            .ok_or_else(|| NetworkError::NotFound(key.into()))?;
        net.packet_loss_pct = packet_loss_pct;
        Ok(())
    }

    pub fn force_switch_failure(&self, key: &str, fail: bool) -> Result<()> {
        let mut state = self.state.lock().expect("simulation lock");
        if !state.networks.contains_key(key) {
            return Err(NetworkError::NotFound(key.into()));
        }
        if fail {
            state.switch_fail_keys.insert(key.into());
        } else {
            state.switch_fail_keys.remove(key);
        }
        Ok(())
    }

    pub fn consume_data(&self, key: &str, bytes: u64) -> Result<u64> {
        let mut state = self.state.lock().expect("simulation lock");
        let net = state
            .networks
            .get_mut(key)
            .ok_or_else(|| NetworkError::NotFound(key.into()))?;
        net.consumed_bytes = net.consumed_bytes.saturating_add(bytes);
        Ok(net.consumed_bytes)
    }

    pub fn consumed_bytes(&self, key: &str) -> Result<u64> {
        let state = self.state.lock().expect("simulation lock");
        state
            .networks
            .get(key)
            .map(|n| n.consumed_bytes)
            .ok_or_else(|| NetworkError::NotFound(key.into()))
    }

    pub fn connect_key(&self, key: &str) -> Result<bool> {
        let mut state = self.state.lock().expect("simulation lock");
        if !state.networks.contains_key(key) {
            return Err(NetworkError::NotFound(key.into()));
        }
        if state.switch_fail_keys.contains(key) {
            return Ok(false);
        }
        state.active_key = Some(key.into());
        Ok(true)
    }

    pub fn measure(&self, key: Option<&str>) -> NetworkMeasurement {
        let state = self.state.lock().expect("simulation lock");
        let cid_key = key.map(str::to_string).or_else(|| state.active_key.clone());
        let Some(cid_key) = cid_key else {
            return NetworkMeasurement::new(Uuid::nil());
        };
        let Some(net) = state.networks.get(&cid_key) else {
            let mut m = NetworkMeasurement::new(connection_id(&cid_key));
            m.reachability = ReachabilityState::NoRoute;
            return m;
        };
        if !net.online {
            let mut m = NetworkMeasurement::new(net.profile.id);
            m.interface = Some(net.interface.clone());
            m.download_mbps = Some(0.0);
            m.upload_mbps = Some(0.0);
            m.packet_loss_pct = Some(100.0);
            m.signal_strength = Some(net.signal_strength);
            m.reachability = ReachabilityState::Timeout;
            m.is_capacity_estimate = true;
            return m;
        }
        let mut m = NetworkMeasurement::new(net.profile.id);
        m.interface = Some(net.interface.clone());
        m.download_mbps = Some(net.download_mbps);
        m.upload_mbps = Some(net.upload_mbps);
        m.latency_ms = Some(net.latency_ms);
        m.packet_loss_pct = Some(net.packet_loss_pct);
        m.jitter_ms = Some(net.jitter_ms);
        m.signal_strength = Some(net.signal_strength);
        m.reachability = ReachabilityState::Ok;
        m.is_capacity_estimate = true;
        m.bytes_consumed_by_test = 50_000;
        m
    }

    fn profile_from(net: &SimulatedNetwork, active: bool) -> ConnectionProfile {
        let mut profile = net.profile.clone();
        profile.is_active = active;
        profile.signal_strength = Some(net.signal_strength);
        profile.interface = Some(net.interface.clone());
        profile
    }
}

impl NetworkService for SimulationBackend {
    fn list_adapters(&self) -> Result<Vec<AdapterInfo>> {
        let state = self.state.lock().expect("simulation lock");
        Ok(state.adapters.clone())
    }

    fn list_connections(&self) -> Result<Vec<ConnectionProfile>> {
        let state = self.state.lock().expect("simulation lock");
        Ok(state
            .networks
            .values()
            .map(|n| {
                let active = state.active_key.as_deref() == Some(n.key.as_str());
                Self::profile_from(n, active)
            })
            .collect())
    }

    fn get_active(&self) -> Result<Option<ConnectionProfile>> {
        let state = self.state.lock().expect("simulation lock");
        let Some(key) = state.active_key.as_ref() else {
            return Ok(None);
        };
        let Some(net) = state.networks.get(key) else {
            return Ok(None);
        };
        Ok(Some(Self::profile_from(net, true)))
    }

    fn connect(&mut self, connection_id: &Uuid) -> Result<bool> {
        let key = {
            let state = self.state.lock().expect("simulation lock");
            Self::key_for_uuid(&state, connection_id)
                .ok_or_else(|| NetworkError::NotFound(connection_id.to_string()))?
        };
        self.connect_key(&key)
    }

    fn disconnect(&mut self) -> Result<()> {
        let mut state = self.state.lock().expect("simulation lock");
        state.active_key = None;
        Ok(())
    }

    fn switch_to(
        &mut self,
        connection_id: &Uuid,
        rollback_to: Option<&Uuid>,
    ) -> Result<(bool, bool)> {
        {
            let mut state = self.state.lock().expect("simulation lock");
            if state.switching {
                return Err(NetworkError::SwitchInProgress);
            }
            state.switching = true;
        }
        let result = (|| {
            let previous = match rollback_to {
                Some(id) => Some(*id),
                None => self.get_active()?.map(|p| p.id),
            };
            let ok = self.connect(connection_id)?;
            if ok {
                return Ok((true, false));
            }
            if let Some(prev) = previous {
                if prev != *connection_id {
                    let restored = self.connect(&prev).unwrap_or(false);
                    return Ok((false, restored));
                }
            }
            Ok((false, false))
        })();
        let mut state = self.state.lock().expect("simulation lock");
        state.switching = false;
        result
    }

    fn mode(&self) -> &str {
        "simulation"
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn demo_networks_present() {
        let sim = SimulationBackend::demo();
        let names: Vec<_> = sim
            .list_connections()
            .unwrap()
            .into_iter()
            .map(|p| p.name)
            .collect();
        assert!(names.iter().any(|n| n == "Primary Unlimited"));
        assert!(names.iter().any(|n| n == "Secondary Unlimited Wi-Fi"));
        assert!(names.iter().any(|n| n == "Limited 5G"));
        let active = sim.get_active().unwrap().unwrap();
        assert_eq!(active.id, connection_id(keys::PRIMARY_UNLIMITED));
        assert!(
            (sim.measure(Some(keys::PRIMARY_UNLIMITED))
                .download_mbps
                .unwrap()
                - 18.59)
                .abs()
                < 0.001
        );
        assert_eq!(
            sim.measure(Some(keys::LIMITED_5G)).download_mbps,
            Some(150.0)
        );
    }

    #[test]
    fn dynamic_controls_and_rollback() {
        let mut sim = SimulationBackend::demo();
        sim.set_speed(keys::PRIMARY_UNLIMITED, 5.0, None).unwrap();
        assert_eq!(
            sim.measure(Some(keys::PRIMARY_UNLIMITED)).download_mbps,
            Some(5.0)
        );
        sim.set_latency(keys::PRIMARY_UNLIMITED, 80.0).unwrap();
        sim.set_packet_loss(keys::PRIMARY_UNLIMITED, 2.5).unwrap();
        sim.set_online(keys::PRIMARY_UNLIMITED, false).unwrap();
        assert_eq!(
            sim.measure(Some(keys::PRIMARY_UNLIMITED)).reachability,
            ReachabilityState::Timeout
        );
        sim.set_online(keys::PRIMARY_UNLIMITED, true).unwrap();

        sim.force_switch_failure(keys::LIMITED_5G, true).unwrap();
        let prev = connection_id(keys::PRIMARY_UNLIMITED);
        let (ok, rolled) = sim
            .switch_to(&connection_id(keys::LIMITED_5G), Some(&prev))
            .unwrap();
        assert!(!ok);
        assert!(rolled);
        assert_eq!(sim.get_active().unwrap().unwrap().id, prev);

        sim.consume_data(keys::LIMITED_5G, 1_000_000).unwrap();
        assert_eq!(sim.consumed_bytes(keys::LIMITED_5G).unwrap(), 1_000_000);
    }
}
