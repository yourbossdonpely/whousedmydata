import { formatRelativeTime } from "../lib/format";

export interface AlertItem {
  id: string;
  kind: "join" | "threshold" | "offline";
  title: string;
  detail: string;
  /** ISO timestamp of when the alert fired. */
  at: string;
}

export interface AlertsPanelProps {
  alerts: AlertItem[];
  onDismiss: (id: string) => void;
  onClear: () => void;
}

const KIND_LABEL: Record<AlertItem["kind"], string> = {
  join: "New device",
  threshold: "Threshold",
  offline: "Offline",
};

/**
 * New-device-join, usage-threshold (ask 12 stretch), and offline alerts.
 * Pure: alert rows arrive via props from `list_alerts`, wired by the
 * table slice in App.tsx; dismiss/clear are callbacks.
 */
export default function AlertsPanel({ alerts, onDismiss, onClear }: AlertsPanelProps) {
  return (
    <section className="mg-card wumd-panel" aria-label="Alerts">
      <header className="wumd-panel-head">
        <h3>Alerts</h3>
        {alerts.length > 0 && (
          <button type="button" className="mg-pill wumd-btn" onClick={onClear}>
            Clear all
          </button>
        )}
      </header>
      {alerts.length === 0 ? (
        <p className="wumd-totals-empty">No alerts — new-device joins and threshold crossings will appear here.</p>
      ) : (
        <ul className="wumd-alerts">
          {alerts.map((a) => (
            <li key={a.id} className={`wumd-alert is-${a.kind}`}>
              <span className="wumd-alert-kind">{KIND_LABEL[a.kind]}</span>
              <div className="wumd-alert-body">
                <strong>{a.title}</strong>
                <span>{a.detail}</span>
                <time className="wumd-alert-time" dateTime={a.at} title={a.at}>
                  {formatRelativeTime(a.at)}
                </time>
              </div>
              <button
                type="button"
                className="mg-pill wumd-btn"
                aria-label={`Dismiss alert: ${a.title}`}
                onClick={() => onDismiss(a.id)}
              >
                Dismiss
              </button>
            </li>
          ))}
        </ul>
      )}
    </section>
  );
}
