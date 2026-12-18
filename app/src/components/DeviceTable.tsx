import { formatMac, formatRate } from "../lib/format";
import type { MockDevice } from "../lib/mockStarlink";

function RateCell({ device }: { device: MockDevice }) {
  if (!device.online) return <span className="wumd-idle">— idle —</span>;
  const estimated = device.rateEstimated === true;
  return (
    <span className="wumd-rates">
      <span className="wumd-rate down" title={estimated ? "Download (estimated)" : "Download"}>
        <span aria-hidden>↓</span> {formatRate(device.downBps)}
        {estimated && (
          <span className="wumd-est" title="Estimated rate — router polling not available">
            ~
          </span>
        )}
      </span>
      <span className="wumd-rate up" title={estimated ? "Upload (estimated)" : "Upload"}>
        <span aria-hidden>↑</span> {formatRate(device.upBps)}
      </span>
    </span>
  );
}

/**
 * Main device table: Connection (band + status) | Device | MAC | Live | Block.
 * Rows come from the Tauri backend in live mode, mockStarlink in Vite preview.
 */
export default function DeviceTable({
  devices,
  onBlock,
}: {
  devices: MockDevice[];
  onBlock: (device: MockDevice) => void;
}) {
  if (devices.length === 0) {
    return (
      <div className="mg-card wumd-table-card">
        <p className="wumd-empty">No devices seen yet — waiting for the first scan…</p>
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
                  <span className="wumd-band">{d.band}</span>
                  <span className="wumd-status">{d.online ? "Online" : "Offline"}</span>
                </span>
              </td>
              <td>
                <span className="wumd-name">{d.name}</span>
                <span className="wumd-ip">{d.ip}</span>
              </td>
              <td>
                <code className="wumd-mac">{formatMac(d.mac)}</code>
              </td>
              <td className="wumd-col-live">
                <RateCell device={d} />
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
