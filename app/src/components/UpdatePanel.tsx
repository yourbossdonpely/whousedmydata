import type { UpdateState } from "../lib/updater";

export interface UpdatePanelProps {
  /** Current updater status machine state (owned by App). */
  state: UpdateState;
  /** False in mock mode: actions stay visible but inert. */
  live: boolean;
  onCheck: () => void;
  onInstall: () => void;
  onRestart: () => void;
}

/**
 * Updates section of the Settings tab: check button, status line,
 * release notes, download progress, install + restart actions.
 * Pure props-only card like SettingsPanel; App owns the state.
 */
export default function UpdatePanel({ state, live, onCheck, onInstall, onRestart }: UpdatePanelProps) {
  const busy = state.phase === "checking" || state.phase === "downloading";
  const showProgress = state.phase === "downloading";
  const pct = state.progress === null ? null : Math.round(state.progress * 100);

  return (
    <section className="mg-card wumd-panel" aria-label="Updates">
      <h3>Updates</h3>
      <p className="wumd-note" role="status">
        {state.message}
      </p>
      {state.notes && (state.phase === "available" || state.phase === "downloading") && (
        <p className="wumd-note wumd-update-notes">{state.notes}</p>
      )}
      {showProgress && (
        <div
          className="wumd-progress"
          role="progressbar"
          aria-valuemin={0}
          aria-valuemax={100}
          aria-valuenow={pct ?? undefined}
          aria-label="Update download progress"
        >
          <div
            className={`wumd-progress-bar${pct === null ? " is-indeterminate" : ""}`}
            style={pct === null ? undefined : { width: `${pct}%` }}
          />
        </div>
      )}
      <div className="wumd-update-actions">
        <button type="button" className="mg-pill wumd-btn" onClick={onCheck} disabled={busy || !live}>
          {state.phase === "checking" ? "Checking…" : "Check for updates"}
        </button>
        {state.phase === "available" && (
          <button type="button" className="mg-pill wumd-btn" onClick={onInstall} disabled={!live}>
            Download &amp; install
          </button>
        )}
        {state.phase === "downloading" && (
          <button type="button" className="mg-pill wumd-btn" disabled>
            {pct === null ? "Downloading…" : `Downloading… ${pct}%`}
          </button>
        )}
        {state.phase === "ready" && (
          <button type="button" className="mg-pill wumd-btn" onClick={onRestart} disabled={!live}>
            Restart now
          </button>
        )}
      </div>
      {!live && <p className="wumd-note">In-app updates are available in the Tauri shell build.</p>}
    </section>
  );
}
