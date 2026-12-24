//! Dry-run wrapper that logs intended switches without mutating a live backend.

use smartlink_core::{AdapterInfo, ConnectionProfile};
use tracing::info;
use uuid::Uuid;

use crate::error::Result;
use crate::service::NetworkService;

#[derive(Debug, Clone)]
pub struct PlannedAction {
    pub action: String,
    pub detail: String,
}

/// Wraps another [`NetworkService`] and blocks connect/disconnect mutations.
pub struct DryRunBackend<B: NetworkService> {
    pub inner: B,
    pub planned_actions: Vec<PlannedAction>,
}

impl<B: NetworkService> DryRunBackend<B> {
    pub fn new(inner: B) -> Self {
        Self {
            inner,
            planned_actions: Vec::new(),
        }
    }

    pub fn clear_planned(&mut self) {
        self.planned_actions.clear();
    }
}

impl<B: NetworkService> NetworkService for DryRunBackend<B> {
    fn list_adapters(&self) -> Result<Vec<AdapterInfo>> {
        self.inner.list_adapters()
    }

    fn list_connections(&self) -> Result<Vec<ConnectionProfile>> {
        self.inner.list_connections()
    }

    fn get_active(&self) -> Result<Option<ConnectionProfile>> {
        self.inner.get_active()
    }

    fn connect(&mut self, connection_id: &Uuid) -> Result<bool> {
        let detail = connection_id.to_string();
        info!(target: "smartlink_network", "[dry-run] would connect to {detail}");
        self.planned_actions.push(PlannedAction {
            action: "connect".into(),
            detail,
        });
        Ok(true)
    }

    fn disconnect(&mut self) -> Result<()> {
        info!(target: "smartlink_network", "[dry-run] would disconnect active connection");
        self.planned_actions.push(PlannedAction {
            action: "disconnect".into(),
            detail: String::new(),
        });
        Ok(())
    }

    fn switch_to(
        &mut self,
        connection_id: &Uuid,
        rollback_to: Option<&Uuid>,
    ) -> Result<(bool, bool)> {
        let detail = format!(
            "switch_to={connection_id} rollback={}",
            rollback_to
                .map(|u| u.to_string())
                .unwrap_or_else(|| "none".into())
        );
        info!(target: "smartlink_network", "[dry-run] would {detail}");
        self.planned_actions.push(PlannedAction {
            action: "switch_to".into(),
            detail,
        });
        Ok((true, false))
    }

    fn mode(&self) -> &str {
        "dry-run"
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ids::{connection_id, keys};
    use crate::simulation::SimulationBackend;

    #[test]
    fn dry_run_does_not_mutate_inner() {
        let sim = SimulationBackend::demo();
        let active_before = sim.get_active().unwrap().unwrap().id;
        let mut dry = DryRunBackend::new(sim);
        let target = connection_id(keys::LIMITED_5G);
        assert!(dry.connect(&target).unwrap());
        assert_eq!(dry.planned_actions.len(), 1);
        assert_eq!(dry.get_active().unwrap().unwrap().id, active_before);
    }
}
