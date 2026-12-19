import { formatBytes } from "../lib/format";

/** Persisted preferences (from `get_settings` / `set_settings`). */
export interface AppSettings {
  /** Live poll interval in milliseconds (event fallback cadence). */
  pollIntervalMs: number;
  /** Per-device daily downlink alert threshold in bytes; null = off. */
  thresholdBytesPerDay: number | null;
  /** Master switch for join/threshold alerts. */
  alertsEnabled: boolean;
}

export interface SettingsPanelProps {
  settings: AppSettings;
  onChange: (next: AppSettings) => void;
  onExport: () => void;
  exporting: boolean;
  /** Result note from the last export (path or error); null when idle. */
  exportNote: string | null;
}

const POLL_CHOICES = [1000, 1500, 3000, 5000];

/**
 * Settings screen: poll interval, usage-threshold alerts (ask 12),
 * and CSV export. Pure controlled form: values arrive via props from
 * `get_settings`, edits bubble up through `onChange` for the table
 * slice to persist via `set_settings`, export via `export_usage`.
 */
export default function SettingsPanel({ settings, onChange, onExport, exporting, exportNote }: SettingsPanelProps) {
  return (
    <div className="wumd-settings">
      <section className="mg-card wumd-panel" aria-label="Preferences">
        <h3>Preferences</h3>
        <label className="wumd-field">
          <span>Refresh every</span>
          <select
            value={settings.pollIntervalMs}
            onChange={(e) => onChange({ ...settings, pollIntervalMs: Number(e.target.value) })}
          >
            {POLL_CHOICES.map((ms) => (
              <option key={ms} value={ms}>
                {(ms / 1000).toFixed(1)} s
              </option>
            ))}
          </select>
        </label>
        <label className="wumd-field wumd-check">
          <input
            type="checkbox"
            checked={settings.alertsEnabled}
            onChange={(e) => onChange({ ...settings, alertsEnabled: e.target.checked })}
          />
          <span>Device alerts (joins, offline, thresholds)</span>
        </label>
        <label className="wumd-field">
          <span>Daily usage alert per device</span>
          <select
            value={settings.thresholdBytesPerDay === null ? "off" : String(settings.thresholdBytesPerDay)}
            disabled={!settings.alertsEnabled}
            onChange={(e) =>
              onChange({
                ...settings,
                thresholdBytesPerDay: e.target.value === "off" ? null : Number(e.target.value),
              })
            }
          >
            <option value="off">Off</option>
            {[1, 5, 10, 25, 50].map((gb) => (
              <option key={gb} value={gb * 1024 ** 3}>
                {formatBytes(gb * 1024 ** 3)} / day
              </option>
            ))}
          </select>
        </label>
      </section>
      <section className="mg-card wumd-panel" aria-label="Export usage">
        <h3>Export</h3>
        <p className="wumd-note">Download measured per-device usage as CSV (schema in tests/export-schema.md).</p>
        <button type="button" className="mg-pill wumd-btn" onClick={onExport} disabled={exporting}>
          {exporting ? "Exporting…" : "Export CSV"}
        </button>
        {exportNote && <p className="wumd-note">{exportNote}</p>}
      </section>
    </div>
  );
}
