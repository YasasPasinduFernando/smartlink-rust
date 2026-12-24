//! SmartLink quality monitoring and reachability probes.

pub mod error;
pub mod probe;
pub mod quality;

pub use error::{MonitorError, Result};
pub use probe::{
    adaptive_capacity_sample, check_captive_portal_http, needs_confirmation_sample,
    parse_captive_status_line, parse_endpoint, sample_http_download, CapacitySample, MockProbe,
    ReachabilityProbe, TcpProbe,
};
pub use quality::QualityMonitor;
