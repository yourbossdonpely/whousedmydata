/**
 * Tauri bridge: typed invoke wrappers for the 7 Rust commands plus
 * conversion of live rows into the UI device model.
 *
 * Live mode is active only when `window.__TAURI__` exists (running inside
 * the Tauri shell). Otherwise App.tsx falls back to mockStarlink.ts.
 */
import { invoke } from "@tauri-apps/api/core";
import type { Band, MockDevice } from "./mockStarlink";

declare global {
  interface Window {
    __TAURI__?: unknown;
  }
}

export function isTauriRuntime(): boolean {
  return typeof window !== "undefined" && "__TAURI__" in window;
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

/** Arg names must match the Rust command signatures exactly. */
export function listDevices(includeMock: boolean): Promise<TauriDevice[]> {
  return invoke<TauriDevice[]>("list_devices", { include_mock: includeMock });
}

export function rescanDevices(includeMock: boolean): Promise<TauriDevice[]> {
  return invoke<TauriDevice[]>("rescan_devices", { include_mock: includeMock });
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
  return invoke<BlockCard>("block_card", { device_name: deviceName, mac, ip });
}

export function routerProbeNote(): Promise<string> {
  return invoke<string>("router_probe_note");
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
 * Merge live Tauri rows into UI devices, preserving each MAC's downlink
 * history across ticks and appending the newest sample. History starts
 * sparse for freshly seen devices and fills as ticks arrive.
 */
export function toUiDevices(prev: MockDevice[], rows: TauriDevice[]): MockDevice[] {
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
    } satisfies MockDevice;
  });
}
