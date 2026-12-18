import { getCurrentWindow } from "@tauri-apps/api/window";

/**
 * macOS traffic-light window buttons (top-left, close/minimize/maximize).
 * Real PNG artwork with hover glyph variants; wired to the Tauri window.
 * In plain Vite (browser) dev they render but safely no-op.
 */
export default function TrafficLights() {
  const run = (fn: () => Promise<void>) => () => {
    try {
      const p = fn();
      if (p && typeof p.catch === "function") p.catch(() => {});
    } catch {
      /* browser dev: no Tauri window */
    }
  };

  const win = () => getCurrentWindow();

  return (
    <div className="mg-traffic-group" role="group" aria-label="Window controls">
      <button
        type="button"
        className="mg-traffic"
        aria-label="Close"
        onClick={run(() => win().close())}
      >
        <img src="/traffic/close.png" alt="" draggable={false} />
        <img src="/traffic/close-hover.png" alt="" draggable={false} className="mg-traffic-hover" />
      </button>
      <button
        type="button"
        className="mg-traffic"
        aria-label="Minimize"
        onClick={run(() => win().minimize())}
      >
        <img src="/traffic/minimize.png" alt="" draggable={false} />
        <img src="/traffic/minimize-hover.png" alt="" draggable={false} className="mg-traffic-hover" />
      </button>
      <button
        type="button"
        className="mg-traffic"
        aria-label="Maximize"
        onClick={run(() => win().toggleMaximize())}
      >
        <img src="/traffic/maximize.png" alt="" draggable={false} />
        <img src="/traffic/maximize-hover.png" alt="" draggable={false} className="mg-traffic-hover" />
      </button>
    </div>
  );
}
