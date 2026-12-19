/**
 * Mock Starlink-fed data for the UI shell. Shapes mirror the planned Tauri
 * bridge (PLAN.md): MAC is the stable identity, live rates tick like the
 * future `rates-tick` event, history series feed the trend graphs.
 *
 * Identities mirror `tests/fixtures/lan-sample.json` (same MACs/IPs/names)
 * so mock renders look like seeded renders — but mocks never count as
 * evidence. Proof comes from the fixtures plus `cargo test` / `npm test`.
 */

export type Band = "2.4 GHz" | "5 GHz" | "6 GHz" | "Ethernet" | "Unknown";

export interface MockDevice {
  id: string;
  name: string;
  mac: string;
  ip: string;
  band: Band;
  online: boolean;
  /** live bits-per-second */
  upBps: number;
  downBps: number;
  /** session totals in bytes */
  totalUp: number;
  totalDown: number;
  /** 24 samples of downlink history (bits-per-second) for trend graphs */
  history: number[];
  /**
   * True when live rates are placeholders, not measurements (remote device
   * without router polling, or unreadable local counters). Mock rows omit it.
   */
  rateEstimated?: boolean;
  /**
   * Lowercase backend `HostnameSource` ("mdns" | "dhcp" | "upnp" | "manual" |
   * "unknown"): how the display name was discovered. Mock rows omit it.
   */
  hostnameSource?: string;
}

/** Deterministic PRNG (mulberry32) so mock data is stable per load. */
function rng(seed: number): () => number {
  let a = seed >>> 0;
  return () => {
    a |= 0;
    a = (a + 0x6d2b79f5) | 0;
    let t = Math.imul(a ^ (a >>> 15), 1 | a);
    t = (t + Math.imul(t ^ (t >>> 7), 61 | t)) ^ t;
    return ((t ^ (t >>> 14)) >>> 0) / 4294967296;
  };
}

function makeHistory(seed: number, base: number, peak: number): number[] {
  const rand = rng(seed);
  const pts: number[] = [];
  for (let i = 0; i < 24; i++) {
    const wave = 0.55 + 0.45 * Math.sin((i / 23) * Math.PI * 2 + seed);
    const spike = rand() > 0.86 ? peak * rand() : 0;
    pts.push(Math.round(base * wave + spike));
  }
  return pts;
}

const MBPS = 1_000_000;

function device(
  seed: number,
  name: string,
  mac: string,
  ip: string,
  band: Band,
  online: boolean,
  baseDown: number,
  baseUp: number,
  hostnameSource?: string,
): MockDevice {
  const rand = rng(seed * 7919 + 13);
  return {
    id: mac,
    name,
    mac,
    ip,
    band,
    online,
    hostnameSource,
    upBps: online ? Math.round(baseUp * (0.7 + rand() * 0.6)) : 0,
    downBps: online ? Math.round(baseDown * (0.7 + rand() * 0.6)) : 0,
    totalUp: Math.round(baseUp * 900 * (0.8 + rand() * 0.4)),
    totalDown: Math.round(baseDown * 3600 * (0.8 + rand() * 0.4)),
    history: online ? makeHistory(seed, baseDown, baseDown * 2.2) : makeHistory(seed, baseDown * 0.3, baseDown),
  };
}

export function makeMockDevices(): MockDevice[] {
  return [
    device(1, "Living-Room TV", "a4:5e:60:c1:09:f2", "192.168.1.21", "5 GHz", true, 18 * MBPS, 1.2 * MBPS, "mdns"),
    device(2, "Don's MacBook", "f0:18:98:3b:77:aa", "192.168.1.34", "5 GHz", true, 6.4 * MBPS, 2.8 * MBPS, "dhcp"),
    device(3, "Office PC", "8c:16:45:d2:11:0b", "192.168.1.12", "Ethernet", true, 2.1 * MBPS, 0.9 * MBPS, "mdns"),
    device(4, "Kitchen Echo", "44:65:0d:9e:52:c7", "192.168.1.45", "2.4 GHz", true, 0.4 * MBPS, 0.2 * MBPS, "upnp"),
    device(5, "Kid's iPad", "7c:2f:80:44:bd:19", "192.168.1.52", "5 GHz", true, 9.8 * MBPS, 0.7 * MBPS, "mdns"),
    device(6, "Garage Camera", "b8:27:eb:6f:03:5d", "192.168.1.61", "2.4 GHz", true, 0.3 * MBPS, 1.6 * MBPS),
    device(7, "Guest Phone", "3e:22:fb:10:98:74", "192.168.1.70", "2.4 GHz", false, 0, 0, "dhcp"),
    device(8, "Old Laptop", "00:1a:2b:3c:4d:5e", "192.168.1.81", "5 GHz", false, 0, 0),
  ];
}

/** Jitter live rates ±25% each tick, like a `rates-tick` event would. */
export function tickMockRates(prev: MockDevice[]): MockDevice[] {
  return prev.map((d) => {
    if (!d.online) return d;
    const jitter = (v: number) => Math.max(0, Math.round(v * (0.75 + Math.random() * 0.5)));
    return { ...d, upBps: jitter(d.upBps), downBps: jitter(d.downBps) };
  });
}

export interface NetworkTotals {
  upBps: number;
  downBps: number;
  totalUp: number;
  totalDown: number;
  online: number;
  total: number;
}

export function sumTotals(devices: MockDevice[]): NetworkTotals {
  return devices.reduce<NetworkTotals>(
    (acc, d) => ({
      upBps: acc.upBps + d.upBps,
      downBps: acc.downBps + d.downBps,
      totalUp: acc.totalUp + d.totalUp,
      totalDown: acc.totalDown + d.totalDown,
      online: acc.online + (d.online ? 1 : 0),
      total: acc.total + 1,
    }),
    { upBps: 0, downBps: 0, totalUp: 0, totalDown: 0, online: 0, total: 0 },
  );
}
