//! Application configuration with TOML serde and XDG path helpers.

use std::fs;
use std::path::{Path, PathBuf};

use directories::ProjectDirs;
use serde::{Deserialize, Serialize};

use crate::error::{Error, Result};

/// UI theme preference.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize, Default)]
#[serde(rename_all = "snake_case")]
pub enum ThemePreference {
    Light,
    #[default]
    Dark,
    System,
}

/// Network quality monitoring parameters.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct MonitoringConfig {
    pub interval_seconds: f64,
    pub lightweight_check_interval_seconds: f64,
    pub capacity_sample_interval_seconds: f64,
    pub capacity_sample_max_bytes: u64,
    pub measurement_stale_after_seconds: f64,
    pub minimize_tests_on_limited: bool,
}

impl Default for MonitoringConfig {
    fn default() -> Self {
        Self {
            interval_seconds: 15.0,
            lightweight_check_interval_seconds: 5.0,
            capacity_sample_interval_seconds: 120.0,
            capacity_sample_max_bytes: 128_000,
            measurement_stale_after_seconds: 90.0,
            minimize_tests_on_limited: true,
        }
    }
}

/// Intelligent switching thresholds and timing.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct SwitchingConfig {
    pub min_acceptable_mbps: f64,
    pub preferred_target_mbps: f64,
    pub recovery_threshold_mbps: f64,
    pub consecutive_poor: u32,
    pub consecutive_healthy: u32,
    pub cooldown_seconds: f64,
    pub switch_timeout_seconds: f64,
    pub accelerated_failover_seconds: f64,
    pub hysteresis_mbps: f64,
    pub stability_window: u32,
}

impl Default for SwitchingConfig {
    fn default() -> Self {
        Self {
            min_acceptable_mbps: 7.0,
            preferred_target_mbps: 20.0,
            recovery_threshold_mbps: 10.0,
            consecutive_poor: 3,
            consecutive_healthy: 2,
            cooldown_seconds: 30.0,
            switch_timeout_seconds: 25.0,
            accelerated_failover_seconds: 5.0,
            hysteresis_mbps: 2.0,
            stability_window: 5,
        }
    }
}

/// Per-network and global data budget configuration.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct DataBudgetConfig {
    pub billing_reset_day: u8,
    pub warn_at_pct: Vec<u8>,
    pub track_local_counters: bool,
    pub distinguish_from_isp_billing: bool,
    pub emergency_override: bool,
}

impl Default for DataBudgetConfig {
    fn default() -> Self {
        Self {
            billing_reset_day: 1,
            warn_at_pct: vec![50, 75, 90, 100],
            track_local_counters: true,
            distinguish_from_isp_billing: true,
            emergency_override: false,
        }
    }
}

/// Top-level application settings (TOML-serializable).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct AppConfig {
    #[serde(default)]
    pub theme: ThemePreference,
    #[serde(default)]
    pub start_minimized: bool,
    #[serde(default)]
    pub autostart: bool,
    #[serde(default = "default_true")]
    pub notifications_enabled: bool,
    /// Safe default — never switch without explicit intent.
    #[serde(default = "default_true")]
    pub dry_run: bool,
    #[serde(default)]
    pub simulation_mode: bool,
    #[serde(default)]
    pub monitoring: MonitoringConfig,
    #[serde(default)]
    pub switching: SwitchingConfig,
    #[serde(default)]
    pub data_budget: DataBudgetConfig,
}

fn default_true() -> bool {
    true
}

impl Default for AppConfig {
    fn default() -> Self {
        Self {
            theme: ThemePreference::Dark,
            start_minimized: false,
            autostart: false,
            notifications_enabled: true,
            dry_run: true,
            simulation_mode: false,
            monitoring: MonitoringConfig::default(),
            switching: SwitchingConfig::default(),
            data_budget: DataBudgetConfig::default(),
        }
    }
}

impl AppConfig {
    /// Load configuration from a TOML file. Missing file → defaults.
    pub fn load_from_path(path: &Path) -> Result<Self> {
        if !path.exists() {
            return Ok(Self::default());
        }
        let text = fs::read_to_string(path)?;
        Self::from_toml_str(&text)
    }

    /// Parse TOML text into [`AppConfig`].
    pub fn from_toml_str(text: &str) -> Result<Self> {
        let cfg: AppConfig = toml::from_str(text)?;
        cfg.validate()?;
        Ok(cfg)
    }

    /// Serialize to TOML.
    pub fn to_toml_string(&self) -> Result<String> {
        Ok(toml::to_string_pretty(self)?)
    }

    /// Persist configuration to disk, creating parent directories as needed.
    pub fn save_to_path(&self, path: &Path) -> Result<()> {
        if let Some(parent) = path.parent() {
            fs::create_dir_all(parent)?;
        }
        fs::write(path, self.to_toml_string()?)?;
        Ok(())
    }

    /// Load from the default XDG config path (`settings.toml`).
    pub fn load_default() -> Result<Self> {
        let paths = XdgPaths::resolve()?;
        let path = paths.config_dir_resolved().join("settings.toml");
        Self::load_from_path(&path)
    }

    /// Save to the default XDG config path.
    pub fn save_default(&self) -> Result<()> {
        let paths = XdgPaths::resolve()?;
        paths.ensure_dirs()?;
        let path = paths.config_dir_resolved().join("settings.toml");
        self.save_to_path(&path)
    }

    fn validate(&self) -> Result<()> {
        if self.monitoring.interval_seconds <= 0.0 {
            return Err(Error::InvalidValue(
                "interval_seconds must be positive".into(),
            ));
        }
        if self.monitoring.capacity_sample_max_bytes < 16_384 {
            return Err(Error::InvalidValue(
                "capacity_sample_max_bytes must be >= 16384".into(),
            ));
        }
        if self.switching.min_acceptable_mbps <= 0.0 {
            return Err(Error::InvalidValue(
                "min_acceptable_mbps must be positive".into(),
            ));
        }
        if self.switching.preferred_target_mbps < self.switching.min_acceptable_mbps {
            return Err(Error::InvalidValue(
                "preferred_target_mbps must be >= min_acceptable_mbps".into(),
            ));
        }
        if self.switching.recovery_threshold_mbps < self.switching.min_acceptable_mbps {
            return Err(Error::InvalidValue(
                "recovery_threshold_mbps must be >= min_acceptable_mbps".into(),
            ));
        }
        if !(1..=28).contains(&self.data_budget.billing_reset_day) {
            return Err(Error::InvalidValue(
                "billing_reset_day must be between 1 and 28".into(),
            ));
        }
        Ok(())
    }
}

/// XDG-compliant application directories for SmartLink.
#[derive(Debug, Clone)]
pub struct XdgPaths {
    pub config_dir: PathBuf,
    pub data_dir: PathBuf,
    pub state_dir: PathBuf,
    pub cache_dir: PathBuf,
}

impl XdgPaths {
    /// Resolve paths using XDG base directories (Linux) with `directories` fallback.
    pub fn resolve() -> Result<Self> {
        let home = std::env::var_os("HOME").map(PathBuf::from);

        if home.is_none()
            && std::env::var_os("XDG_CONFIG_HOME").is_none()
            && std::env::var_os("XDG_DATA_HOME").is_none()
        {
            let dirs = ProjectDirs::from("io.github", "smartlink", "smartlink")
                .ok_or_else(|| Error::Path("could not determine project directories".into()))?;
            return Ok(Self {
                config_dir: dirs.config_dir().to_path_buf(),
                data_dir: dirs.data_dir().to_path_buf(),
                state_dir: dirs.data_local_dir().join("state"),
                cache_dir: dirs.cache_dir().to_path_buf(),
            });
        }

        Ok(Self {
            config_dir: env_or("XDG_CONFIG_HOME", home.as_ref().map(|h| h.join(".config")))
                .join("smartlink"),
            data_dir: env_or(
                "XDG_DATA_HOME",
                home.as_ref().map(|h| h.join(".local/share")),
            )
            .join("smartlink"),
            state_dir: env_or(
                "XDG_STATE_HOME",
                home.as_ref().map(|h| h.join(".local/state")),
            )
            .join("smartlink"),
            cache_dir: env_or("XDG_CACHE_HOME", home.as_ref().map(|h| h.join(".cache")))
                .join("smartlink"),
        })
    }

    pub fn ensure_dirs(&self) -> Result<()> {
        for path in [
            &self.config_dir,
            &self.data_dir,
            &self.state_dir,
            &self.cache_dir,
            &self.log_dir(),
        ] {
            fs::create_dir_all(path)?;
        }
        Ok(())
    }

    pub fn settings_path(&self) -> PathBuf {
        self.config_dir_resolved().join("settings.toml")
    }

    pub fn database_path(&self) -> PathBuf {
        if let Some(override_path) = std::env::var_os("SMARTLINK_DB_PATH") {
            return PathBuf::from(override_path);
        }
        self.data_dir.join("smartlink.db")
    }

    pub fn log_dir(&self) -> PathBuf {
        self.state_dir.join("logs")
    }

    /// Resolve config dir, honoring `SMARTLINK_CONFIG_DIR` override.
    pub fn config_dir_resolved(&self) -> PathBuf {
        if let Some(override_path) = std::env::var_os("SMARTLINK_CONFIG_DIR") {
            return PathBuf::from(override_path);
        }
        self.config_dir.clone()
    }
}

fn env_or(key: &str, fallback: Option<PathBuf>) -> PathBuf {
    std::env::var_os(key)
        .map(PathBuf::from)
        .or(fallback)
        .unwrap_or_else(|| PathBuf::from("."))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn defaults_match_spec() {
        let cfg = AppConfig::default();
        assert!(cfg.dry_run);
        assert!(!cfg.simulation_mode);
        assert_eq!(cfg.theme, ThemePreference::Dark);

        let sw = &cfg.switching;
        assert_eq!(sw.min_acceptable_mbps, 7.0);
        assert_eq!(sw.preferred_target_mbps, 20.0);
        assert_eq!(sw.recovery_threshold_mbps, 10.0);
        assert_eq!(sw.consecutive_poor, 3);
        assert_eq!(sw.consecutive_healthy, 2);
        assert_eq!(sw.cooldown_seconds, 30.0);
        assert_eq!(sw.hysteresis_mbps, 2.0);

        let mon = &cfg.monitoring;
        assert_eq!(mon.interval_seconds, 15.0);
        assert_eq!(mon.lightweight_check_interval_seconds, 5.0);
        assert_eq!(mon.capacity_sample_interval_seconds, 120.0);
        assert_eq!(mon.capacity_sample_max_bytes, 128_000);
        assert_eq!(mon.measurement_stale_after_seconds, 90.0);
        assert!(mon.minimize_tests_on_limited);

        let budget = &cfg.data_budget;
        assert_eq!(budget.billing_reset_day, 1);
        assert_eq!(budget.warn_at_pct, vec![50, 75, 90, 100]);
        assert!(!budget.emergency_override);
    }

    #[test]
    fn toml_roundtrip() {
        let cfg = AppConfig::default();
        let text = cfg.to_toml_string().expect("serialize");
        let parsed = AppConfig::from_toml_str(&text).expect("parse");
        assert_eq!(parsed, cfg);
    }

    #[test]
    fn partial_toml_fills_defaults() {
        let text = r#"
dry_run = false
[switching]
min_acceptable_mbps = 8.0
"#;
        let cfg = AppConfig::from_toml_str(text).expect("parse");
        assert!(!cfg.dry_run);
        assert_eq!(cfg.switching.min_acceptable_mbps, 8.0);
        assert_eq!(cfg.switching.consecutive_poor, 3);
        assert_eq!(cfg.data_budget.warn_at_pct, vec![50, 75, 90, 100]);
    }

    #[test]
    fn xdg_paths_use_env_overrides() {
        std::env::set_var("XDG_CONFIG_HOME", "/tmp/smartlink-test-config");
        std::env::set_var("XDG_DATA_HOME", "/tmp/smartlink-test-data");
        std::env::set_var("XDG_STATE_HOME", "/tmp/smartlink-test-state");
        std::env::set_var("XDG_CACHE_HOME", "/tmp/smartlink-test-cache");
        let paths = XdgPaths::resolve().expect("resolve");
        assert_eq!(
            paths.config_dir,
            PathBuf::from("/tmp/smartlink-test-config/smartlink")
        );
        assert_eq!(
            paths.data_dir,
            PathBuf::from("/tmp/smartlink-test-data/smartlink")
        );
        assert_eq!(
            paths.settings_path(),
            PathBuf::from("/tmp/smartlink-test-config/smartlink/settings.toml")
        );
        std::env::remove_var("XDG_CONFIG_HOME");
        std::env::remove_var("XDG_DATA_HOME");
        std::env::remove_var("XDG_STATE_HOME");
        std::env::remove_var("XDG_CACHE_HOME");
    }
}
