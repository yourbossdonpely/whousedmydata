//! SQLite store: per-device samples + weekly/monthly rollups.
//!
//! Schema:
//! - `samples(mac, ts_unix, down_bytes, up_bytes)` — raw counter samples.
//! - `devices(mac PRIMARY KEY, name, ip, last_seen_unix)` — last-known identity.
//! - `nicknames(mac PRIMARY KEY, nickname, updated_unix)` — user nicknames.
//! - `settings(key PRIMARY KEY, value)` — app settings (restart-safe).
//! - `alerts(id, ts_unix, kind, mac, message)` — device-join/threshold alerts.
//! Rollups are computed with SQL date windows (no cron needed for MVP).
//!
//! MAC keys are matched case-insensitively in the nickname/settings/alert
//! paths (normalized to lowercase); samples keep the exact MAC string the
//! sampler reported so byte attribution never splits across spellings.

use rusqlite::{params, Connection};
use serde::{Deserialize, Serialize};
use std::collections::HashMap;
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

/// One bucketed history point (sums over `[ts_unix, ts_unix + bucket)`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct HistoryPoint {
    pub ts_unix: i64,
    pub down_bytes: u64,
    pub up_bytes: u64,
}

/// Last-known identity row for one device.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct DeviceRow {
    pub mac: String,
    pub name: String,
    pub ip: String,
    pub last_seen_unix: i64,
}

/// One stored alert (new-device join today; thresholds are a stretch).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Alert {
    pub id: i64,
    pub ts_unix: i64,
    pub kind: String,
    pub mac: String,
    pub message: String,
}

/// One per-device usage row for CSV export over a window.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ExportRow {
    pub mac: String,
    pub ip: String,
    pub name: String,
    pub down_bytes: u64,
    pub up_bytes: u64,
}

/// Normalize a MAC key for the case-insensitive paths.
fn mac_key(mac: &str) -> String {
    mac.trim().to_lowercase()
}

/// Map one bucketed-history row. A named fn (not a closure) so both
/// `history_series` branches share one `MappedRows` item fn type.
fn row_to_point(r: &rusqlite::Row<'_>) -> rusqlite::Result<HistoryPoint> {
    Ok(HistoryPoint {
        ts_unix: r.get(0)?,
        down_bytes: r.get::<_, i64>(1)?.max(0) as u64,
        up_bytes: r.get::<_, i64>(2)?.max(0) as u64,
    })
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
             CREATE INDEX IF NOT EXISTS idx_samples_mac_ts ON samples(mac, ts_unix);
             CREATE TABLE IF NOT EXISTS nicknames (
               mac TEXT PRIMARY KEY,
               nickname TEXT NOT NULL,
               updated_unix INTEGER NOT NULL DEFAULT 0
             );
             CREATE TABLE IF NOT EXISTS settings (
               key TEXT PRIMARY KEY,
               value TEXT NOT NULL DEFAULT ''
             );
             CREATE TABLE IF NOT EXISTS alerts (
               id INTEGER PRIMARY KEY AUTOINCREMENT,
               ts_unix INTEGER NOT NULL,
               kind TEXT NOT NULL,
               mac TEXT NOT NULL DEFAULT '',
               message TEXT NOT NULL
             );
             CREATE INDEX IF NOT EXISTS idx_alerts_ts ON alerts(ts_unix);",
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

    /// True when the devices table already holds `mac` (exact or lowercase).
    pub fn has_device(&self, mac: &str) -> rusqlite::Result<bool> {
        let count: i64 = self.conn.query_row(
            "SELECT COUNT(*) FROM devices WHERE mac = ?1 OR mac = ?2",
            params![mac, mac_key(mac)],
            |r| r.get(0),
        )?;
        Ok(count > 0)
    }

    /// Number of known device rows (join alerts fire only past a baseline).
    pub fn device_count(&self) -> rusqlite::Result<i64> {
        self.conn
            .query_row("SELECT COUNT(*) FROM devices", [], |r| r.get(0))
    }

    /// Last-known identity row for `mac`, if any.
    pub fn device_row(&self, mac: &str) -> rusqlite::Result<Option<DeviceRow>> {
        let mut stmt = self.conn.prepare(
            "SELECT mac, name, ip, last_seen_unix FROM devices
             WHERE mac = ?1 OR mac = ?2 LIMIT 1",
        )?;
        let mut rows = stmt.query(params![mac, mac_key(mac)])?;
        match rows.next()? {
            Some(r) => Ok(Some(DeviceRow {
                mac: r.get(0)?,
                name: r.get(1)?,
                ip: r.get(2)?,
                last_seen_unix: r.get(3)?,
            })),
            None => Ok(None),
        }
    }

    /// Set (or, with a blank nickname, clear) the user nickname for `mac`.
    /// MAC-keyed and restart-safe; returns the stored nickname if one remains.
    pub fn set_nickname(
        &self,
        mac: &str,
        nickname: &str,
        now_unix: i64,
    ) -> rusqlite::Result<Option<String>> {
        let key = mac_key(mac);
        let nick = nickname.trim();
        if nick.is_empty() {
            self.conn
                .execute("DELETE FROM nicknames WHERE mac = ?1", params![key])?;
            return Ok(None);
        }
        self.conn.execute(
            "INSERT INTO nicknames(mac, nickname, updated_unix) VALUES (?1, ?2, ?3)
             ON CONFLICT(mac) DO UPDATE SET nickname=excluded.nickname,
               updated_unix=excluded.updated_unix",
            params![key, nick, now_unix],
        )?;
        Ok(Some(nick.to_string()))
    }

    /// Nickname for `mac`, if one is set.
    pub fn nickname_for(&self, mac: &str) -> rusqlite::Result<Option<String>> {
        let mut stmt = self
            .conn
            .prepare("SELECT nickname FROM nicknames WHERE mac = ?1")?;
        let mut rows = stmt.query(params![mac_key(mac)])?;
        match rows.next()? {
            Some(r) => Ok(Some(r.get(0)?)),
            None => Ok(None),
        }
    }

    /// Nicknames for a batch of MACs, keyed by the MAC string as passed in.
    pub fn nicknames_for(&self, macs: &[String]) -> rusqlite::Result<HashMap<String, String>> {
        let mut out = HashMap::new();
        if macs.is_empty() {
            return Ok(out);
        }
        let placeholders = macs.iter().map(|_| "?").collect::<Vec<_>>().join(",");
        let sql = format!("SELECT mac, nickname FROM nicknames WHERE mac IN ({placeholders})");
        let mut stmt = self.conn.prepare(&sql)?;
        let keys: Vec<String> = macs.iter().map(|m| mac_key(m)).collect();
        let params: Vec<&dyn rusqlite::ToSql> =
            keys.iter().map(|k| k as &dyn rusqlite::ToSql).collect();
        let rows = stmt.query_map(params.as_slice(), |r| {
            Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?))
        })?;
        let by_key: HashMap<String, String> = rows.collect::<rusqlite::Result<_>>()?;
        for mac in macs {
            if let Some(nick) = by_key.get(&mac_key(mac)) {
                out.insert(mac.clone(), nick.clone());
            }
        }
        Ok(out)
    }

    /// Upsert one setting key.
    pub fn set_setting(&self, key: &str, value: &str) -> rusqlite::Result<()> {
        self.conn.execute(
            "INSERT INTO settings(key, value) VALUES (?1, ?2)
             ON CONFLICT(key) DO UPDATE SET value=excluded.value",
            params![key.trim(), value],
        )?;
        Ok(())
    }

    /// One setting value, if set.
    pub fn setting(&self, key: &str) -> rusqlite::Result<Option<String>> {
        let mut stmt = self.conn.prepare("SELECT value FROM settings WHERE key = ?1")?;
        let mut rows = stmt.query(params![key.trim()])?;
        match rows.next()? {
            Some(r) => Ok(Some(r.get(0)?)),
            None => Ok(None),
        }
    }

    /// All settings as key -> value.
    pub fn all_settings(&self) -> rusqlite::Result<HashMap<String, String>> {
        let mut stmt = self.conn.prepare("SELECT key, value FROM settings")?;
        let rows = stmt.query_map([], |r| Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?)))?;
        rows.collect()
    }

    /// Record an alert; returns the row id.
    pub fn record_alert(
        &self,
        ts_unix: i64,
        kind: &str,
        mac: &str,
        message: &str,
    ) -> rusqlite::Result<i64> {
        self.conn.execute(
            "INSERT INTO alerts(ts_unix, kind, mac, message) VALUES (?1, ?2, ?3, ?4)",
            params![ts_unix, kind.trim(), mac, message],
        )?;
        Ok(self.conn.last_insert_rowid())
    }

    /// Newest-first alerts, at most `limit` rows (`limit` <= 0 means 50).
    pub fn list_alerts(&self, limit: i64) -> rusqlite::Result<Vec<Alert>> {
        let limit = if limit <= 0 { 50 } else { limit.min(500) };
        let mut stmt = self.conn.prepare(
            "SELECT id, ts_unix, kind, mac, message FROM alerts
             ORDER BY ts_unix DESC, id DESC LIMIT ?1",
        )?;
        let rows = stmt.query_map(params![limit], |r| {
            Ok(Alert {
                id: r.get(0)?,
                ts_unix: r.get(1)?,
                kind: r.get(2)?,
                mac: r.get(3)?,
                message: r.get(4)?,
            })
        })?;
        rows.collect()
    }

    /// Bucketed history series over `[since_unix, until_unix)`. `mac=None`
    /// sums the whole network. `bucket_secs` is clamped to >= 60 s.
    /// Buckets with no samples are omitted (gaps, not zeros).
    pub fn history_series(
        &self,
        mac: Option<&str>,
        bucket_secs: i64,
        since_unix: i64,
        until_unix: i64,
    ) -> rusqlite::Result<Vec<HistoryPoint>> {
        let bucket = bucket_secs.max(60);
        let (sql, mac_param): (String, _) = match mac {
            Some(m) => (
                "SELECT (ts_unix / ?1) * ?1, COALESCE(SUM(down_bytes),0),
                        COALESCE(SUM(up_bytes),0)
                 FROM samples WHERE mac = ?2 AND ts_unix >= ?3 AND ts_unix < ?4
                 GROUP BY 1 ORDER BY 1"
                    .to_string(),
                Some(m.to_string()),
            ),
            None => (
                "SELECT (ts_unix / ?1) * ?1, COALESCE(SUM(down_bytes),0),
                        COALESCE(SUM(up_bytes),0)
                 FROM samples WHERE ts_unix >= ?2 AND ts_unix < ?3
                 GROUP BY 1 ORDER BY 1"
                    .to_string(),
                None,
            ),
        };
        let mut stmt = self.conn.prepare(&sql)?;
        match mac_param {
            Some(m) => {
                let rows = stmt.query_map(params![bucket, m, since_unix, until_unix], row_to_point)?;
                rows.collect()
            }
            None => {
                let rows = stmt.query_map(params![bucket, since_unix, until_unix], row_to_point)?;
                rows.collect()
            }
        }
    }

    /// Whole-network totals since `since_unix` (all measured samples).
    pub fn network_totals_since(&self, since_unix: i64) -> rusqlite::Result<UsageTotals> {
        let mut stmt = self.conn.prepare(
            "SELECT COALESCE(SUM(down_bytes),0), COALESCE(SUM(up_bytes),0), COUNT(*)
             FROM samples WHERE ts_unix >= ?1",
        )?;
        let (down, up, count): (i64, i64, i64) =
            stmt.query_row(params![since_unix], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)))?;
        Ok(UsageTotals {
            mac: "network".to_string(),
            down_bytes: down.max(0) as u64,
            up_bytes: up.max(0) as u64,
            sample_count: count.max(0) as u64,
        })
    }

    /// Top talkers since `since_unix`, ordered by down+up bytes desc.
    pub fn top_talkers(&self, since_unix: i64, limit: i64) -> rusqlite::Result<Vec<UsageTotals>> {
        let limit = if limit <= 0 { 5 } else { limit.min(100) };
        let mut stmt = self.conn.prepare(
            "SELECT mac, COALESCE(SUM(down_bytes),0), COALESCE(SUM(up_bytes),0),
                    COUNT(*) FROM samples WHERE ts_unix >= ?1
             GROUP BY mac ORDER BY SUM(down_bytes) + SUM(up_bytes) DESC LIMIT ?2",
        )?;
        let rows = stmt.query_map(params![since_unix, limit], |r| {
            Ok(UsageTotals {
                mac: r.get(0)?,
                down_bytes: r.get::<_, i64>(1)?.max(0) as u64,
                up_bytes: r.get::<_, i64>(2)?.max(0) as u64,
                sample_count: r.get::<_, i64>(3)?.max(0) as u64,
            })
        })?;
        rows.collect()
    }

    /// Per-device usage rows with last-known identity over a window, for
    /// CSV export. Ordered by down+up bytes desc.
    pub fn export_rows(&self, since_unix: i64, until_unix: i64) -> rusqlite::Result<Vec<ExportRow>> {
        let mut stmt = self.conn.prepare(
            "SELECT s.mac, COALESCE(d.ip, ''), COALESCE(d.name, ''),
                    COALESCE(SUM(s.down_bytes), 0), COALESCE(SUM(s.up_bytes), 0)
             FROM samples s LEFT JOIN devices d
               ON d.mac = s.mac
             WHERE s.ts_unix >= ?1 AND s.ts_unix < ?2
             GROUP BY s.mac ORDER BY SUM(s.down_bytes) + SUM(s.up_bytes) DESC",
        )?;
        let rows = stmt.query_map(params![since_unix, until_unix], |r| {
            Ok(ExportRow {
                mac: r.get(0)?,
                ip: r.get(1)?,
                name: r.get(2)?,
                down_bytes: r.get::<_, i64>(3)?.max(0) as u64,
                up_bytes: r.get::<_, i64>(4)?.max(0) as u64,
            })
        })?;
        rows.collect()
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

    #[test]
    fn nickname_round_trip_case_insensitive_and_clear() {
        let db = Store::open_in_memory().unwrap();
        assert_eq!(db.nickname_for("aa:bb:cc:00:11:22").unwrap(), None);
        let stored = db
            .set_nickname("AA:BB:CC:00:11:22", "  Kid iPad  ", 100)
            .unwrap();
        assert_eq!(stored.as_deref(), Some("Kid iPad"));
        assert_eq!(
            db.nickname_for("aa:bb:cc:00:11:22").unwrap().as_deref(),
            Some("Kid iPad")
        );
        let batch = db
            .nicknames_for(&["aa:bb:cc:00:11:22".to_string(), "00:11:22:33:44:55".to_string()])
            .unwrap();
        assert_eq!(batch.len(), 1);
        assert_eq!(batch["aa:bb:cc:00:11:22"], "Kid iPad");
        // Blank nickname clears the row.
        assert_eq!(db.set_nickname("aa:bb:cc:00:11:22", "   ", 101).unwrap(), None);
        assert_eq!(db.nickname_for("aa:bb:cc:00:11:22").unwrap(), None);
    }

    #[test]
    fn nickname_survives_reopen_restart() {
        let dir = std::env::temp_dir().join(format!(
            "wumd-nick-{}-{}.db",
            std::process::id(),
            chrono::Utc::now().timestamp_nanos_opt().unwrap_or(0)
        ));
        {
            let db = Store::open(&dir).unwrap();
            db.set_nickname("aa:bb:cc:00:11:22", "Shop PC", 200).unwrap();
            db.set_setting("poll_ms", "1500").unwrap();
        }
        {
            let db = Store::open(&dir).unwrap();
            assert_eq!(
                db.nickname_for("aa:bb:cc:00:11:22").unwrap().as_deref(),
                Some("Shop PC")
            );
            assert_eq!(db.setting("poll_ms").unwrap().as_deref(), Some("1500"));
        }
        let _ = std::fs::remove_file(&dir);
    }

    #[test]
    fn settings_round_trip() {
        let db = Store::open_in_memory().unwrap();
        assert_eq!(db.setting("missing").unwrap(), None);
        db.set_setting("poll_ms", "1500").unwrap();
        db.set_setting("poll_ms", "2000").unwrap();
        db.set_setting("theme", "glass").unwrap();
        assert_eq!(db.setting("poll_ms").unwrap().as_deref(), Some("2000"));
        let all = db.all_settings().unwrap();
        assert_eq!(all.len(), 2);
        assert_eq!(all["theme"], "glass");
    }

    #[test]
    fn has_device_and_row() {
        let db = Store::open_in_memory().unwrap();
        assert!(!db.has_device("aa:bb").unwrap());
        assert_eq!(db.device_row("aa:bb").unwrap(), None);
        assert_eq!(db.device_count().unwrap(), 0);
        db.upsert_device("aa:bb", "Laptop", "192.168.1.2", 123).unwrap();
        assert_eq!(db.device_count().unwrap(), 1);
        assert!(db.has_device("aa:bb").unwrap());
        assert!(db.has_device("AA:BB").unwrap());
        let row = db.device_row("aa:bb").unwrap().unwrap();
        assert_eq!(row.ip, "192.168.1.2");
        assert_eq!(row.last_seen_unix, 123);
    }

    #[test]
    fn alerts_newest_first_with_limit() {
        let db = Store::open_in_memory().unwrap();
        assert!(db.list_alerts(10).unwrap().is_empty());
        db.record_alert(100, "device-join", "aa:1", "first").unwrap();
        db.record_alert(300, "device-join", "aa:3", "third").unwrap();
        db.record_alert(200, "device-join", "aa:2", "second").unwrap();
        let all = db.list_alerts(10).unwrap();
        assert_eq!(all.len(), 3);
        assert_eq!(all[0].ts_unix, 300);
        assert_eq!(all[2].ts_unix, 100);
        let one = db.list_alerts(1).unwrap();
        assert_eq!(one.len(), 1);
        assert_eq!(one[0].message, "third");
    }

    #[test]
    fn history_buckets_sum_and_omit_gaps() {
        let db = Store::open_in_memory().unwrap();
        // Two samples in bucket 1000..1060, one in 1060..1120 (bucket 60).
        db.record_sample("aa:bb", 1005, 100, 10).unwrap();
        db.record_sample("aa:bb", 1010, 50, 5).unwrap();
        db.record_sample("aa:bb", 1070, 1000, 100).unwrap();
        let series = db.history_series(Some("aa:bb"), 60, 1000, 2000).unwrap();
        assert_eq!(series.len(), 2);
        assert_eq!(
            series[0],
            HistoryPoint {
                ts_unix: 960, // 1005/60*60 floors to the 60 s grid
                down_bytes: 150,
                up_bytes: 15,
            }
        );
        assert_eq!(series[1].down_bytes, 1000);
        // Other MACs don't leak in; network sums everything.
        db.record_sample("cc:dd", 1005, 7, 1).unwrap();
        assert_eq!(db.history_series(Some("aa:bb"), 60, 1000, 2000).unwrap().len(), 2);
        let net = db.history_series(None, 60, 1000, 2000).unwrap();
        assert_eq!(net[0].down_bytes, 157);
        // Empty window yields no points (the UI renders the empty state).
        assert!(db.history_series(Some("aa:bb"), 60, 5000, 6000).unwrap().is_empty());
    }

    #[test]
    fn network_totals_top_talkers_and_export() {
        let db = Store::open_in_memory().unwrap();
        db.upsert_device("aa:1", "Big", "192.168.1.11", 10).unwrap();
        db.upsert_device("aa:2", "Small", "192.168.1.12", 10).unwrap();
        db.record_sample("aa:1", 100, 1000, 100).unwrap();
        db.record_sample("aa:1", 200, 500, 50).unwrap();
        db.record_sample("aa:2", 150, 100, 10).unwrap();
        let net = db.network_totals_since(0).unwrap();
        assert_eq!(net.down_bytes, 1600);
        assert_eq!(net.up_bytes, 160);
        assert_eq!(net.sample_count, 3);
        let top = db.top_talkers(0, 5).unwrap();
        assert_eq!(top.len(), 2);
        assert_eq!(top[0].mac, "aa:1");
        assert_eq!(top[0].down_bytes, 1500);
        let rows = db.export_rows(0, 1000).unwrap();
        assert_eq!(rows.len(), 2);
        assert_eq!(rows[0].mac, "aa:1");
        assert_eq!(rows[0].ip, "192.168.1.11");
        assert_eq!(rows[0].name, "Big");
        assert!(db.export_rows(5000, 6000).unwrap().is_empty());
    }
}
