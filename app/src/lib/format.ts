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
