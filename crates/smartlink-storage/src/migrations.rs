//! Schema versioning and migrations.

use rusqlite::Connection;

use crate::error::{Result, StorageError};

pub const SCHEMA_VERSION: i32 = 1;

const MIGRATION_V1: &str = r#"
CREATE TABLE IF NOT EXISTS schema_version (
    version INTEGER NOT NULL
);

CREATE TABLE IF NOT EXISTS settings_json (
    key TEXT PRIMARY KEY,
    value TEXT NOT NULL,
    updated_at TEXT NOT NULL
);

CREATE TABLE IF NOT EXISTS network_overrides (
    uuid TEXT PRIMARY KEY,
    name TEXT,
    category TEXT NOT NULL DEFAULT 'unlimited',
    priority INTEGER NOT NULL DEFAULT 100,
    auto_switch_enabled INTEGER NOT NULL DEFAULT 1,
    budget_bytes INTEGER,
    hard_limit INTEGER NOT NULL DEFAULT 0,
    extra_json TEXT NOT NULL DEFAULT '{}'
);

CREATE TABLE IF NOT EXISTS measurements (
    id INTEGER PRIMARY KEY AUTOINCREMENT,
    connection_id TEXT NOT NULL,
    interface TEXT,
    download_mbps REAL,
    upload_mbps REAL,
    latency_ms REAL,
    packet_loss_pct REAL,
    jitter_ms REAL,
    signal_strength INTEGER,
    reachability TEXT,
    bytes_consumed_by_test INTEGER DEFAULT 0,
    is_capacity_estimate INTEGER DEFAULT 0,
    sample_count INTEGER NOT NULL DEFAULT 1,
    recorded_at TEXT NOT NULL
);

CREATE TABLE IF NOT EXISTS usage_daily (
    id INTEGER PRIMARY KEY AUTOINCREMENT,
    connection_id TEXT NOT NULL,
    day TEXT NOT NULL,
    rx_bytes INTEGER NOT NULL DEFAULT 0,
    tx_bytes INTEGER NOT NULL DEFAULT 0,
    UNIQUE(connection_id, day)
);

CREATE TABLE IF NOT EXISTS switch_history (
    id INTEGER PRIMARY KEY AUTOINCREMENT,
    from_connection_id TEXT,
    to_connection_id TEXT,
    reason TEXT,
    success INTEGER,
    rolled_back INTEGER,
    dry_run INTEGER,
    detail TEXT,
    recorded_at TEXT NOT NULL
);

CREATE TABLE IF NOT EXISTS budget_state (
    connection_id TEXT PRIMARY KEY,
    cycle_start TEXT NOT NULL,
    warned_pct TEXT NOT NULL DEFAULT '[]',
    override_active INTEGER NOT NULL DEFAULT 0
);
"#;

pub fn current_version(conn: &Connection) -> Result<i32> {
    let exists: bool = conn.query_row(
        "SELECT COUNT(*) FROM sqlite_master WHERE type='table' AND name='schema_version'",
        [],
        |row| row.get::<_, i64>(0).map(|c| c > 0),
    )?;
    if !exists {
        return Ok(0);
    }
    let version: i32 = conn
        .query_row(
            "SELECT COALESCE(MAX(version), 0) FROM schema_version",
            [],
            |row| row.get(0),
        )
        .unwrap_or(0);
    Ok(version)
}

pub fn migrate(conn: &Connection) -> Result<()> {
    let mut version = current_version(conn)?;
    if version == 0 {
        conn.execute_batch(MIGRATION_V1)
            .map_err(|e| StorageError::Migration(e.to_string()))?;
        conn.execute("DELETE FROM schema_version", [])?;
        conn.execute(
            "INSERT INTO schema_version(version) VALUES (?1)",
            [SCHEMA_VERSION],
        )?;
        version = SCHEMA_VERSION;
    }
    if version > SCHEMA_VERSION {
        return Err(StorageError::Migration(format!(
            "database schema version {version} is newer than supported {SCHEMA_VERSION}"
        )));
    }
    // Future migrations: if version < N { ... }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use rusqlite::Connection;

    #[test]
    fn migrates_fresh_db() {
        let conn = Connection::open_in_memory().unwrap();
        assert_eq!(current_version(&conn).unwrap(), 0);
        migrate(&conn).unwrap();
        assert_eq!(current_version(&conn).unwrap(), SCHEMA_VERSION);
        // idempotent
        migrate(&conn).unwrap();
        assert_eq!(current_version(&conn).unwrap(), SCHEMA_VERSION);
    }
}
