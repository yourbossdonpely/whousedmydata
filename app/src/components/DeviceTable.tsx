import { useState } from "react";
import { formatMac } from "../lib/format";
import { bandTitle, hostnameSourceLabel, type UiDevice } from "../lib/tauri";
import RateCell from "./RateCell";

/**
 * Relative last-seen label. Online rows read "now"; offline rows count back
 * from the backend's RFC 3339 `last_seen`.
 */
export function formatLastSeen(lastSeen: string | undefined, online: boolean): string {
  if (online) return "now";
  if (!lastSeen) return "—";
  const t = Date.parse(lastSeen);
  if (Number.isNaN(t)) return "—";
  const s = Math.max(0, Math.round((Date.now() - t) / 1000));
  if (s < 60) return `${s}s ago`;
  const m = Math.floor(s / 60);
  if (m < 60) return `${m}m ago`;
  const h = Math.floor(m / 60);
  if (h < 24) return `${h}h ago`;
  return `${Math.floor(h / 24)}d ago`;
}

function DeviceNameCell({
  device,
  live,
  onRename,
}: {
  device: UiDevice;
  live: boolean;
  onRename: ((mac: string, nickname: string) => Promise<void>) | undefined;
}) {
  const [editing, setEditing] = useState(false);
  const [draft, setDraft] = useState(device.name);
  const [saving, setSaving] = useState(false);
  const [saveError, setSaveError] = useState<string | null>(null);

  const src = live ? hostnameSourceLabel(device.hostnameSource) : null;

  const commit = async () => {
    const trimmed = draft.trim();
    if (saving || !onRename || trimmed === "") return;
    if (trimmed === device.name) {
      setEditing(false);
      return;
    }
    setSaving(true);
    setSaveError(null);
    try {
      await onRename(device.mac, trimmed);
      setEditing(false);
    } catch (e) {
      setSaveError(e instanceof Error ? e.message : String(e));
    } finally {
      setSaving(false);
    }
  };

  if (!editing) {
    return (
      <>
        <span className="wumd-name">
          {device.name}
          {live && onRename && (
            <button
              type="button"
              title="Set a nickname (saved on this machine, survives restart)"
              aria-label={`Rename ${device.name}`}
              onClick={() => {
                setDraft(device.nickname ?? device.name);
                setSaveError(null);
                setEditing(true);
              }}
              style={{
                marginLeft: 8,
                fontSize: 11,
                background: "none",
                border: "none",
                padding: 0,
                cursor: "pointer",
                color: "var(--mg-muted)",
                textDecoration: "underline",
              }}
            >
              Rename
            </button>
          )}
        </span>
        <span className="wumd-ip">
          {device.ip}
          {src ? <span className="wumd-src"> · via {src}</span> : null}
          {device.vendor ? <span className="wumd-src"> · {device.vendor}</span> : null}
        </span>
      </>
    );
  }

  return (
    <>
      <span className="wumd-name">
        <input
          value={draft}
          onChange={(e) => setDraft(e.target.value)}
          onKeyDown={(e) => {
            if (e.key === "Enter") void commit();
            if (e.key === "Escape") setEditing(false);
          }}
          disabled={saving}
          aria-label={`Nickname for ${device.mac}`}
          autoFocus
          style={{ font: "inherit", fontWeight: 600, width: "11em", maxWidth: "100%" }}
        />
      </span>
      <span className="wumd-ip">
        <button
          type="button"
          className="mg-pill wumd-btn"
          disabled={saving || draft.trim() === ""}
          onClick={() => void commit()}
        >
          {saving ? "Saving…" : "Save"}
        </button>{" "}
        <button
          type="button"
          className="mg-pill wumd-btn"
          disabled={saving}
          onClick={() => setEditing(false)}
        >
          Cancel
        </button>
        {saveError && <span style={{ color: "#b3261e" }}> · {saveError}</span>}
      </span>
    </>
  );
}

/**
 * Main device table: Connection (band + status) | Device (nickname editing)
 * | MAC | Last seen | Live | Block. Rows come from the Tauri backend in live
 * mode, mockStarlink in Vite preview.
 */
export default function DeviceTable({
  devices,
  onBlock,
  live,
  captureOffline = false,
  onRename,
}: {
  devices: UiDevice[];
  onBlock: (device: UiDevice) => void;
  live: boolean;
  captureOffline?: boolean;
  onRename?: (mac: string, nickname: string) => Promise<void>;
}) {
  if (devices.length === 0) {
    return (
      <div className="mg-card wumd-table-card">
        {live && captureOffline ? (
          <p className="wumd-empty">
            Capture offline — no live device data. Check the backend connection, then rescan.
          </p>
        ) : (
          <p className="wumd-empty">No devices seen yet — waiting for the first scan…</p>
        )}
      </div>
    );
  }
  return (
    <div className="mg-card wumd-table-card">
      <table className="wumd-table">
        <thead>
          <tr>
            <th scope="col">Connection</th>
            <th scope="col">Device</th>
            <th scope="col">MAC</th>
            <th scope="col">Last seen</th>
            <th scope="col" className="wumd-col-live">
              Live
            </th>
            <th scope="col" className="wumd-col-live">
              Block
            </th>
          </tr>
        </thead>
        <tbody>
          {devices.map((d) => (
            <tr key={d.id} className={d.online ? "is-online" : "is-offline"}>
              <td>
                <span className="wumd-conn">
                  <span
                    className={`wumd-dot ${d.online ? "on" : "off"}`}
                    title={d.online ? "Online" : "Offline"}
                  />
                  <span className="wumd-band" title={bandTitle(d.band, live)}>
                    {d.band}
                  </span>
                  <span className="wumd-status">{d.online ? "Online" : "Offline"}</span>
                </span>
              </td>
              <td>
                <DeviceNameCell device={d} live={live} onRename={onRename} />
              </td>
              <td>
                <code className="wumd-mac">{formatMac(d.mac)}</code>
              </td>
              <td>
                <span
                  className="wumd-status"
                  title={d.lastSeen ?? (d.online ? "Online now" : "Last seen unknown")}
                >
                  {formatLastSeen(d.lastSeen, d.online)}
                </span>
              </td>
              <td className="wumd-col-live">
                <RateCell device={d} live={live} />
              </td>
              <td className="wumd-col-live">
                <button
                  type="button"
                  className="mg-pill wumd-btn"
                  onClick={() => onBlock(d)}
                  aria-label={`How to block ${d.name}`}
                >
                  Block
                </button>
              </td>
            </tr>
          ))}
        </tbody>
      </table>
    </div>
  );
}
