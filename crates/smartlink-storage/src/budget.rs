//! Data budget tracker with calendar-date billing cycles (clock-change resilient).

use chrono::{Datelike, Duration, NaiveDate, Utc};
use smartlink_core::DataBudgetConfig;

use crate::db::Database;
use crate::error::Result;

#[derive(Debug, Clone, PartialEq)]
pub struct BudgetStatus {
    pub connection_id: String,
    pub cycle_start: NaiveDate,
    pub cycle_end: NaiveDate,
    pub used_bytes: u64,
    pub limit_bytes: Option<u64>,
    pub used_pct: Option<f64>,
    pub remaining_bytes: Option<u64>,
    pub hard_limit: bool,
    pub blocked: bool,
    pub warnings_triggered: Vec<u8>,
    pub note: String,
}

impl Default for BudgetStatus {
    fn default() -> Self {
        Self {
            connection_id: String::new(),
            cycle_start: NaiveDate::from_ymd_opt(1970, 1, 1).unwrap(),
            cycle_end: NaiveDate::from_ymd_opt(1970, 1, 1).unwrap(),
            used_bytes: 0,
            limit_bytes: None,
            used_pct: None,
            remaining_bytes: None,
            hard_limit: false,
            blocked: false,
            warnings_triggered: Vec::new(),
            note: "Figures are measured locally on this device and may differ from ISP billing."
                .into(),
        }
    }
}

/// Tracks daily/weekly/monthly usage against warn thresholds and hard limits.
pub struct DataBudgetTracker<'a> {
    db: &'a Database,
    settings: DataBudgetConfig,
    warned: std::collections::HashMap<String, std::collections::HashSet<u8>>,
    override_active: bool,
    savings_bytes: u64,
}

impl<'a> DataBudgetTracker<'a> {
    pub fn new(db: &'a Database, settings: DataBudgetConfig) -> Self {
        let override_active = settings.emergency_override;
        Self {
            db,
            settings,
            warned: std::collections::HashMap::new(),
            override_active,
            savings_bytes: 0,
        }
    }

    pub fn set_emergency_override(&mut self, active: bool) {
        self.override_active = active;
        self.settings.emergency_override = active;
    }

    pub fn emergency_override(&self) -> bool {
        self.override_active || self.settings.emergency_override
    }

    pub fn record_usage(&self, connection_id: &str, rx_bytes: u64, tx_bytes: u64) -> Result<()> {
        // Calendar date — resilient to DST / clock jumps within a day.
        let day = Utc::now().date_naive();
        self.db.add_usage(connection_id, rx_bytes, tx_bytes, day)
    }

    pub fn record_usage_on(
        &self,
        connection_id: &str,
        rx_bytes: u64,
        tx_bytes: u64,
        day: NaiveDate,
    ) -> Result<()> {
        self.db.add_usage(connection_id, rx_bytes, tx_bytes, day)
    }

    pub fn record_limited_avoided(&mut self, bytes_avoided: u64) {
        self.savings_bytes = self.savings_bytes.saturating_add(bytes_avoided);
    }

    pub fn estimated_savings_bytes(&self) -> u64 {
        self.savings_bytes
    }

    /// Billing cycle using calendar dates (not monotonic clocks).
    pub fn billing_cycle(&self, today: NaiveDate) -> (NaiveDate, NaiveDate) {
        let reset = self.settings.billing_reset_day.clamp(1, 28) as u32;
        let start = if today.day() >= reset {
            NaiveDate::from_ymd_opt(today.year(), today.month(), reset).unwrap()
        } else {
            let first = NaiveDate::from_ymd_opt(today.year(), today.month(), 1).unwrap();
            let prev = first - Duration::days(1);
            NaiveDate::from_ymd_opt(prev.year(), prev.month(), reset).unwrap()
        };
        let next_start = if start.month() == 12 {
            NaiveDate::from_ymd_opt(start.year() + 1, 1, reset).unwrap()
        } else {
            NaiveDate::from_ymd_opt(start.year(), start.month() + 1, reset).unwrap()
        };
        let end = next_start - Duration::days(1);
        (start, end)
    }

    pub fn usage_daily(&self, connection_id: &str, day: NaiveDate) -> Result<u64> {
        let (rx, tx) = self.db.usage_for_day(connection_id, day)?;
        Ok(rx + tx)
    }

    pub fn usage_weekly(&self, connection_id: &str, today: NaiveDate) -> Result<u64> {
        let start = today - Duration::days(6);
        let (rx, tx) = self.db.usage_between(connection_id, start, today)?;
        Ok(rx + tx)
    }

    pub fn usage_monthly(&self, connection_id: &str, today: NaiveDate) -> Result<u64> {
        let (start, end) = self.billing_cycle(today);
        let (rx, tx) = self.db.usage_between(connection_id, start, end)?;
        Ok(rx + tx)
    }

    pub fn status(
        &mut self,
        connection_id: &str,
        limit_bytes: Option<u64>,
        hard_limit: bool,
        today: NaiveDate,
    ) -> Result<BudgetStatus> {
        let (start, end) = self.billing_cycle(today);
        let (rx, tx) = self.db.usage_between(connection_id, start, end)?;
        let used = rx + tx;
        let (used_pct, remaining) = match limit_bytes {
            Some(limit) if limit > 0 => {
                let pct = (used as f64 / limit as f64) * 100.0;
                (Some(pct), Some(limit.saturating_sub(used)))
            }
            _ => (None, None),
        };
        let blocked =
            hard_limit && limit_bytes.is_some_and(|l| used >= l) && !self.emergency_override();

        let mut warnings = Vec::new();
        if let Some(pct) = used_pct {
            for threshold in &self.settings.warn_at_pct {
                if pct >= f64::from(*threshold) {
                    warnings.push(*threshold);
                    let previously = self.warned.entry(connection_id.to_string()).or_default();
                    previously.insert(*threshold);
                }
            }
        }

        Ok(BudgetStatus {
            connection_id: connection_id.into(),
            cycle_start: start,
            cycle_end: end,
            used_bytes: used,
            limit_bytes,
            used_pct,
            remaining_bytes: remaining,
            hard_limit,
            blocked,
            warnings_triggered: warnings,
            note: BudgetStatus::default().note,
        })
    }

    pub fn allow_use(
        &mut self,
        connection_id: &str,
        limit_bytes: Option<u64>,
        hard_limit: bool,
        today: NaiveDate,
    ) -> Result<bool> {
        Ok(!self
            .status(connection_id, limit_bytes, hard_limit, today)?
            .blocked)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use tempfile::TempDir;

    #[test]
    fn usage_warnings_hard_limit_and_override() {
        let dir = TempDir::new().unwrap();
        let db = Database::open(dir.path().join("b.db")).unwrap();
        let settings = DataBudgetConfig {
            billing_reset_day: 1,
            warn_at_pct: vec![50, 75, 90, 100],
            ..Default::default()
        };
        let mut tracker = DataBudgetTracker::new(&db, settings);
        let limit = 1_000_000u64;
        let day = NaiveDate::from_ymd_opt(2026, 3, 15).unwrap();
        tracker
            .record_usage_on("limited-5g", 600_000, 0, day)
            .unwrap();
        let status = tracker
            .status("limited-5g", Some(limit), true, day)
            .unwrap();
        assert_eq!(status.used_bytes, 600_000);
        assert!((status.used_pct.unwrap() - 60.0).abs() < 0.01);
        assert!(status.warnings_triggered.contains(&50));
        assert!(!status.blocked);

        tracker
            .record_usage_on("limited-5g", 500_000, 0, day)
            .unwrap();
        let status = tracker
            .status("limited-5g", Some(limit), true, day)
            .unwrap();
        assert!(status.blocked);
        assert!(!tracker
            .allow_use("limited-5g", Some(limit), true, day)
            .unwrap());

        tracker.set_emergency_override(true);
        assert!(tracker
            .allow_use("limited-5g", Some(limit), true, day)
            .unwrap());
    }

    #[test]
    fn billing_cycle_reset_day_calendar() {
        let dir = TempDir::new().unwrap();
        let db = Database::open(dir.path().join("c.db")).unwrap();
        let settings = DataBudgetConfig {
            billing_reset_day: 10,
            ..Default::default()
        };
        let tracker = DataBudgetTracker::new(&db, settings);
        let (start, end) = tracker.billing_cycle(NaiveDate::from_ymd_opt(2026, 3, 5).unwrap());
        assert_eq!(start, NaiveDate::from_ymd_opt(2026, 2, 10).unwrap());
        assert_eq!(end, NaiveDate::from_ymd_opt(2026, 3, 9).unwrap());
        let (start, _) = tracker.billing_cycle(NaiveDate::from_ymd_opt(2026, 3, 10).unwrap());
        assert_eq!(start, NaiveDate::from_ymd_opt(2026, 3, 10).unwrap());
    }

    #[test]
    fn daily_weekly_monthly_and_savings() {
        let dir = TempDir::new().unwrap();
        let db = Database::open(dir.path().join("d.db")).unwrap();
        let mut tracker = DataBudgetTracker::new(&db, DataBudgetConfig::default());
        let today = NaiveDate::from_ymd_opt(2026, 3, 15).unwrap();
        tracker.record_usage_on("n1", 100, 0, today).unwrap();
        tracker
            .record_usage_on("n1", 50, 0, today - Duration::days(2))
            .unwrap();
        assert_eq!(tracker.usage_daily("n1", today).unwrap(), 100);
        assert_eq!(tracker.usage_weekly("n1", today).unwrap(), 150);
        assert_eq!(tracker.usage_monthly("n1", today).unwrap(), 150);
        tracker.record_limited_avoided(2_500_000);
        assert_eq!(tracker.estimated_savings_bytes(), 2_500_000);
    }
}
