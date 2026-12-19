import { formatBytes, formatRate } from "../lib/format";
import type { MockDevice } from "../lib/mockStarlink";
import type { DeviceRollups, GatewayInfo, InterfaceInfo } from "../lib/tauri";
import { bandTitle, hostnameSourceLabel } from "../lib/tauri";
import TotalsCards from "./TotalsCards";
import type { PeriodTotals } from "./TotalsCards";
import UsageGraphs from "./UsageGraphs";
import type { HistoryPoint, TopTalker } from "./UsageGraphs";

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

function sumPeriod(rows: DeviceRollups[], pick: (r: DeviceRollups) => DeviceRollups["weekly"]): PeriodTotals | null {
  if (rows.length === 0) return null;
  return rows.reduce<PeriodTotals>(
    (acc, r) => {
      const p = pick(r);
      return {
        downBytes: acc.downBytes + p.down_bytes,
        upBytes: acc.upBytes + p.up_bytes,
        sampleCount: acc.sampleCount + p.sample_count,
      };
    },
    { downBytes: 0, upBytes: 0, sampleCount: 0 },
  );
}

/**
 * Traffic tab: network totals + usage graphs (new pure components),
 * per-device cards with live rates, trend graphs, session totals, and
 * SQLite weekly/monthly rollups, plus a live-mode network summary
 * (gateway, interfaces, router probe note).
 *
 * The required props keep the App.tsx contract (owned by slice-ui-table);
 * `hourly`/`daily`/`weeklyDeltaPct`/`monthlyDeltaPct` are optional seams
 * the table slice fills from `get_history`/`get_totals` once available.
 * `networkTotals` (from `get_totals(null, 7|30)`) overrides the summed
 * per-device rollups side-by-side: each non-null side wins, each null
 * side (or a null whole) falls back to the summed rows.
 */
export default function TrafficTab({
  devices,
  rollups,
  gateway,
  interfaces,
  routerNote,
  live,
  hourly = [],
  daily = [],
  weeklyDeltaPct = null,
  monthlyDeltaPct = null,
  networkTotals = null,
}: {
  devices: MockDevice[];
  rollups: Record<string, DeviceRollups>;
  gateway: GatewayInfo | null;
  interfaces: InterfaceInfo[];
  routerNote: string;
  live: boolean;
  hourly?: HistoryPoint[];
  daily?: HistoryPoint[];
  weeklyDeltaPct?: number | null;
  monthlyDeltaPct?: number | null;
  networkTotals?: { weekly: PeriodTotals | null; monthly: PeriodTotals | null } | null;
}) {
  const online = devices.filter((d) => d.online);
  const rows = online
    .map((d) => rollups[d.mac])
    .filter((r): r is DeviceRollups => r !== undefined);
  const weekly = networkTotals?.weekly ?? sumPeriod(rows, (r) => r.weekly);
  const monthly = networkTotals?.monthly ?? sumPeriod(rows, (r) => r.monthly);

  // Network live history: per-sample sum across online devices.
  const liveLen = Math.max(0, ...online.map((d) => d.history.length));
  const liveHistory: number[] = Array.from({ length: liveLen }, (_, i) =>
    online.reduce((acc, d) => acc + (d.history[i] ?? 0), 0),
  );
  const liveEstimated = live && online.some((d) => d.rateEstimated === true);

  const topTalkers: TopTalker[] = [...online]
    .map((d) => ({
      mac: d.mac,
      name: d.name,
      downBytes: d.totalDown,
      upBytes: d.totalUp,
      estimated: live && d.rateEstimated === true,
    }))
    .sort((a, b) => b.downBytes + b.upBytes - (a.downBytes + a.upBytes))
    .slice(0, 5);

  return (
    <div>
      {online.length === 0 && (
        <div className="mg-card wumd-table-card">
          <p className="wumd-empty">No online devices — nothing to graph yet.</p>
        </div>
      )}
      {online.length > 0 && (
        <>
          <TotalsCards
            weekly={weekly}
            monthly={monthly}
            weeklyDeltaPct={weeklyDeltaPct}
            monthlyDeltaPct={monthlyDeltaPct}
          />
          <UsageGraphs
            liveHistory={liveHistory}
            liveLabel="network"
            liveEstimated={liveEstimated}
            hourly={hourly}
            daily={daily}
            topTalkers={topTalkers}
          />
        </>
      )}
      <div className="wumd-cards">
        {online.map((d) => {
          // Mock rows omit rateEstimated: the MOCK badge labels them, not "~".
          const estimated = live && d.rateEstimated === true;
          const pillTitle = !live
            ? "Live rates (mock)"
            : estimated
              ? "Live rates (estimated — no live measurement for this device yet)"
              : "Live rates (measured)";
          const src = live ? hostnameSourceLabel(d.hostnameSource) : null;
          return (
          <article key={d.id} className="mg-card wumd-device-card">
            <header className="wumd-device-head">
              <div>
                <h3 className="wumd-name">{d.name}</h3>
                <p className="wumd-ip">
                  {d.ip} · <span title={bandTitle(d.band, live)}>{d.band}</span>
                  {src && <span className="wumd-src"> · via {src}</span>}
                </p>
              </div>
              <span className="mg-pill" title={pillTitle}>
                ↓ {formatRate(d.downBps)} · ↑ {formatRate(d.upBps)}
                {estimated && (
                  <span className="wumd-est" title="Estimated rates — no live measurement for this device yet">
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
          );
        })}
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
