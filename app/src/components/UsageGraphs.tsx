import { formatBytes } from "../lib/format";

/** One bucket of `get_history` output (hour or day). */
export interface HistoryPoint {
  label: string;
  downBytes: number;
  upBytes: number;
}

export interface TopTalker {
  mac: string;
  name: string;
  downBytes: number;
  upBytes: number;
  /** True when the row's live rates are estimated — badge with `~`. */
  estimated: boolean;
}

export interface UsageGraphsProps {
  /** Live downlink samples in bits-per-second (network or single device). */
  liveHistory: number[];
  /** Accessible label subject, e.g. "network" or a device name. */
  liveLabel: string;
  /** True when any live sample is estimated rather than measured. */
  liveEstimated: boolean;
  hourly: HistoryPoint[];
  daily: HistoryPoint[];
  topTalkers: TopTalker[];
}

const W = 220;
const H = 64;

function Sparkline({ history, label, estimated }: { history: number[]; label: string; estimated: boolean }) {
  const max = Math.max(...history, 1);
  const step = W / (Math.max(history.length, 2) - 1);
  const pts = history.map((v, i) => {
    const x = (i * step).toFixed(1);
    const y = (H - 6 - (v / max) * (H - 14)).toFixed(1);
    return `${x},${y}`;
  });
  const line = pts.length > 0 ? `M${pts.join(" L")}` : `M0,${H} L${W},${H}`;
  const area = `${line} L${W},${H} L0,${H} Z`;
  return (
    <figure className="wumd-fig">
      <svg
        className="wumd-graph"
        viewBox={`0 0 ${W} ${H}`}
        role="img"
        aria-label={`Live download trend for ${label}${estimated ? " (includes estimated rates)" : ""}`}
      >
        <path d={area} className="wumd-graph-area" />
        <path d={line} className="wumd-graph-line" fill="none" />
      </svg>
      <figcaption className="wumd-figcap">
        Live ↓{estimated && <span className="wumd-est" title="Includes estimated rates"> ~</span>}
      </figcaption>
    </figure>
  );
}

function Bars({ points, label, empty }: { points: HistoryPoint[]; label: string; empty: string }) {
  const max = Math.max(...points.map((p) => p.downBytes + p.upBytes), 1);
  return (
    <figure className="wumd-fig">
      <figcaption className="wumd-figcap">{label}</figcaption>
      {points.length === 0 ? (
        <p className="wumd-totals-empty">{empty}</p>
      ) : (
        <div
          className="wumd-bars"
          role="img"
          aria-label={`${label}: ${points.map((p) => `${p.label} ${formatBytes(p.downBytes)} down`).join(", ")}`}
        >
          {points.map((p) => (
            <div
              key={p.label}
              className="wumd-bar"
              title={`${p.label}: ↓ ${formatBytes(p.downBytes)} · ↑ ${formatBytes(p.upBytes)}`}
            >
              <div className="wumd-bar-track">
                <div
                  className="wumd-bar-down"
                  style={{ height: `${(((p.downBytes + p.upBytes) / max) * 100).toFixed(1)}%` }}
                />
              </div>
              <span className="wumd-bar-label">{p.label}</span>
            </div>
          ))}
        </div>
      )}
    </figure>
  );
}

/**
 * Live sparkline, hourly/daily history bars, and top-talker breakdown.
 * Pure: all data arrives via props (live tick state + `get_history`),
 * wired by the table slice in App.tsx. Estimated top-talker rows carry
 * `~`; history bars are measured-only SQLite aggregates.
 */
export default function UsageGraphs({ liveHistory, liveLabel, liveEstimated, hourly, daily, topTalkers }: UsageGraphsProps) {
  const topMax = Math.max(...topTalkers.map((t) => t.downBytes + t.upBytes), 1);
  return (
    <div className="wumd-graphs">
      <section className="mg-card wumd-graph-card" aria-label="Usage history">
        <h3>History</h3>
        <Sparkline history={liveHistory} label={liveLabel} estimated={liveEstimated} />
        <Bars points={hourly} label="Last 24 hours" empty="No hourly history yet." />
        <Bars points={daily} label="Last 14 days" empty="No daily history yet." />
      </section>
      <section className="mg-card wumd-graph-card" aria-label="Top talkers">
        <h3>Top talkers</h3>
        {topTalkers.length === 0 ? (
          <p className="wumd-totals-empty">No traffic yet.</p>
        ) : (
          <ul className="wumd-toptalkers">
            {topTalkers.map((t) => {
              const total = t.downBytes + t.upBytes;
              return (
                <li key={t.mac} title={`${t.name} (${t.mac}): ↓ ${formatBytes(t.downBytes)} · ↑ ${formatBytes(t.upBytes)}`}>
                  <span className="wumd-tt-name">
                    {t.name}
                    {t.estimated && (
                      <span className="wumd-est" title="Live rates estimated — no live measurement for this device yet"> ~</span>
                    )}
                  </span>
                  <span className="wumd-tt-track">
                    <span className="wumd-tt-fill" style={{ width: `${((total / topMax) * 100).toFixed(1)}%` }} />
                  </span>
                  <span className="wumd-tt-bytes">{formatBytes(total)}</span>
                </li>
              );
            })}
          </ul>
        )}
      </section>
    </div>
  );
}
