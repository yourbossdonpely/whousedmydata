import { formatBytes, formatMac } from "../lib/format";

/** Identity card + guidance for one device (from `get_block_info`). */
export interface BlockInfo {
  deviceName: string;
  /** OUI/vendor display name; null when unknown. */
  vendor: string | null;
  mac: string;
  ip: string;
  /** Measured 7-day usage; null when no samples exist. */
  weekDownBytes: number | null;
  weekUpBytes: number | null;
  copyText: string;
  steps: string[];
}

export interface BlockHelperProps {
  info: BlockInfo;
  copied: boolean;
  onCopy: () => void;
  onClose: () => void;
}

/**
 * Block helper modal: identity card (name, vendor, MAC, usage) plus
 * step-by-step Starlink-app blocking guidance. Pure: the table slice
 * fetches `get_block_info` and owns copy/close state in App.tsx.
 * Blocking itself happens only in the Starlink app — this app never
 * touches the network to enforce it.
 */
export default function BlockHelper({ info, copied, onCopy, onClose }: BlockHelperProps) {
  return (
    <div className="wumd-modal-backdrop" onClick={onClose}>
      <div
        className="mg-card wumd-modal"
        role="dialog"
        aria-modal="true"
        aria-label={`Block ${info.deviceName}`}
        onClick={(e) => e.stopPropagation()}
      >
        <h2>Block {info.deviceName}</h2>
        <dl className="wumd-identity">
          <div>
            <dt>Vendor</dt>
            <dd>{info.vendor ?? "Unknown"}</dd>
          </div>
          <div>
            <dt>MAC</dt>
            <dd className="wumd-mac">{formatMac(info.mac)}</dd>
          </div>
          <div>
            <dt>IP</dt>
            <dd>{info.ip}</dd>
          </div>
          <div>
            <dt>7-day use</dt>
            <dd>
              {info.weekDownBytes === null || info.weekUpBytes === null ? (
                "—"
              ) : (
                <>
                  ↓ {formatBytes(info.weekDownBytes)} · ↑ {formatBytes(info.weekUpBytes)}
                </>
              )}
            </dd>
          </div>
        </dl>
        <ol className="wumd-steps">
          {info.steps.map((s) => (
            <li key={s}>{s}</li>
          ))}
        </ol>
        <p className="wumd-note">Blocking happens in the Starlink app — WhoUsedMyData only identifies the device.</p>
        <div className="wumd-modal-actions">
          <button type="button" className="mg-pill wumd-btn" onClick={onCopy}>
            {copied ? "Copied!" : "Copy"}
          </button>
          <button type="button" className="mg-pill wumd-btn" onClick={onClose}>
            Close
          </button>
        </div>
      </div>
    </div>
  );
}
