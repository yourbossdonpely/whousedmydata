import { formatBytes, formatRate } from "../lib/format";
import type { MockDevice } from "../lib/mockStarlink";
import type { DeviceRollups, GatewayInfo, InterfaceInfo } from "../lib/tauri";

function TrendGraph({ history, label }: { history: number[]; label: string }) {
  const w = 220;
  const h = 64;
  const max = Math.max(...history, 1);
  const step = w / (Math.max(history.length, 2) - 1);
  const pts = history.map((v, i) => {
    const x = (i * step).toFixed(1);
    const y = (h - 6 - (v / max) * (h - 14)).toFixed(1);
    return `${x},${y}`;
  });
  const line = pts.length > 0 ? `M${pts.join(" L")}` : `M0,${h} L${w},${h}`;
  const area = `${line} L${w},${h} L0,${h} Z`;

  return (
    <svg
      className="wumd-graph"
      viewBox={`0 0 ${w} ${h}`}
      role="img"
      aria-label={`Download trend for ${label}`}
    >
      <path d={area} className="wumd-graph-area" />
      <path d={line} className="wumd-graph-line" fill="none" />
    </svg>
  );
}

function TotalsRow({ rollup }: { rollup: DeviceRollups | undefined }) {
  if (!rollup) {
    return (
      <div className="wumd-rollups">
        <span>
          7d <strong>—</strong>
        </span>
        <span>
          30d <strong>—</strong>
        </span>
      </div>
    );
  }
  return (
    <div className="wumd-rollups">
      <span title={`${rollup.weekly.sample_count} samples`}>
        7d ↓ <strong>{formatBytes(rollup.weekly.down_bytes)}</strong> · ↑{" "}
        <strong>{formatBytes(rollup.weekly.up_bytes)}</strong>
      </span>
      <span title={`${rollup.monthly.sample_count} samples`}>
        30d ↓ <strong>{formatBytes(rollup.monthly.down_bytes)}</strong> · ↑{" "}
        <strong>{formatBytes(rollup.monthly.up_bytes)}</strong>
      </span>
    </div>
  );
}

/**
 * Traffic tab: per-device cards with live rates, trend graphs, session
 * totals, and SQLite weekly/monthly rollups, plus a live-mode network
 * summary (gateway, interfaces, router probe note).
 */
export default function TrafficTab({
  devices,
  rollups,
  gateway,
  interfaces,
  routerNote,
  live,
}: {
  devices: MockDevice[];
  rollups: Record<string, DeviceRollups>;
  gateway: GatewayInfo | null;
  interfaces: InterfaceInfo[];
  routerNote: string;
  live: boolean;
}) {
  const online = devices.filter((d) => d.online);
  return (
    <div>
      {online.length === 0 && (
        <div className="mg-card wumd-table-card">
          <p className="wumd-empty">No online devices — nothing to graph yet.</p>
        </div>
      )}
      <div className="wumd-cards">
        {online.map((d) => (
          <article key={d.id} className="mg-card wumd-device-card">
            <header className="wumd-device-head">
              <div>
                <h3 className="wumd-name">{d.name}</h3>
                <p className="wumd-ip">
                  {d.ip} · {d.band}
                </p>
              </div>
              <span className="mg-pill">
                ↓ {formatRate(d.downBps)} · ↑ {formatRate(d.upBps)}
                {d.rateEstimated === true && (
                  <span className="wumd-est" title="Estimated rates — router polling not available">
                    {" "}
                    ~
                  </span>
                )}
              </span>
            </header>
            <TrendGraph history={d.history} label={d.name} />
            <footer className="wumd-device-foot">
              <span>
                Down <strong>{formatBytes(d.totalDown)}</strong>
              </span>
              <span>
                Up <strong>{formatBytes(d.totalUp)}</strong>
              </span>
            </footer>
            <TotalsRow rollup={rollups[d.mac]} />
          </article>
        ))}
      </div>

      {live ? (
        <section className="mg-card wumd-net" aria-label="Network details">
          <h3>Network</h3>
          <p>
            Gateway{" "}
            <strong>{gateway ? gateway.ip : "—"}</strong>
            {gateway?.mac && <> · MAC {gateway.mac}</>}
            {gateway && <> · via {gateway.interface_name}</>}
          </p>
          {interfaces.length > 0 && (
            <ul className="wumd-ifs">
              {interfaces
                .filter((i) => !i.is_loopback)
                .map((i) => (
                  <li key={`${i.index}-${i.name}`}>
                    <strong>{i.name}</strong> · {i.kind}
                    {i.ipv4.length > 0 && <> · {i.ipv4.join(", ")}</>}
                    {!i.is_up && <> · down</>}
                  </li>
                ))}
            </ul>
          )}
          {routerNote && <p className="wumd-note">{routerNote}</p>}
        </section>
      ) : (
        <p className="wumd-note wumd-mock-hint">
          Mock preview — run inside Tauri for live gateway, interface, and SQLite totals.
        </p>
      )}
    </div>
  );
}
