import { formatRate } from "../lib/format";
import type { MockDevice } from "../lib/mockStarlink";

/**
 * Live per-device rate cell: down/up arrows with `~` exactly when the
 * backend marks the row estimated (`rate_estimated`), per the global
 * measured-vs-estimated policy. Offline rows render idle.
 */
export default function RateCell({ device, live }: { device: MockDevice; live: boolean }) {
  if (!device.online) return <span className="wumd-idle">— idle —</span>;
  // Mock rows omit rateEstimated: the MOCK badge labels them, not "~".
  const estimated = live && device.rateEstimated === true;
  const downTitle = !live
    ? "Download (mock)"
    : estimated
      ? "Download (estimated — no live measurement for this device yet)"
      : "Download (measured)";
  const upTitle = !live
    ? "Upload (mock)"
    : estimated
      ? "Upload (estimated — no live measurement for this device yet)"
      : "Upload (measured)";
  return (
    <span className="wumd-rates">
      <span className="wumd-rate down" title={downTitle}>
        <span aria-hidden>↓</span> {formatRate(device.downBps)}
        {estimated && (
          <span className="wumd-est" title="Estimated rate — no live measurement for this device yet">
            ~
          </span>
        )}
      </span>
      <span className="wumd-rate up" title={upTitle}>
        <span aria-hidden>↑</span> {formatRate(device.upBps)}
        {estimated && (
          <span className="wumd-est" title="Estimated rate — no live measurement for this device yet">
            ~
          </span>
        )}
      </span>
    </span>
  );
}
