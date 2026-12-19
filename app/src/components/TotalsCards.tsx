import { formatBytes, formatDelta } from "../lib/format";

/** Measured-only period totals (mirrors the SQLite aggregate shape). */
export interface PeriodTotals {
  downBytes: number;
  upBytes: number;
  sampleCount: number;
}

export interface TotalsCardsProps {
  /** Per-device or network 7-day aggregate; null when no samples exist. */
  weekly: PeriodTotals | null;
  /** Per-device or network 30-day aggregate; null when no samples exist. */
  monthly: PeriodTotals | null;
  /** Percent change vs the prior week (e.g. 12.5 = +12.5%); null = unknown. */
  weeklyDeltaPct: number | null;
  /** Percent change vs the prior month; null = unknown. */
  monthlyDeltaPct: number | null;
}

function TotalsCard({
  title,
  totals,
  deltaPct,
  hint,
}: {
  title: string;
  totals: PeriodTotals | null;
  deltaPct: number | null;
  hint: string;
}) {
  const deltaClass =
    deltaPct === null ? "" : deltaPct > 0.5 ? "is-up" : deltaPct < -0.5 ? "is-down" : "is-flat";
  return (
    <section className="mg-card wumd-totals-card" aria-label={title}>
      <h3>{title}</h3>
      {totals ? (
        <>
          <p className="wumd-totals-main" title={hint}>
            ↓ <strong>{formatBytes(totals.downBytes)}</strong>
            {" · "}↑ <strong>{formatBytes(totals.upBytes)}</strong>
          </p>
          <p className="wumd-totals-sub">
            <span
              className={`wumd-delta ${deltaClass}`}
              title={deltaPct === null ? "No prior period to compare" : "Change vs prior period"}
            >
              {formatDelta(deltaPct)} vs prior
            </span>
            {" · "}
            <span title="Measured samples in this period">{totals.sampleCount} samples</span>
          </p>
        </>
      ) : (
        <p className="wumd-totals-empty">No measured samples yet.</p>
      )}
    </section>
  );
}

/**
 * Weekly/monthly totals with period deltas. Pure: data arrives via props
 * from `get_totals` (wired by the table slice in App.tsx). Totals are
 * measured-only — the backend never persists estimated samples, so no `~`
 * marker applies here.
 */
export default function TotalsCards({ weekly, monthly, weeklyDeltaPct, monthlyDeltaPct }: TotalsCardsProps) {
  if (!weekly && !monthly) {
    return (
      <div className="mg-card wumd-table-card">
        <p className="wumd-empty">No usage history yet — totals appear once measured samples accumulate.</p>
      </div>
    );
  }
  return (
    <div className="wumd-totals">
      <TotalsCard
        title="Last 7 days"
        totals={weekly}
        deltaPct={weeklyDeltaPct}
        hint="Measured downloads/uploads over the last 7 days"
      />
      <TotalsCard
        title="Last 30 days"
        totals={monthly}
        deltaPct={monthlyDeltaPct}
        hint="Measured downloads/uploads over the last 30 days"
      />
    </div>
  );
}
