//! SQLite store with batched measurement writes.

use std::path::{Path, PathBuf};

use chrono::{DateTime, NaiveDate, Utc};
use rusqlite::{params, Connection, OptionalExtension};
use serde_json::Value;
use smartlink_core::{ConnectionCategory, NetworkMeasurement, SwitchEvent, XdgPaths};
use uuid::Uuid;

use crate::error::{Result, StorageError};
use crate::migrations;

#[derive(Debug, Clone)]
pub struct NetworkOverride {
    pub uuid: Uuid,
    pub name: Option<String>,
    pub category: ConnectionCategory,
    pub priority: i32,
    pub auto_switch_enabled: bool,
    pub budget_bytes: Option<u64>,
    pub hard_limit: bool,
    pub extra_json: Value,
}

/// Persistent SmartLink database.
pub struct Database {
    path: PathBuf,
}

impl Database {
    pub fn open(path: impl AsRef<Path>) -> Result<Self> {
        let path = path.as_ref().to_path_buf();
        if let Some(parent) = path.parent() {
            std::fs::create_dir_all(parent)?;
        }
        let db = Self { path };
        db.with_conn(|conn| {
            conn.execute_batch("PRAGMA foreign_keys = ON;")?;
            migrations::migrate(conn)?;
            Ok(())
        })?;
        Ok(db)
    }

    /// Open using the XDG data directory (`smartlink.db`).
    pub fn open_xdg() -> Result<Self> {
        let paths = XdgPaths::resolve().map_err(|e| StorageError::Migration(e.to_string()))?;
        paths
            .ensure_dirs()
            .map_err(|e| StorageError::Migration(e.to_string()))?;
        Self::open(paths.database_path())
    }

    pub fn path(&self) -> &Path {
        &self.path
    }

    pub fn with_conn<T>(&self, f: impl FnOnce(&Connection) -> Result<T>) -> Result<T> {
        let conn = Connection::open(&self.path)?;
        conn.execute_batch("PRAGMA foreign_keys = ON;")?;
        f(&conn)
    }

    // --- settings_json ---

    pub fn save_settings_json(&self, key: &str, value: &Value) -> Result<()> {
        let now = Utc::now().to_rfc3339();
        let payload = serde_json::to_string(value)?;
        self.with_conn(|conn| {
            conn.execute(
                r#"
                INSERT INTO settings_json(key, value, updated_at) VALUES(?1, ?2, ?3)
                ON CONFLICT(key) DO UPDATE SET value=excluded.value, updated_at=excluded.updated_at
                "#,
                params![key, payload, now],
            )?;
            Ok(())
        })
    }

    pub fn load_settings_json(&self, key: &str) -> Result<Option<Value>> {
        self.with_conn(|conn| {
            let row: Option<String> = conn
                .query_row(
                    "SELECT value FROM settings_json WHERE key=?1",
                    params![key],
                    |r| r.get(0),
                )
                .optional()?;
            match row {
                Some(s) => Ok(Some(serde_json::from_str(&s)?)),
                None => Ok(None),
            }
        })
    }

    // --- network_overrides ---

    pub fn upsert_network_override(&self, ov: &NetworkOverride) -> Result<()> {
        let extra = serde_json::to_string(&ov.extra_json)?;
        let category = serde_json::to_value(ov.category)?
            .as_str()
            .unwrap_or("unlimited")
            .to_string();
        self.with_conn(|conn| {
            conn.execute(
                r#"
                INSERT INTO network_overrides(
                    uuid, name, category, priority, auto_switch_enabled,
                    budget_bytes, hard_limit, extra_json
                ) VALUES(?1,?2,?3,?4,?5,?6,?7,?8)
                ON CONFLICT(uuid) DO UPDATE SET
                    name=excluded.name,
                    category=excluded.category,
                    priority=excluded.priority,
                    auto_switch_enabled=excluded.auto_switch_enabled,
                    budget_bytes=excluded.budget_bytes,
                    hard_limit=excluded.hard_limit,
                    extra_json=excluded.extra_json
                "#,
                params![
                    ov.uuid.to_string(),
                    ov.name,
                    category,
                    ov.priority,
                    ov.auto_switch_enabled as i32,
                    ov.budget_bytes.map(|b| b as i64),
                    ov.hard_limit as i32,
                    extra,
                ],
            )?;
            Ok(())
        })
    }

    pub fn list_network_overrides(&self) -> Result<Vec<NetworkOverride>> {
        self.with_conn(|conn| {
            let mut stmt = conn.prepare("SELECT uuid, name, category, priority, auto_switch_enabled, budget_bytes, hard_limit, extra_json FROM network_overrides")?;
            let rows = stmt.query_map([], |row| {
                Ok((
                    row.get::<_, String>(0)?,
                    row.get::<_, Option<String>>(1)?,
                    row.get::<_, String>(2)?,
                    row.get::<_, i32>(3)?,
                    row.get::<_, i32>(4)?,
                    row.get::<_, Option<i64>>(5)?,
                    row.get::<_, i32>(6)?,
                    row.get::<_, String>(7)?,
                ))
            })?;
            let mut out = Vec::new();
            for row in rows {
                let (uuid_s, name, category_s, priority, auto, budget, hard, extra_s) = row?;
                let uuid = Uuid::parse_str(&uuid_s)
                    .map_err(|e| rusqlite::Error::ToSqlConversionFailure(Box::new(e)))?;
                let category: ConnectionCategory =
                    serde_json::from_value(Value::String(category_s)).unwrap_or_default();
                let extra: Value = serde_json::from_str(&extra_s).unwrap_or(Value::Object(Default::default()));
                out.push(NetworkOverride {
                    uuid,
                    name,
                    category,
                    priority,
                    auto_switch_enabled: auto != 0,
                    budget_bytes: budget.map(|b| b as u64),
                    hard_limit: hard != 0,
                    extra_json: extra,
                });
            }
            Ok(out)
        })
    }

    // --- measurements (batched) ---

    pub fn add_measurement(&self, m: &NetworkMeasurement) -> Result<()> {
        self.add_measurements(std::slice::from_ref(m))
    }

    /// Batched write for aggregated measurement samples.
    pub fn add_measurements(&self, batch: &[NetworkMeasurement]) -> Result<()> {
        if batch.is_empty() {
            return Ok(());
        }
        self.with_conn(|conn| {
            let tx = conn.unchecked_transaction()?;
            {
                let mut stmt = tx.prepare(
                    r#"
                    INSERT INTO measurements(
                        connection_id, interface, download_mbps, upload_mbps, latency_ms,
                        packet_loss_pct, jitter_ms, signal_strength, reachability,
                        bytes_consumed_by_test, is_capacity_estimate, sample_count, recorded_at
                    ) VALUES(?1,?2,?3,?4,?5,?6,?7,?8,?9,?10,?11,1,?12)
                    "#,
                )?;
                for m in batch {
                    let reach = serde_json::to_value(m.reachability)?
                        .as_str()
                        .unwrap_or("unknown")
                        .to_string();
                    stmt.execute(params![
                        m.connection_id.to_string(),
                        m.interface,
                        m.download_mbps,
                        m.upload_mbps,
                        m.latency_ms,
                        m.packet_loss_pct,
                        m.jitter_ms,
                        m.signal_strength.map(|s| s as i32),
                        reach,
                        m.bytes_consumed_by_test as i64,
                        m.is_capacity_estimate as i32,
                        m.timestamp.to_rfc3339(),
                    ])?;
                }
            }
            tx.commit()?;
            Ok(())
        })
    }

    pub fn recent_measurements(
        &self,
        connection_id: &Uuid,
        limit: usize,
    ) -> Result<Vec<NetworkMeasurement>> {
        self.with_conn(|conn| {
            let mut stmt = conn.prepare(
                r#"
                SELECT connection_id, interface, download_mbps, upload_mbps, latency_ms,
                       packet_loss_pct, jitter_ms, signal_strength, reachability,
                       bytes_consumed_by_test, is_capacity_estimate, recorded_at
                FROM measurements WHERE connection_id=?1
                ORDER BY id DESC LIMIT ?2
                "#,
            )?;
            let rows = stmt.query_map(params![connection_id.to_string(), limit as i64], |row| {
                let cid: String = row.get(0)?;
                let recorded: String = row.get(11)?;
                Ok((
                    cid,
                    row.get::<_, Option<String>>(1)?,
                    row.get::<_, Option<f64>>(2)?,
                    row.get::<_, Option<f64>>(3)?,
                    row.get::<_, Option<f64>>(4)?,
                    row.get::<_, Option<f64>>(5)?,
                    row.get::<_, Option<f64>>(6)?,
                    row.get::<_, Option<i32>>(7)?,
                    row.get::<_, Option<String>>(8)?,
                    row.get::<_, i64>(9)?,
                    row.get::<_, i32>(10)?,
                    recorded,
                ))
            })?;
            let mut out = Vec::new();
            for row in rows {
                let (cid, iface, down, up, lat, loss, jit, sig, reach, bytes, cap, recorded) = row?;
                let uuid = Uuid::parse_str(&cid).unwrap_or(Uuid::nil());
                let mut m = NetworkMeasurement::new(uuid);
                m.interface = iface;
                m.download_mbps = down;
                m.upload_mbps = up;
                m.latency_ms = lat;
                m.packet_loss_pct = loss;
                m.jitter_ms = jit;
                m.signal_strength = sig.map(|s| s as u8);
                if let Some(r) = reach {
                    m.reachability = serde_json::from_value(Value::String(r)).unwrap_or_default();
                }
                m.bytes_consumed_by_test = bytes as u64;
                m.is_capacity_estimate = cap != 0;
                if let Ok(ts) = DateTime::parse_from_rfc3339(&recorded) {
                    m.timestamp = ts.with_timezone(&Utc);
                }
                out.push(m);
            }
            Ok(out)
        })
    }

    // --- usage_daily ---

    pub fn add_usage(
        &self,
        connection_id: &str,
        rx_bytes: u64,
        tx_bytes: u64,
        day: NaiveDate,
    ) -> Result<()> {
        self.with_conn(|conn| {
            conn.execute(
                r#"
                INSERT INTO usage_daily(connection_id, day, rx_bytes, tx_bytes)
                VALUES(?1,?2,?3,?4)
                ON CONFLICT(connection_id, day) DO UPDATE SET
                    rx_bytes = usage_daily.rx_bytes + excluded.rx_bytes,
                    tx_bytes = usage_daily.tx_bytes + excluded.tx_bytes
                "#,
                params![
                    connection_id,
                    day.to_string(),
                    rx_bytes as i64,
                    tx_bytes as i64
                ],
            )?;
            Ok(())
        })
    }

    pub fn usage_for_day(&self, connection_id: &str, day: NaiveDate) -> Result<(u64, u64)> {
        self.with_conn(|conn| {
            let row: Option<(i64, i64)> = conn
                .query_row(
                    "SELECT rx_bytes, tx_bytes FROM usage_daily WHERE connection_id=?1 AND day=?2",
                    params![connection_id, day.to_string()],
                    |r| Ok((r.get(0)?, r.get(1)?)),
                )
                .optional()?;
            Ok(row.map(|(rx, tx)| (rx as u64, tx as u64)).unwrap_or((0, 0)))
        })
    }

    pub fn usage_between(
        &self,
        connection_id: &str,
        start: NaiveDate,
        end: NaiveDate,
    ) -> Result<(u64, u64)> {
        self.with_conn(|conn| {
            let (rx, tx): (i64, i64) = conn.query_row(
                r#"
                SELECT COALESCE(SUM(rx_bytes),0), COALESCE(SUM(tx_bytes),0)
                FROM usage_daily
                WHERE connection_id=?1 AND day >= ?2 AND day <= ?3
                "#,
                params![connection_id, start.to_string(), end.to_string()],
                |r| Ok((r.get(0)?, r.get(1)?)),
            )?;
            Ok((rx as u64, tx as u64))
        })
    }

    // --- switch_history ---

    pub fn add_switch_event(&self, event: &SwitchEvent) -> Result<()> {
        self.with_conn(|conn| {
            let reason = serde_json::to_value(event.reason)?
                .as_str()
                .unwrap_or("manual")
                .to_string();
            conn.execute(
                r#"
                INSERT INTO switch_history(
                    from_connection_id, to_connection_id, reason, success,
                    rolled_back, dry_run, detail, recorded_at
                ) VALUES(?1,?2,?3,?4,?5,?6,?7,?8)
                "#,
                params![
                    event.from_connection_id.map(|u| u.to_string()),
                    event.to_connection_id.map(|u| u.to_string()),
                    reason,
                    event.success as i32,
                    event.rolled_back as i32,
                    event.dry_run as i32,
                    event.detail,
                    event.timestamp.to_rfc3339(),
                ],
            )?;
            Ok(())
        })
    }

    pub fn list_switch_history(&self, limit: usize) -> Result<Vec<SwitchEvent>> {
        self.with_conn(|conn| {
            let mut stmt = conn.prepare(
                r#"
                SELECT from_connection_id, to_connection_id, reason, success,
                       rolled_back, dry_run, detail, recorded_at
                FROM switch_history ORDER BY id DESC LIMIT ?1
                "#,
            )?;
            let rows = stmt.query_map(params![limit as i64], |row| {
                Ok((
                    row.get::<_, Option<String>>(0)?,
                    row.get::<_, Option<String>>(1)?,
                    row.get::<_, String>(2)?,
                    row.get::<_, i32>(3)?,
                    row.get::<_, i32>(4)?,
                    row.get::<_, i32>(5)?,
                    row.get::<_, String>(6)?,
                    row.get::<_, String>(7)?,
                ))
            })?;
            let mut out = Vec::new();
            for row in rows {
                let (from, to, reason_s, success, rolled, dry, detail, recorded) = row?;
                let reason = serde_json::from_value(Value::String(reason_s))
                    .unwrap_or(smartlink_core::SwitchReason::Manual);
                let mut event = SwitchEvent::new(
                    from.and_then(|s| Uuid::parse_str(&s).ok()),
                    to.and_then(|s| Uuid::parse_str(&s).ok()),
                    reason,
                    success != 0,
                );
                event.rolled_back = rolled != 0;
                event.dry_run = dry != 0;
                event.detail = detail;
                if let Ok(ts) = DateTime::parse_from_rfc3339(&recorded) {
                    event.timestamp = ts.with_timezone(&Utc);
                }
                out.push(event);
            }
            Ok(out)
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use smartlink_core::ReachabilityState;
    use tempfile::TempDir;

    #[test]
    fn settings_overrides_measurements_usage() {
        let dir = TempDir::new().unwrap();
        let db = Database::open(dir.path().join("t.db")).unwrap();
        db.save_settings_json("app", &serde_json::json!({"dry_run": true}))
            .unwrap();
        let loaded = db.load_settings_json("app").unwrap().unwrap();
        assert_eq!(loaded["dry_run"], true);

        let id = Uuid::new_v4();
        db.upsert_network_override(&NetworkOverride {
            uuid: id,
            name: Some("Limited 5G".into()),
            category: ConnectionCategory::Limited,
            priority: 90,
            auto_switch_enabled: true,
            budget_bytes: Some(1_000_000),
            hard_limit: true,
            extra_json: serde_json::json!({}),
        })
        .unwrap();
        assert_eq!(db.list_network_overrides().unwrap().len(), 1);

        let mut batch = Vec::new();
        for speed in [10.0, 12.0, 8.0] {
            let mut m = NetworkMeasurement::new(id);
            m.download_mbps = Some(speed);
            m.reachability = ReachabilityState::Ok;
            m.is_capacity_estimate = true;
            batch.push(m);
        }
        db.add_measurements(&batch).unwrap();
        assert_eq!(db.recent_measurements(&id, 10).unwrap().len(), 3);

        let day = NaiveDate::from_ymd_opt(2026, 3, 15).unwrap();
        db.add_usage(&id.to_string(), 100, 50, day).unwrap();
        db.add_usage(&id.to_string(), 25, 5, day).unwrap();
        assert_eq!(db.usage_for_day(&id.to_string(), day).unwrap(), (125, 55));
    }
}
