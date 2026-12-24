//! Passive interface byte counters from sysfs.

use std::fs;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

/// Snapshot of rx/tx byte counters for a network interface.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct InterfaceCounters {
    pub rx_bytes: u64,
    pub tx_bytes: u64,
}

/// Read `/sys/class/net/{iface}/statistics/{rx,tx}_bytes`.
pub fn read_interface_counters(iface: &str) -> std::io::Result<InterfaceCounters> {
    read_interface_counters_from(Path::new("/sys/class/net"), iface)
}

/// Testable variant that accepts a custom sysfs net root.
pub fn read_interface_counters_from(
    sys_net: &Path,
    iface: &str,
) -> std::io::Result<InterfaceCounters> {
    let base = sys_net.join(iface).join("statistics");
    let rx = fs::read_to_string(base.join("rx_bytes"))?
        .trim()
        .parse::<u64>()
        .map_err(|e| std::io::Error::new(std::io::ErrorKind::InvalidData, e))?;
    let tx = fs::read_to_string(base.join("tx_bytes"))?
        .trim()
        .parse::<u64>()
        .map_err(|e| std::io::Error::new(std::io::ErrorKind::InvalidData, e))?;
    Ok(InterfaceCounters {
        rx_bytes: rx,
        tx_bytes: tx,
    })
}

/// Tracks consecutive counter samples to compute idle traffic rates (Mbps).
///
/// Idle rates are **not** internet capacity estimates.
#[derive(Debug, Default)]
pub struct IdleRateTracker {
    previous: Option<(InterfaceCounters, Instant)>,
    sys_net: PathBuf,
}

impl IdleRateTracker {
    pub fn new() -> Self {
        Self {
            previous: None,
            sys_net: PathBuf::from("/sys/class/net"),
        }
    }

    pub fn with_sys_net(sys_net: impl Into<PathBuf>) -> Self {
        Self {
            previous: None,
            sys_net: sys_net.into(),
        }
    }

    /// Returns `(idle_rx_mbps, idle_tx_mbps)`. First sample yields `(0.0, 0.0)`.
    pub fn sample(&mut self, iface: &str) -> (f64, f64) {
        let Ok(counters) = read_interface_counters_from(&self.sys_net, iface) else {
            return (0.0, 0.0);
        };
        let now = Instant::now();
        let rates = if let Some((prev, prev_t)) = self.previous {
            let dt = now.duration_since(prev_t).max(Duration::from_micros(1));
            let secs = dt.as_secs_f64().max(1e-6);
            let rx = ((counters.rx_bytes.saturating_sub(prev.rx_bytes)) as f64 * 8.0)
                / secs
                / 1_000_000.0;
            let tx = ((counters.tx_bytes.saturating_sub(prev.tx_bytes)) as f64 * 8.0)
                / secs
                / 1_000_000.0;
            (rx.max(0.0), tx.max(0.0))
        } else {
            (0.0, 0.0)
        };
        self.previous = Some((counters, now));
        rates
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;

    #[test]
    fn reads_counters_from_mocked_sysfs() {
        let dir = tempfile::tempdir().unwrap();
        let stats = dir.path().join("wlan0/statistics");
        fs::create_dir_all(&stats).unwrap();
        fs::write(stats.join("rx_bytes"), "1000\n").unwrap();
        fs::write(stats.join("tx_bytes"), "2000\n").unwrap();
        let c = read_interface_counters_from(dir.path(), "wlan0").unwrap();
        assert_eq!(c.rx_bytes, 1000);
        assert_eq!(c.tx_bytes, 2000);
    }
}
