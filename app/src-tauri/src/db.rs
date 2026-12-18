//! SQLite store: per-device samples + weekly/monthly rollups.
//!
//! Schema:
//! - `samples(mac, ts_unix, down_bytes, up_bytes)` — raw counter samples.
//! - `devices(mac PRIMARY KEY, name, ip, last_seen_unix)` — last-known identity.
//! Rollups are computed with SQL date windows (no cron needed for MVP).

use rusqlite::{params, Connection};
use serde::{Deserialize, Serialize};
use std::path::Path;

/// Usage totals over a window.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct UsageTotals {
    pub mac: String,
    pub down_bytes: u64,
    pub up_bytes: u64,
    pub sample_count: u64,
}

/// Weekly + monthly totals for one device.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct DeviceRollups {
    pub mac: String,
    pub weekly: UsageTotals,
    pub monthly: UsageTotals,
}

pub struct Store {
    conn: Connection,
}

impl Store {
    pub fn open(path: &Path) -> rusqlite::Result<Self> {
        let conn = Connection::open(path)?;
        let store = Self { conn };
        store.migrate()?;
        Ok(store)
    }

    pub fn open_in_memory() -> rusqlite::Result<Self> {
        let conn = Connection::open_in_memory()?;
        let store = Self { conn };
        store.migrate()?;
        Ok(store)
    }

    fn migrate(&self) -> rusqlite::Result<()> {
        self.conn.execute_batch(
            "CREATE TABLE IF NOT EXISTS devices (
               mac TEXT PRIMARY KEY,
               name TEXT NOT NULL DEFAULT '',
               ip TEXT NOT NULL DEFAULT '',
               last_seen_unix INTEGER NOT NULL DEFAULT 0
             );
             CREATE TABLE IF NOT EXISTS samples (
               id INTEGER PRIMARY KEY AUTOINCREMENT,
               mac TEXT NOT NULL,
               ts_unix INTEGER NOT NULL,
               down_bytes INTEGER NOT NULL,
               up_bytes INTEGER NOT NULL
             );
             CREATE INDEX IF NOT EXISTS idx_samples_mac_ts ON samples(mac, ts_unix);",
        )
    }

    /// Upsert last-known device identity.
    pub fn upsert_device(&self, mac: &str, name: &str, ip: &str, now_unix: i64) -> rusqlite::Result<()> {
        self.conn.execute(
            "INSERT INTO devices(mac, name, ip, last_seen_unix) VALUES (?1, ?2, ?3, ?4)
             ON CONFLICT(mac) DO UPDATE SET name=excluded.name, ip=excluded.ip,
               last_seen_unix=excluded.last_seen_unix",
            params![mac, name, ip, now_unix],
        )?;
        Ok(())
    }

    /// Record one counter sample (delta bytes since last sample).
    pub fn record_sample(
        &self,
        mac: &str,
        ts_unix: i64,
        down_bytes: u64,
        up_bytes: u64,
    ) -> rusqlite::Result<()> {
        self.conn.execute(
            "INSERT INTO samples(mac, ts_unix, down_bytes, up_bytes) VALUES (?1, ?2, ?3, ?4)",
            params![mac, ts_unix, down_bytes as i64, up_bytes as i64],
        )?;
        Ok(())
    }

    /// Sum samples for `mac` newer than `since_unix`.
    pub fn totals_since(&self, mac: &str, since_unix: i64) -> rusqlite::Result<UsageTotals> {
        let mut stmt = self.conn.prepare(
            "SELECT COALESCE(SUM(down_bytes),0), COALESCE(SUM(up_bytes),0), COUNT(*)
             FROM samples WHERE mac = ?1 AND ts_unix >= ?2",
        )?;
        let (down, up, count): (i64, i64, i64) =
            stmt.query_row(params![mac, since_unix], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)))?;
        Ok(UsageTotals {
            mac: mac.to_string(),
            down_bytes: down.max(0) as u64,
            up_bytes: up.max(0) as u64,
            sample_count: count.max(0) as u64,
        })
    }

    /// Weekly (7d) + monthly (30d) rollups for one device.
    pub fn rollups(&self, mac: &str, now_unix: i64) -> rusqlite::Result<DeviceRollups> {
        const DAY: i64 = 86_400;
        Ok(DeviceRollups {
            mac: mac.to_string(),
            weekly: self.totals_since(mac, now_unix - 7 * DAY)?,
            monthly: self.totals_since(mac, now_unix - 30 * DAY)?,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rollups_window_correctly() {
        let db = Store::open_in_memory().unwrap();
        let now = 1_800_000_000i64;
        let day = 86_400i64;
        db.record_sample("aa:bb", now - 2 * day, 100, 10).unwrap();
        db.record_sample("aa:bb", now - 10 * day, 1000, 100).unwrap();
        db.record_sample("aa:bb", now - 40 * day, 9999, 999).unwrap();
        let r = db.rollups("aa:bb", now).unwrap();
        assert_eq!(r.weekly.down_bytes, 100);
        assert_eq!(r.weekly.sample_count, 1);
        assert_eq!(r.monthly.down_bytes, 1100);
        assert_eq!(r.monthly.sample_count, 2);
    }

    #[test]
    fn upsert_and_empty_totals() {
        let db = Store::open_in_memory().unwrap();
        db.upsert_device("aa:bb", "Laptop", "192.168.1.2", 123).unwrap();
        let t = db.totals_since("aa:bb", 0).unwrap();
        assert_eq!(t.down_bytes, 0);
        assert_eq!(t.sample_count, 0);
    }
}
