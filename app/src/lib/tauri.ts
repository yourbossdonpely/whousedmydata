/**
 * Tauri bridge: typed invoke wrappers for the Rust commands plus
 * conversion of live rows into the UI device model.
 *
 * Live mode is active only inside the Tauri shell, detected via the v2
 * `window.__TAURI_INTERNALS__` marker (v1 `window.__TAURI__` accepted too).
 * Otherwise App.tsx falls back to mockStarlink.ts.
 *
 * Invoke arg keys are camelCase (Tauri v2 `rename_all` default converts the
 * Rust snake_case params); return payloads stay snake_case (serde defaults).
 * Keep both sides in sync — mock mode never exercises these keys.
 */
import { invoke } from "@tauri-apps/api/core";
import { listen, type UnlistenFn } from "@tauri-apps/api/event";
import type { Band, MockDevice } from "./mockStarlink";

declare global {
  interface Window {
    __TAURI__?: unknown;
    __TAURI_INTERNALS__?: unknown;
  }
}

export function isTauriRuntime(): boolean {
  if (typeof window === "undefined") return false;
  return "__TAURI_INTERNALS__" in window || "__TAURI__" in window;
}

/** Mirrors `devices::Device` (serde snake_case). */
export interface TauriDevice {
  name: string;
  mac: string;
  ip: string;
  band: "unknown" | "2.4ghz" | "5ghz" | "6ghz" | "ethernet";
  online: boolean;
  down_bps: number;
  up_bps: number;
  rate_estimated?: boolean;
  total_down_bytes: number;
  total_up_bytes: number;
  hostname_source: string;
  last_seen: string;
  /** OUI vendor when the naming slice resolves one; absent otherwise. */
  vendor?: string | null;
  /** User nickname when one is set (nickname-first display name). */
  nickname?: string | null;
}

export interface UsageTotals {
  mac: string;
  down_bytes: number;
  up_bytes: number;
  sample_count: number;
}

/** Mirrors `db::DeviceRollups`: SQLite weekly (7d) + monthly (30d) totals. */
export interface DeviceRollups {
  mac: string;
  weekly: UsageTotals;
  monthly: UsageTotals;
}

export interface InterfaceInfo {
  name: string;
  index: number;
  kind: string;
  mac: string | null;
  ipv4: string[];
  ipv6: string[];
  is_up: boolean;
  is_loopback: boolean;
}

export interface GatewayInfo {
  ip: string;
  mac: string | null;
  interface_name: string;
}

export interface BlockCard {
  device_name: string;
  mac: string;
  ip: string;
  copy_text: string;
  steps: string[];
}

/** Mirrors `proto::LinkStatus`: aggregate dish link throughput (never per-device). */
export interface LinkStatus {
  api_version: number;
  down_bps: number;
  up_bps: number;
}

/** Mirrors `net::upnp::WanCounters`: whole-uplink totals. */
export interface WanCounters {
  bytes_sent: number;
  bytes_received: number;
}

/** Mirrors `net::upnp::UpnpProbe`. */
export interface UpnpProbe {
  devices_found: number;
  igd_found: boolean;
  wan_counters: WanCounters | null;
  note: string;
}

/** Mirrors `starlink::HttpRootInfo`. */
export interface HttpRootInfo {
  url: string;
  status: number;
  title: string;
  body_len: number;
  has_api_refs: boolean;
}

/** Mirrors `starlink::RouterProbe`. */
export interface RouterProbe {
  dish_link: LinkStatus | null;
  dish_error: string | null;
  router_host: string | null;
  clients_seen: number;
  counters_found: number;
  router_error: string;
  http_root: HttpRootInfo;
  upnp: UpnpProbe;
  summary: string;
}

/** Mirrors `capture::NpcapStatus`. */
export interface NpcapStatus {
  available: boolean;
  dll_path: string | null;
  version: string | null;
  elevated: boolean;
  reason: string;
}

/** Mirrors `rates::InterfaceCounters`. */
export interface InterfaceCounters {
  rx_bytes: number;
  tx_bytes: number;
}

/** Mirrors `capture::CaptureSample` (observed bytes are lower bounds for remotes). */
export interface CaptureSample {
  interface: string;
  frames: number;
  bytes: number;
  per_mac: Record<string, InterfaceCounters>;
}

/** Arg names must match the Rust command signatures exactly. */
export function listDevices(includeMock: boolean): Promise<TauriDevice[]> {
  return invoke<TauriDevice[]>("list_devices", { includeMock });
}

export function rescanDevices(includeMock: boolean): Promise<TauriDevice[]> {
  return invoke<TauriDevice[]>("rescan_devices", { includeMock });
}

export function listInterfaces(): Promise<InterfaceInfo[]> {
  return invoke<InterfaceInfo[]>("list_interfaces");
}

export function getGateway(): Promise<GatewayInfo | null> {
  return invoke<GatewayInfo | null>("get_gateway");
}

export function deviceRollups(mac: string): Promise<DeviceRollups | null> {
  return invoke<DeviceRollups | null>("device_rollups", { mac });
}

export function blockCard(deviceName: string, mac: string, ip: string): Promise<BlockCard> {
  return invoke<BlockCard>("block_card", { deviceName, mac, ip });
}

export function routerProbeNote(): Promise<string> {
  return invoke<string>("router_probe_note");
}

export function routerProbe(): Promise<RouterProbe> {
  return invoke<RouterProbe>("router_probe");
}

export function captureStatus(): Promise<NpcapStatus> {
  return invoke<NpcapStatus>("capture_status");
}

export function captureSample(secs: number): Promise<CaptureSample> {
  return invoke<CaptureSample>("capture_sample", { secs });
}

// ── Phase 2–6 commands (Rust side owned by slice-backend-store) ──
// Command names are verbatim from
// docs/superpowers/plans/2026-12-19-roadmap-build.md. The store slice owns
// the Rust signatures; if they land differently, align these wrappers.

/** One device by MAC (MAC-only identity; IPs are display-only). */
export function getDevice(mac: string): Promise<TauriDevice | null> {
  return invoke<TauriDevice | null>("get_device", { mac });
}

/** Persist a nickname (MAC-keyed, survives restart). Returns the updated row. */
export function setNickname(mac: string, nickname: string): Promise<TauriDevice> {
  return invoke<TauriDevice>("set_nickname", { mac, nickname });
}

/** Mirrors `commands::TotalsResponse`: trailing window + previous window. */
export interface TotalsResponse {
  mac: string | null;
  window_days: number;
  down_bytes: number;
  up_bytes: number;
  prev_down_bytes: number;
  prev_up_bytes: number;
  sample_count: number;
}

/**
 * Trailing-`days` totals plus the previous window (for deltas). Pass a MAC
 * for one device, null/omitted for the whole network; 0 days = 7-day
 * default. Measured samples only — estimated rows never persist.
 */
export function getTotals(mac?: string | null, days?: number): Promise<TotalsResponse> {
  return invoke<TotalsResponse>("get_totals", { mac: mac ?? null, days: days ?? 0 });
}

export type HistoryGranularity = "hourly" | "daily";

export interface HistoryPoint {
  ts_unix: number;
  down_bytes: number;
  up_bytes: number;
}

/**
 * Bucketed history over `[since_unix, until_unix)`. Pass a MAC for one
 * device, null for the whole network. The backend floors buckets at 60 s
 * and caps the series at ~2000 points.
 */
export function getHistory(
  mac: string | null,
  bucket_secs: number,
  since_unix: number,
  until_unix: number,
): Promise<HistoryPoint[]> {
  return invoke<HistoryPoint[]>("get_history", { mac, bucketSecs: bucket_secs, sinceUnix: since_unix, untilUnix: until_unix });
}

/** Mirrors `commands::BlockInfo`: identity card + usage + guidance. */
export interface BlockInfo extends BlockCard {
  vendor: string | null;
  total_down_bytes: number;
  total_up_bytes: number;
  weekly_down_bytes: number;
  weekly_up_bytes: number;
}

export function getBlockInfo(mac: string): Promise<BlockInfo | null> {
  return invoke<BlockInfo | null>("get_block_info", { mac });
}

/**
 * Per-device measured usage over `[since_unix, until_unix)` as CSV text
 * (schema v1: `mac,ip,name,down_bytes,up_bytes`); the caller saves it.
 */
export function exportUsage(since_unix: number, until_unix: number): Promise<string> {
  return invoke<string>("export_usage", { sinceUnix: since_unix, untilUnix: until_unix });
}

/**
 * App settings: string map persisted backend-side (survives restart).
 * Numeric/boolean preferences are parsed/stringified by the caller.
 */
export interface AppSettings {
  [key: string]: string;
}

export function getSettings(): Promise<AppSettings> {
  return invoke<AppSettings>("get_settings");
}

export function setSettings(settings: AppSettings): Promise<AppSettings> {
  return invoke<AppSettings>("set_settings", { settings });
}

/** Mirrors `db::Alert`: newest-first stored alerts. */
export interface DeviceAlert {
  id: number;
  ts_unix: number;
  kind: string;
  mac: string;
  message: string;
}

/** Newest-first alerts; 0 means the 50-row backend default. */
export function listAlerts(limit?: number): Promise<DeviceAlert[]> {
  return invoke<DeviceAlert[]>("list_alerts", { limit: limit ?? 0 });
}

function bandLabel(band: TauriDevice["band"]): Band {
  switch (band) {
    case "2.4ghz":
      return "2.4 GHz";
    case "5ghz":
      return "5 GHz";
    case "6ghz":
      return "6 GHz";
    case "ethernet":
      return "Ethernet";
    default:
      return "Unknown";
  }
}

const HISTORY_LEN = 24;

/**
 * UI device row: the shared mock/live model plus live-only fields the
 * backend supplies (last-seen, vendor, nickname). Optional so mock rows
 * stay assignable.
 */
export interface UiDevice extends MockDevice {
  /** RFC 3339 last-seen from the backend; absent on mock rows. */
  lastSeen?: string;
  /** OUI vendor when the naming slice resolves one. */
  vendor?: string;
  /** User nickname when one is set. */
  nickname?: string;
}

/**
 * Merge live Tauri rows into UI devices, preserving each MAC's downlink
 * history across ticks and appending the newest sample. History starts
 * sparse for freshly seen devices and fills as ticks arrive.
 */
export function toUiDevices(prev: MockDevice[], rows: TauriDevice[]): UiDevice[] {
  const prevHistory = new Map(prev.map((d) => [d.mac, d.history]));
  return rows.map((r) => {
    const history = [...(prevHistory.get(r.mac) ?? [])];
    history.push(Math.max(0, Math.round(r.down_bps)));
    while (history.length > HISTORY_LEN) history.shift();
    return {
      id: r.mac,
      name: r.name,
      mac: r.mac,
      ip: r.ip,
      band: bandLabel(r.band),
      online: r.online,
      upBps: Math.max(0, Math.round(r.up_bps)),
      downBps: Math.max(0, Math.round(r.down_bps)),
      totalUp: Math.max(0, Math.round(r.total_up_bytes)),
      totalDown: Math.max(0, Math.round(r.total_down_bytes)),
      history,
      rateEstimated: r.rate_estimated ?? true,
      hostnameSource: r.hostname_source,
      lastSeen: r.last_seen || undefined,
      vendor: r.vendor ?? undefined,
      nickname: r.nickname ?? undefined,
    } satisfies UiDevice;
  });
}

// ── Live events (`rates-tick` / `devices-changed`) ──

/** One normalized per-device sample from a `rates-tick` payload. */
export interface RateTick {
  mac: string;
  downBps: number;
  upBps: number;
  /** True unless the backend explicitly marks the sample measured. */
  estimated: boolean;
}

function toNonNegative(value: unknown): number {
  const n = typeof value === "number" ? value : Number(value);
  if (!Number.isFinite(n) || n < 0) return 0;
  return Math.round(n);
}

/**
 * Normalize a `rates-tick` payload into samples. Accepts the sampler's
 * `Vec<DeviceRate>` (`{ mac, down_bps, up_bps, estimated, ... }`) as well as
 * wrapped `{ samples | devices | rates }` shapes and camelCase keys; unknown
 * samples default to estimated so the UI shows `~`, never a fabricated
 * exact number.
 */
export function normalizeRateTick(payload: unknown): RateTick[] {
  const list: unknown = Array.isArray(payload)
    ? payload
    : payload !== null && typeof payload === "object"
      ? ((payload as Record<string, unknown>).samples ??
        (payload as Record<string, unknown>).devices ??
        (payload as Record<string, unknown>).rates ??
        [])
      : [];
  if (!Array.isArray(list)) return [];
  const ticks: RateTick[] = [];
  for (const item of list) {
    if (item === null || typeof item !== "object") continue;
    const row = item as Record<string, unknown>;
    const mac = String(row.mac ?? row.id ?? "").trim();
    if (!mac) continue;
    const estimated = row.estimated ?? row.rate_estimated ?? true;
    ticks.push({
      mac,
      downBps: toNonNegative(row.down_bps ?? row.downBps),
      upBps: toNonNegative(row.up_bps ?? row.upBps),
      estimated: estimated !== false,
    });
  }
  return ticks;
}

/**
 * Merge `rates-tick` samples into UI rows by MAC (case-insensitive),
 * appending downlink history. Samples for unseen MACs are ignored: joins
 * arrive via `devices-changed` + `list_devices`, never from the rate feed.
 */
export function mergeRateTicks(prev: UiDevice[], ticks: RateTick[]): UiDevice[] {
  if (ticks.length === 0) return prev;
  const byMac = new Map(ticks.map((t) => [t.mac.toLowerCase(), t]));
  return prev.map((d) => {
    const tick = byMac.get(d.mac.toLowerCase());
    if (!tick) return d;
    const history = [...d.history, tick.downBps];
    while (history.length > HISTORY_LEN) history.shift();
    return {
      ...d,
      downBps: tick.downBps,
      upBps: tick.upBps,
      rateEstimated: tick.estimated,
      history,
    };
  });
}

/** Subscribe to per-tick live rates. Resolves to the unlisten function. */
export function onRatesTick(cb: (ticks: RateTick[]) => void): Promise<UnlistenFn> {
  return listen<unknown>("rates-tick", (event) => cb(normalizeRateTick(event.payload)));
}

/** Subscribe to join/leave transitions. The payload is opaque: refetch. */
export function onDevicesChanged(cb: () => void): Promise<UnlistenFn> {
  return listen<unknown>("devices-changed", () => cb());
}

/**
 * Short provenance label for a backend `HostnameSource` value. Returns null
 * when there is nothing worth showing ("unknown", empty, or absent — e.g.
 * mock rows and "Unknown device" placeholders).
 */
export function hostnameSourceLabel(source: string | undefined): string | null {
  switch ((source ?? "").toLowerCase()) {
    case "mdns":
      return "mDNS";
    case "dhcp":
      return "DHCP";
    case "upnp":
      return "UPnP";
    case "netbios":
      return "NetBIOS";
    case "oui":
    case "vendor":
      return "vendor";
    case "nickname":
      return "nickname";
    case "manual":
      return "local";
    default:
      return null;
  }
}

/**
 * Tooltip for the band pill. Only the local host's band is resolvable (live
 * OS WLAN association / interface kind); remote radios stay Unknown because
 * ARP carries no 802.11 metadata and the router exposes no band fields.
 */
export function bandTitle(band: Band, live: boolean): string {
  if (!live) return `Connection band (mock): ${band}`;
  if (band === "Unknown") {
    return "Band unknown — remote radio bands aren't observable from this host (no 802.11 metadata in ARP, no band fields from the router)";
  }
  return `Band from this device's live network interface: ${band}`;
}

/**
 * In-app honest-limit note (ask 10): estimated-vs-measured policy plus the
 * switched-LAN capture limit. Rendered under the device table; slice-tests
 * owns the canonical README wording and may replace this text.
 */
export const HONEST_LIMIT_NOTE =
  "Rates marked ~ are estimates, not measurements: on a switched LAN this host " +
  "cannot see per-device traffic without router polling, so estimated rows show " +
  "0 with ~ and are never saved to history. Whole-network dish/uplink totals " +
  "are context only and are never attributed to a device.";
