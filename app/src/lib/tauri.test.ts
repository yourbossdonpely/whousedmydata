import { describe, expect, it } from "vitest";
import type { MockDevice } from "./mockStarlink";
import {
  bandTitle,
  hostnameSourceLabel,
  isTauriRuntime,
  toUiDevices,
  type TauriDevice,
} from "./tauri";

function row(overrides: Partial<TauriDevice> = {}): TauriDevice {
  return {
    name: "Test Device",
    mac: "aa:bb:cc:00:11:22",
    ip: "192.168.1.50",
    band: "5ghz",
    online: true,
    down_bps: 1_500_000,
    up_bps: 250_000,
    rate_estimated: false,
    total_down_bytes: 48_000_000_000,
    total_up_bytes: 3_100_000_000,
    hostname_source: "mdns",
    last_seen: "2026-12-19T00:00:00Z",
    ...overrides,
  };
}

describe("toUiDevices", () => {
  it("maps every backend band label, defaulting to Unknown", () => {
    const bands = ["2.4ghz", "5ghz", "6ghz", "ethernet", "unknown"] as const;
    const rows = bands.map((band, i) => row({ mac: `aa:bb:cc:00:00:0${i}`, band }));
    const ui = toUiDevices([], rows);
    expect(ui.map((d) => d.band)).toEqual(["2.4 GHz", "5 GHz", "6 GHz", "Ethernet", "Unknown"]);
  });

  it("maps an unexpected band value to Unknown instead of crashing", () => {
    const ui = toUiDevices([], [row({ band: "wifi7" as TauriDevice["band"] })]);
    expect(ui[0].band).toBe("Unknown");
  });

  it("clamps negative counters to zero and rounds", () => {
    const ui = toUiDevices([], [row({ down_bps: -5, up_bps: 10.6, total_down_bytes: -1 })]);
    expect(ui[0].downBps).toBe(0);
    expect(ui[0].upBps).toBe(11);
    expect(ui[0].totalDown).toBe(0);
  });

  it("keys history by MAC and appends the newest sample", () => {
    const prev: MockDevice[] = [
      { ...rowAsDevice(), mac: "aa:bb:cc:00:11:22", history: [100, 200] },
    ];
    const ui = toUiDevices(prev, [row({ down_bps: 300 })]);
    expect(ui[0].history).toEqual([100, 200, 300]);
  });

  it("starts fresh devices with a sparse one-sample history", () => {
    const ui = toUiDevices([], [row({ down_bps: 42 })]);
    expect(ui[0].history).toEqual([42]);
  });

  it("caps history at 24 samples, dropping the oldest", () => {
    const prev: MockDevice[] = [
      { ...rowAsDevice(), history: Array.from({ length: 24 }, (_, i) => i) },
    ];
    const ui = toUiDevices(prev, [row({ down_bps: 99 })]);
    expect(ui[0].history).toHaveLength(24);
    expect(ui[0].history[23]).toBe(99);
    expect(ui[0].history[0]).toBe(1);
  });

  it("defaults a missing rate_estimated flag to true (honest until measured)", () => {
    const bare = row();
    delete (bare as Partial<TauriDevice>).rate_estimated;
    expect(toUiDevices([], [bare])[0].rateEstimated).toBe(true);
  });

  it("passes hostname provenance through to the UI model", () => {
    const ui = toUiDevices([], [row({ hostname_source: "dhcp" })]);
    expect(ui[0].hostnameSource).toBe("dhcp");
    expect(ui[0].id).toBe(ui[0].mac);
  });
});

function rowAsDevice(): MockDevice {
  return {
    id: "aa:bb:cc:00:11:22",
    name: "Test Device",
    mac: "aa:bb:cc:00:11:22",
    ip: "192.168.1.50",
    band: "5 GHz",
    online: true,
    upBps: 0,
    downBps: 0,
    totalUp: 0,
    totalDown: 0,
    history: [],
  };
}

describe("hostnameSourceLabel", () => {
  it("labels known sources and hides the rest", () => {
    expect(hostnameSourceLabel("mdns")).toBe("mDNS");
    expect(hostnameSourceLabel("DHCP")).toBe("DHCP");
    expect(hostnameSourceLabel("upnp")).toBe("UPnP");
    expect(hostnameSourceLabel("manual")).toBe("local");
    expect(hostnameSourceLabel("netbios")).toBe("NetBIOS");
    expect(hostnameSourceLabel("oui")).toBe("vendor");
    expect(hostnameSourceLabel("nickname")).toBe("nickname");
    expect(hostnameSourceLabel("unknown")).toBeNull();
    expect(hostnameSourceLabel("llmnr")).toBeNull();
    expect(hostnameSourceLabel("")).toBeNull();
    expect(hostnameSourceLabel(undefined)).toBeNull();
  });
});

describe("bandTitle", () => {
  it("explains mock, unknown, and resolved bands", () => {
    expect(bandTitle("5 GHz", false)).toContain("mock");
    expect(bandTitle("Unknown", true)).toContain("Band unknown");
    expect(bandTitle("Ethernet", true)).toContain("Ethernet");
  });
});

describe("isTauriRuntime", () => {
  it("is false outside the Tauri shell and true inside it", () => {
    const w = window as unknown as Record<string, unknown>;
    expect(isTauriRuntime()).toBe(false);
    w.__TAURI_INTERNALS__ = {};
    expect(isTauriRuntime()).toBe(true);
    delete w.__TAURI_INTERNALS__;
    expect(isTauriRuntime()).toBe(false);
    w.__TAURI__ = {};
    expect(isTauriRuntime()).toBe(true);
    delete w.__TAURI__;
    expect(isTauriRuntime()).toBe(false);
  });
});
