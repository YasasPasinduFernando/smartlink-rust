//! SmartLink network backends: simulation, dry-run, NetworkManager, hardware discovery.

pub mod dry_run;
pub mod error;
pub mod hardware;
pub mod ids;
pub mod nm;
pub mod routing;
pub mod service;
pub mod simulation;
pub mod stats;

pub use dry_run::{DryRunBackend, PlannedAction};
pub use error::{NetworkError, Result};
pub use hardware::{parse_ip_link_brief, HardwareDetector, InterfaceCapability};
pub use ids::{connection_id, keys};
pub use nm::{NmBackend, NmDeviceInfo};
pub use routing::{
    inspect_standby_leak, parse_default_routes, parse_vpn_interfaces, vpn_owns_default_from,
    vpn_owns_default_route, DefaultRoute, StandbyLeakReport,
};
pub use service::NetworkService;
pub use simulation::{SimulatedNetwork, SimulationBackend};
pub use stats::{
    read_interface_counters, read_interface_counters_from, IdleRateTracker, InterfaceCounters,
};
