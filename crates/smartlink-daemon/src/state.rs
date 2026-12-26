//! Shared daemon state protected by a tokio mutex.

use std::collections::HashMap;
use std::sync::Arc;
use std::time::Instant;

use serde_json::json;
use smartlink_core::{AppConfig, NetworkMeasurement, NetworkStatus, SwitchEvent, XdgPaths};
use smartlink_ipc::{DoctorReport, Request, Response};
use smartlink_monitor::QualityMonitor;
use smartlink_network::{keys, NetworkService, SimulationBackend};
use smartlink_policy::{SwitchAction, SwitchingEngine};
use smartlink_storage::Database;
use tokio::sync::{Mutex, Notify};
use tracing::{info, warn};
use uuid::Uuid;

use crate::backend::{DaemonBackend, RunMode};

pub struct DaemonState {
    pub config: AppConfig,
    pub config_path: std::path::PathBuf,
    pub mode: RunMode,
    pub backend: DaemonBackend,
    pub engine: SwitchingEngine,
    pub monitor: QualityMonitor,
    pub db: Option<Database>,
    pub status: NetworkStatus,
    pub last_decision_detail: String,
    pub suspended: bool,
    pub probes_paused: bool,
    pub last_capacity_probe_at: HashMap<Uuid, Instant>,
    pub shutdown: Arc<Notify>,
    pub shutting_down: bool,
}

impl DaemonState {
    pub fn new(
        config: AppConfig,
        config_path: std::path::PathBuf,
        mode: RunMode,
        db: Option<Database>,
        shutdown: Arc<Notify>,
    ) -> Self {
        let backend = DaemonBackend::create(mode);
        let mut engine = SwitchingEngine::new(config.switching.clone());
        engine.emergency_override = config.data_budget.emergency_override;
        let monitor = QualityMonitor::new(config.monitoring.clone());
        let dry_run = matches!(mode, RunMode::DryRun) || config.dry_run;
        let simulation = matches!(mode, RunMode::Simulation);
        Self {
            config,
            config_path,
            mode,
            backend,
            engine,
            monitor,
            db,
            status: NetworkStatus {
                dry_run,
                simulation,
                auto_switch_enabled: true,
                message: format!("daemon started in {} mode", mode.as_str()),
                ..Default::default()
            },
            last_decision_detail: String::new(),
            suspended: false,
            probes_paused: false,
            last_capacity_probe_at: HashMap::new(),
            shutdown,
            shutting_down: false,
        }
    }

    pub fn refresh_status_snapshot(&mut self) {
        let active = NetworkService::get_active(&self.backend).ok().flatten();
        let available = NetworkService::list_connections(&self.backend).unwrap_or_default();
        let adapters = NetworkService::list_adapters(&self.backend).unwrap_or_default();
        let latest = active.as_ref().and_then(|a| self.monitor.latest(&a.id));
        let state = self.engine.export_state();
        self.status = NetworkStatus {
            active_connection: active,
            adapters,
            available,
            latest_measurement: latest,
            auto_switch_enabled: state.auto_enabled,
            auto_switch_paused: state.paused,
            locked_connection_id: state.locked_connection_id,
            dry_run: matches!(self.mode, RunMode::DryRun) || self.config.dry_run,
            simulation: matches!(self.mode, RunMode::Simulation),
            message: self.last_decision_detail.clone(),
        };
    }

    /// Collect measurements for policy evaluation.
    pub fn collect_measurements(&mut self) -> HashMap<Uuid, NetworkMeasurement> {
        let profiles = NetworkService::list_connections(&self.backend).unwrap_or_default();
        let mut map = HashMap::new();

        if let Some(sim) = self.backend.simulation() {
            for p in &profiles {
                // Prefer sim measure by matching profile id via key scan in measure(None) style.
                // SimulationBackend::measure takes a key; find key by scanning connections.
                let m = measure_sim_profile(sim, p.id);
                let recorded = self.monitor.record(m);
                map.insert(p.id, recorded);
            }
            return map;
        }

        // Non-sim: only probe the active profile (or distinct UP interfaces on multi-interface hosts).
        // Never attribute active-route reachability to disconnected saved SSIDs on a single radio.
        let active = profiles.iter().find(|p| p.is_active);
        let adapters = NetworkService::list_adapters(&self.backend).unwrap_or_default();
        let multi_iface = adapters
            .iter()
            .filter(|a| {
                a.is_up
                    && matches!(
                        a.device_type,
                        smartlink_core::DeviceType::Wifi
                            | smartlink_core::DeviceType::UsbWifi
                            | smartlink_core::DeviceType::Ethernet
                            | smartlink_core::DeviceType::UsbTether
                            | smartlink_core::DeviceType::Modem
                    )
            })
            .count()
            >= 2;
        let vpn_active = smartlink_network::vpn_owns_default_route();
        for p in &profiles {
            let can_probe = match active {
                Some(act) if p.id == act.id => true,
                Some(act) => {
                    multi_iface
                        && p.interface.is_some()
                        && act.interface.is_some()
                        && p.interface != act.interface
                }
                None => false,
            };
            if !can_probe {
                let mut m = NetworkMeasurement::new(p.id);
                m.interface = p.interface.clone();
                m.reachability = smartlink_core::ReachabilityState::Unknown;
                m.is_capacity_estimate = false;
                m.notes = "inactive on single-adapter path; not probed via active route".into();
                map.insert(p.id, m);
                continue;
            }
            let Some(iface) = p.interface.as_deref().filter(|s| !s.is_empty()) else {
                let mut m = NetworkMeasurement::new(p.id);
                m.reachability = smartlink_core::ReachabilityState::NoRoute;
                m.is_capacity_estimate = false;
                m.notes = "no network interface assigned; refusing unbound probe".into();
                map.insert(p.id, m);
                continue;
            };
            if let Err(reason) = smartlink_monitor::validate_interface(iface) {
                let mut m = NetworkMeasurement::new(p.id);
                m.interface = Some(iface.to_string());
                m.reachability = smartlink_core::ReachabilityState::NoRoute;
                m.is_capacity_estimate = false;
                m.notes = reason;
                map.insert(p.id, m);
                continue;
            }
            let capacity_due = self.last_capacity_probe_at.get(&p.id).is_none_or(|t| {
                t.elapsed().as_secs_f64()
                    >= self
                        .config
                        .monitoring
                        .capacity_sample_interval_seconds
                        .max(1.0)
            });
            let mut m = if !vpn_active
                && !(p.is_limited() && self.config.monitoring.minimize_tests_on_limited)
                && capacity_due
            {
                self.last_capacity_probe_at.insert(p.id, Instant::now());
                let url = std::env::var("SMARTLINK_CAPACITY_URL")
                    .unwrap_or_else(|_| "https://speed.cloudflare.com/__down?bytes=2000000".into());
                let captive_url = std::env::var("SMARTLINK_CAPTIVE_URL")
                    .unwrap_or_else(|_| "http://connectivitycheck.gstatic.com/generate_204".into());
                let captive = smartlink_monitor::check_captive_portal_http(
                    &captive_url,
                    Some(iface),
                    std::time::Duration::from_secs(3),
                );
                if captive != smartlink_core::ReachabilityState::Ok {
                    let mut meas = NetworkMeasurement::new(p.id);
                    meas.interface = Some(iface.to_string());
                    meas.reachability = captive;
                    meas.is_capacity_estimate = false;
                    meas.bytes_consumed_by_test = 0;
                    meas.notes = format!(
                        "bound captive/reachability check failed ({captive:?}); capacity sample skipped"
                    );
                    self.monitor.record(meas)
                } else {
                    let cap = self.config.monitoring.capacity_sample_max_bytes;
                    let sample = smartlink_monitor::adaptive_capacity_sample(
                        &url,
                        cap,
                        cap.saturating_mul(3).min(512_000),
                        Some(iface),
                        p.is_limited(),
                        self.config.switching.min_acceptable_mbps,
                        self.config.switching.recovery_threshold_mbps,
                        std::time::Duration::from_secs(10),
                    );
                    let mut meas = NetworkMeasurement::new(p.id);
                    meas.interface = Some(iface.to_string());
                    meas.download_mbps = sample.download_mbps;
                    meas.latency_ms = sample.latency_ms;
                    meas.reachability = sample.reachability;
                    meas.is_capacity_estimate = sample.download_mbps.is_some();
                    meas.bytes_consumed_by_test = sample.bytes_consumed;
                    meas.notes = sample.notes;
                    self.monitor.record(meas)
                }
            } else {
                self.monitor.probe_reachability(
                    p.id,
                    Some(iface.to_string()),
                    "1.1.1.1",
                    443,
                    std::time::Duration::from_secs(2),
                )
            };
            if vpn_active {
                m.notes = "reachability probe (VPN default route active; no route changes)".into();
            }
            map.insert(p.id, m);
        }
        map
    }

    pub fn tick(&mut self) {
        if self.shutting_down {
            return;
        }
        if self.suspended || self.probes_paused {
            self.last_decision_detail = if self.suspended {
                "probes paused (system suspended)".into()
            } else {
                "probes paused".into()
            };
            self.refresh_status_snapshot();
            return;
        }

        let profiles = match NetworkService::list_connections(&self.backend) {
            Ok(p) => p,
            Err(e) => {
                warn!(error = %e, "failed to list connections");
                self.last_decision_detail = format!("list error: {e}");
                self.refresh_status_snapshot();
                return;
            }
        };
        if !matches!(self.mode, RunMode::Simulation) && smartlink_network::vpn_owns_default_route()
        {
            self.last_decision_detail =
                "VPN owns default route; auto-switching paused to preserve VPN routing".into();
            self.refresh_status_snapshot();
            return;
        }
        let measurements = self.collect_measurements();
        let now = Instant::now();
        match self
            .engine
            .evaluate_and_apply(&mut self.backend, &profiles, &measurements, now)
        {
            Ok((decision, event)) => {
                self.last_decision_detail = format!("{:?}: {}", decision.action, decision.detail);
                if let Some(ev) = event {
                    if let Some(db) = &self.db {
                        if let Err(e) = db.add_switch_event(&ev) {
                            warn!(error = %e, "failed to persist switch event");
                        }
                    }
                    info!(
                        success = ev.success,
                        detail = %ev.detail,
                        "switch event"
                    );
                } else if decision.action == SwitchAction::Stay {
                    tracing::debug!(detail = %decision.detail, "stay");
                }
            }
            Err(e) => {
                warn!(error = %e, "evaluate_and_apply failed");
                self.last_decision_detail = format!("error: {e}");
            }
        }
        self.refresh_status_snapshot();
    }

    pub fn handle_request(&mut self, req: Request) -> Response {
        match req {
            Request::Status => {
                self.refresh_status_snapshot();
                Response::Status {
                    status: Box::new(self.status.clone()),
                }
            }
            Request::Networks => match NetworkService::list_connections(&self.backend) {
                Ok(networks) => Response::Networks { networks },
                Err(e) => Response::err("networks", e.to_string()),
            },
            Request::Connect { uuid } => match NetworkService::connect(&mut self.backend, &uuid) {
                Ok(true) => {
                    self.refresh_status_snapshot();
                    Response::ok(format!("connected to {uuid}"))
                }
                Ok(false) => Response::err("connect_failed", "backend refused connect"),
                Err(e) => Response::err("connect", e.to_string()),
            },
            Request::AutoEnable => {
                self.engine.auto_enabled = true;
                Response::ok("auto switching enabled")
            }
            Request::AutoDisable => {
                self.engine.auto_enabled = false;
                Response::ok("auto switching disabled")
            }
            Request::Pause => {
                self.engine.pause();
                Response::ok("paused")
            }
            Request::Resume => {
                self.engine.resume();
                Response::ok("resumed")
            }
            Request::Usage => self.usage_response(),
            Request::History => self.history_response(),
            Request::ConfigGet => Response::Config {
                config: Box::new(self.config.clone()),
            },
            Request::ConfigSet { config } => match config.to_toml_string() {
                Ok(_) => {
                    if let Err(e) = config.save_to_path(&self.config_path) {
                        return Response::err("config_save", e.to_string());
                    }
                    self.engine.settings = config.switching.clone();
                    self.monitor.settings = config.monitoring.clone();
                    self.config = config;
                    Response::ok("config updated")
                }
                Err(e) => Response::err("config_invalid", e.to_string()),
            },
            Request::Doctor => Response::Doctor {
                report: self.doctor_report(),
            },
            Request::Simulate { scenario } => self.apply_scenario(&scenario),
            Request::Lock { uuid } => {
                self.engine.lock(uuid);
                match uuid {
                    Some(id) => Response::ok(format!("locked to {id}")),
                    None => Response::ok("lock cleared"),
                }
            }
            Request::Emergency5g => {
                self.engine.set_emergency_override(true);
                self.config.data_budget.emergency_override = true;
                if let Ok(conns) = NetworkService::list_connections(&self.backend) {
                    if let Some(limited) = conns.into_iter().find(|c| c.is_limited()) {
                        let _ = NetworkService::connect(&mut self.backend, &limited.id);
                        self.engine.lock(Some(limited.id));
                    }
                }
                Response::ok("emergency 5G override active")
            }
            Request::Shutdown => {
                self.shutting_down = true;
                self.shutdown.notify_waiters();
                Response::ok("shutting down")
            }
            Request::SetNetwork {
                uuid,
                category,
                priority,
            } => self.set_network(uuid, category, priority),
        }
    }

    fn set_network(
        &mut self,
        uuid: Uuid,
        category: Option<smartlink_core::ConnectionCategory>,
        priority: Option<i32>,
    ) -> Response {
        self.backend.set_network_meta(uuid, category, priority);
        if let Some(db) = &self.db {
            let existing = db
                .list_network_overrides()
                .ok()
                .and_then(|list| list.into_iter().find(|o| o.uuid == uuid));
            let name = NetworkService::list_connections(&self.backend)
                .ok()
                .and_then(|list| list.into_iter().find(|c| c.id == uuid).map(|c| c.name));
            let ov = smartlink_storage::NetworkOverride {
                uuid,
                name: name.or_else(|| existing.as_ref().and_then(|e| e.name.clone())),
                category: category
                    .or_else(|| existing.as_ref().map(|e| e.category))
                    .unwrap_or_default(),
                priority: priority
                    .or_else(|| existing.as_ref().map(|e| e.priority))
                    .unwrap_or(100),
                auto_switch_enabled: existing
                    .as_ref()
                    .map(|e| e.auto_switch_enabled)
                    .unwrap_or(true),
                budget_bytes: existing.as_ref().and_then(|e| e.budget_bytes),
                hard_limit: existing.as_ref().map(|e| e.hard_limit).unwrap_or(false),
                extra_json: existing
                    .as_ref()
                    .map(|e| e.extra_json.clone())
                    .unwrap_or_else(|| serde_json::json!({})),
            };
            if let Err(e) = db.upsert_network_override(&ov) {
                return Response::err("set_network_db", e.to_string());
            }
        }
        self.refresh_status_snapshot();
        Response::ok(format!("updated network {uuid}"))
    }

    fn usage_response(&self) -> Response {
        if let Some(db) = &self.db {
            let mut entries = Vec::new();
            if let Ok(conns) = NetworkService::list_connections(&self.backend) {
                for c in conns {
                    let day = chrono::Utc::now().date_naive();
                    let (rx, tx) = db.usage_for_day(&c.id.to_string(), day).unwrap_or((0, 0));
                    entries.push(json!({
                        "connection_id": c.id,
                        "name": c.name,
                        "rx_bytes": rx,
                        "tx_bytes": tx,
                        "day": day.to_string(),
                    }));
                }
            }
            Response::Usage {
                usage: json!({ "daily": entries }),
            }
        } else if let Some(sim) = self.backend.simulation() {
            let mut entries = Vec::new();
            for key in [
                keys::PRIMARY_UNLIMITED,
                keys::SECONDARY_UNLIMITED,
                keys::LIMITED_5G,
            ] {
                if let Ok(bytes) = sim.consumed_bytes(key) {
                    entries.push(json!({ "key": key, "consumed_bytes": bytes }));
                }
            }
            Response::Usage {
                usage: json!({ "simulation": entries }),
            }
        } else {
            Response::Usage {
                usage: json!({ "note": "no usage database open" }),
            }
        }
    }

    fn history_response(&self) -> Response {
        if let Some(db) = &self.db {
            match db.list_switch_history(50) {
                Ok(events) => Response::History { events },
                Err(e) => Response::err("history", e.to_string()),
            }
        } else {
            let events: Vec<SwitchEvent> = self.engine.events().to_vec();
            Response::History { events }
        }
    }

    fn doctor_report(&self) -> DoctorReport {
        let paths = smartlink_ipc::IpcPaths::default_paths().ok();
        let mut issues = Vec::new();
        let mut notes = Vec::new();
        notes.push(format!("run mode: {}", self.mode.as_str()));
        notes.push(format!("backend: {}", self.backend.mode_label()));
        if matches!(self.mode, RunMode::Live) {
            notes.push("LIVE mode: NetworkManager mutations are enabled".into());
        } else {
            notes.push("safe mode: no live NetworkManager mutations".into());
        }
        let leak = smartlink_network::inspect_standby_leak(None, None);
        if !leak.vpn_interfaces.is_empty() {
            notes.push(format!(
                "vpn interfaces: {} (owns_default={})",
                leak.vpn_interfaces.join(", "),
                leak.vpn_owns_default
            ));
        }
        if let Err(e) = NetworkService::list_connections(&self.backend) {
            issues.push(format!("cannot list connections: {e}"));
        }
        DoctorReport {
            daemon_reachable: true,
            socket_path: paths
                .as_ref()
                .map(|p| p.socket_path.display().to_string())
                .unwrap_or_default(),
            lock_path: paths
                .as_ref()
                .map(|p| p.lock_path.display().to_string())
                .unwrap_or_default(),
            config_ok: true,
            mode: self.mode.as_str().into(),
            issues,
            notes,
        }
    }

    fn apply_scenario(&mut self, scenario: &str) -> Response {
        let Some(sim) = self.backend.simulation().cloned() else {
            return Response::err("not_simulation", "simulate requires simulation backend");
        };
        let scenario = scenario.trim().to_ascii_lowercase();
        let result = match scenario.as_str() {
            "a" | "healthy" | "stay" => {
                // Scenario A: healthy unlimited — reset demo speeds.
                let _ = sim.set_speed(keys::PRIMARY_UNLIMITED, 18.59, Some(8.0));
                let _ = sim.set_online(keys::PRIMARY_UNLIMITED, true);
                let _ = sim.connect_key(keys::PRIMARY_UNLIMITED);
                self.engine = SwitchingEngine::new(self.config.switching.clone());
                self.tick();
                Ok("scenario A applied (healthy unlimited)")
            }
            "b" | "low" => {
                let _ = sim.set_speed(keys::PRIMARY_UNLIMITED, 4.0, None);
                Ok("scenario B applied (low speed on primary)")
            }
            "c" | "fallback" => {
                let _ = sim.set_speed(keys::PRIMARY_UNLIMITED, 3.0, None);
                let _ = sim.set_speed(keys::SECONDARY_UNLIMITED, 2.0, None);
                Ok("scenario C applied (fallback to limited)")
            }
            "offline" => {
                let _ = sim.set_online(keys::PRIMARY_UNLIMITED, false);
                Ok("primary marked offline")
            }
            "reset" | "demo" => {
                *self.backend.simulation_mut().unwrap() = SimulationBackend::demo();
                Ok("demo simulation reset")
            }
            other => Err(format!("unknown scenario '{other}'")),
        };
        // Re-assign if we used cloned sim for set_speed — actually SimulationBackend is
        // Arc-backed so clones share state. Good.
        let _ = sim;
        match result {
            Ok(msg) => {
                self.refresh_status_snapshot();
                Response::ok(msg)
            }
            Err(msg) => Response::err("simulate", msg),
        }
    }
}

fn measure_sim_profile(sim: &smartlink_network::SimulationBackend, id: Uuid) -> NetworkMeasurement {
    use smartlink_network::connection_id;
    for key in [
        keys::PRIMARY_UNLIMITED,
        keys::SECONDARY_UNLIMITED,
        keys::LIMITED_5G,
    ] {
        if connection_id(key) == id {
            return sim.measure(Some(key));
        }
    }
    // Fallback: try active measurement.
    let mut m = sim.measure(None);
    if m.connection_id != id {
        m = NetworkMeasurement::new(id);
        m.reachability = smartlink_core::ReachabilityState::Unknown;
    }
    m
}

pub type SharedState = Arc<Mutex<DaemonState>>;

pub fn open_db() -> Option<Database> {
    match Database::open_xdg() {
        Ok(db) => Some(db),
        Err(e) => {
            warn!(error = %e, "continuing without persistent database");
            None
        }
    }
}

pub fn load_config() -> (AppConfig, std::path::PathBuf) {
    match XdgPaths::resolve() {
        Ok(paths) => {
            let _ = paths.ensure_dirs();
            let path = paths.settings_path();
            let cfg = AppConfig::load_from_path(&path).unwrap_or_default();
            (cfg, path)
        }
        Err(_) => (
            AppConfig::default(),
            std::path::PathBuf::from("settings.toml"),
        ),
    }
}
