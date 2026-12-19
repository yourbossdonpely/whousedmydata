/** Byte / rate formatting helpers. Bits for rates, bytes for totals. */

export function formatRate(bps: number): string {
  if (!Number.isFinite(bps) || bps < 0) return "0 Kb/s";
  if (bps >= 1_000_000) {
    const v = bps / 1_000_000;
    return `${v >= 100 ? v.toFixed(0) : v.toFixed(1)} Mb/s`;
  }
  if (bps >= 1_000) return `${(bps / 1_000).toFixed(1)} Kb/s`;
  return `${Math.round(bps)} b/s`;
}

export function formatBytes(bytes: number): string {
  if (!Number.isFinite(bytes) || bytes < 0) return "0 B";
  const units = ["B", "KB", "MB", "GB", "TB"];
  let v = bytes;
  let u = 0;
  while (v >= 1024 && u < units.length - 1) {
    v /= 1024;
    u += 1;
  }
  return `${v >= 100 || u === 0 ? v.toFixed(0) : v.toFixed(1)} ${units[u]}`;
}

export function formatMac(mac: string): string {
  return mac.toUpperCase();
}

/** Signed percent delta ("+12%", "−8%"); null/NaN renders as "—". */
export function formatDelta(pct: number | null | undefined): string {
  if (pct === null || pct === undefined || !Number.isFinite(pct)) return "—";
  const rounded = Math.abs(pct) >= 100 ? Math.round(pct) : Math.round(pct * 10) / 10;
  const sign = rounded > 0 ? "+" : rounded < 0 ? "−" : "";
  return `${sign}${Math.abs(rounded)}%`;
}

/** Whole percent of a 0–1 fraction ("42%"); out-of-range input clamps. */
export function formatShare(fraction: number): string {
  if (!Number.isFinite(fraction)) return "—";
  return `${Math.round(Math.min(1, Math.max(0, fraction)) * 100)}%`;
}

/** Relative time ("just now", "2m ago", "3h ago", "5d ago"); bad input passes through. */
export function formatRelativeTime(iso: string): string {
  const then = Date.parse(iso);
  if (!Number.isFinite(then)) return iso;
  const secs = Math.max(0, Math.floor((Date.now() - then) / 1000));
  if (secs < 60) return "just now";
  const mins = Math.floor(secs / 60);
  if (mins < 60) return `${mins}m ago`;
  const hours = Math.floor(mins / 60);
  if (hours < 48) return `${hours}h ago`;
  return `${Math.floor(hours / 24)}d ago`;
}
