//! Backend ownership enum bridging network services into the policy port.

use smartlink_core::{ConnectionProfile, Error, Result};
use smartlink_network::{DryRunBackend, NetworkService, NmBackend, SimulationBackend};
use smartlink_policy::NetworkBackend;
use uuid::Uuid;

/// Runtime backend selected from CLI flags + config (safe by default).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RunMode {
    /// Demo simulation — never touches NetworkManager.
    Simulation,
    /// Discover via NM; log intended switches only.
    DryRun,
    /// Live NM mutations (`--live` and `dry_run = false`).
    Live,
}

impl RunMode {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Simulation => "simulation",
            Self::DryRun => "dry-run",
            Self::Live => "live",
        }
    }

    /// Resolve mode from flags and config.
    ///
    /// Safety rules:
    /// - Simulation if `--simulate` or `config.simulation_mode`
    /// - Live only when `--live` AND `config.dry_run == false`
    /// - Otherwise dry-run (NM discovery, no mutations)
    /// - Default CLI path without flags → simulation (default-safe)
    pub fn resolve(
        live_flag: bool,
        simulate_flag: bool,
        cfg_simulation: bool,
        cfg_dry_run: bool,
        default_simulation: bool,
    ) -> Self {
        if simulate_flag || cfg_simulation {
            return Self::Simulation;
        }
        if live_flag && !cfg_dry_run {
            return Self::Live;
        }
        if live_flag && cfg_dry_run {
            return Self::DryRun;
        }
        if default_simulation {
            return Self::Simulation;
        }
        Self::DryRun
    }
}

/// Owned network backend used by the daemon.
pub enum DaemonBackend {
    Simulation(SimulationBackend),
    DryRun(DryRunBackend<NmBackend>),
    Live(NmBackend),
}

impl DaemonBackend {
    pub fn create(mode: RunMode) -> Self {
        match mode {
            RunMode::Simulation => Self::Simulation(SimulationBackend::demo()),
            RunMode::DryRun => {
                let nm = NmBackend::new().with_live_mode(false);
                Self::DryRun(DryRunBackend::new(nm))
            }
            RunMode::Live => Self::Live(NmBackend::new().with_live_mode(true)),
        }
    }

    pub fn mode_label(&self) -> &str {
        match self {
            Self::Simulation(b) => NetworkService::mode(b),
            Self::DryRun(b) => NetworkService::mode(b),
            Self::Live(b) => NetworkService::mode(b),
        }
    }

    pub fn simulation(&self) -> Option<&SimulationBackend> {
        match self {
            Self::Simulation(b) => Some(b),
            _ => None,
        }
    }

    pub fn simulation_mut(&mut self) -> Option<&mut SimulationBackend> {
        match self {
            Self::Simulation(b) => Some(b),
            _ => None,
        }
    }

    /// Apply category / priority overrides on the active backend when supported.
    pub fn set_network_meta(
        &mut self,
        id: Uuid,
        category: Option<smartlink_core::ConnectionCategory>,
        priority: Option<i32>,
    ) {
        match self {
            Self::Live(nm) => {
                if let Some(c) = category {
                    nm.set_category(id, c);
                }
                if let Some(p) = priority {
                    nm.set_priority(id, p);
                }
            }
            Self::DryRun(dr) => {
                if let Some(c) = category {
                    dr.inner.set_category(id, c);
                }
                if let Some(p) = priority {
                    dr.inner.set_priority(id, p);
                }
            }
            Self::Simulation(sim) => {
                sim.update_meta(id, category, priority);
            }
        }
    }
}

impl NetworkService for DaemonBackend {
    fn list_adapters(&self) -> smartlink_network::Result<Vec<smartlink_core::AdapterInfo>> {
        match self {
            Self::Simulation(b) => b.list_adapters(),
            Self::DryRun(b) => b.list_adapters(),
            Self::Live(b) => b.list_adapters(),
        }
    }

    fn list_connections(&self) -> smartlink_network::Result<Vec<ConnectionProfile>> {
        match self {
            Self::Simulation(b) => b.list_connections(),
            Self::DryRun(b) => b.list_connections(),
            Self::Live(b) => b.list_connections(),
        }
    }

    fn get_active(&self) -> smartlink_network::Result<Option<ConnectionProfile>> {
        match self {
            Self::Simulation(b) => b.get_active(),
            Self::DryRun(b) => b.get_active(),
            Self::Live(b) => b.get_active(),
        }
    }

    fn connect(&mut self, connection_id: &Uuid) -> smartlink_network::Result<bool> {
        match self {
            Self::Simulation(b) => b.connect(connection_id),
            Self::DryRun(b) => b.connect(connection_id),
            Self::Live(b) => b.connect(connection_id),
        }
    }

    fn disconnect(&mut self) -> smartlink_network::Result<()> {
        match self {
            Self::Simulation(b) => b.disconnect(),
            Self::DryRun(b) => b.disconnect(),
            Self::Live(b) => b.disconnect(),
        }
    }

    fn switch_to(
        &mut self,
        connection_id: &Uuid,
        rollback_to: Option<&Uuid>,
    ) -> smartlink_network::Result<(bool, bool)> {
        match self {
            Self::Simulation(b) => b.switch_to(connection_id, rollback_to),
            Self::DryRun(b) => b.switch_to(connection_id, rollback_to),
            Self::Live(b) => b.switch_to(connection_id, rollback_to),
        }
    }

    fn mode(&self) -> &str {
        self.mode_label()
    }
}

impl NetworkBackend for DaemonBackend {
    fn list_connections(&self) -> Result<Vec<ConnectionProfile>> {
        NetworkService::list_connections(self).map_err(map_net)
    }

    fn get_active(&self) -> Result<Option<ConnectionProfile>> {
        NetworkService::get_active(self).map_err(map_net)
    }

    fn switch_to(
        &mut self,
        id: &Uuid,
        _timeout_seconds: f64,
        rollback_to: Option<&Uuid>,
    ) -> Result<(bool, bool)> {
        NetworkService::switch_to(self, id, rollback_to).map_err(map_net)
    }

    fn mode(&self) -> &str {
        self.mode_label()
    }
}

fn map_net(err: smartlink_network::NetworkError) -> Error {
    Error::Config(err.to_string())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn live_requires_flag_and_not_dry_run() {
        assert_eq!(
            RunMode::resolve(true, false, false, false, true),
            RunMode::Live
        );
        assert_eq!(
            RunMode::resolve(true, false, false, true, true),
            RunMode::DryRun
        );
        assert_eq!(
            RunMode::resolve(false, false, false, false, true),
            RunMode::Simulation
        );
        assert_eq!(
            RunMode::resolve(false, true, false, false, true),
            RunMode::Simulation
        );
        assert_eq!(
            RunMode::resolve(false, false, true, false, true),
            RunMode::Simulation
        );
        assert_eq!(
            RunMode::resolve(false, false, false, true, false),
            RunMode::DryRun
        );
    }
}
