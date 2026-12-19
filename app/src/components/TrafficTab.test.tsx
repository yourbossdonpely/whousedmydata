import { cleanup, render, screen, within } from "@testing-library/react";
import { afterEach, describe, expect, it } from "vitest";
import type { MockDevice } from "../lib/mockStarlink";
import type { DeviceRollups } from "../lib/tauri";
import TrafficTab from "./TrafficTab";

// Vitest runs without globals, so @testing-library's auto-cleanup is off:
// unmount after every test to keep queries scoped to one render.
afterEach(() => cleanup());

const GB = 1024 ** 3;

function device(): MockDevice {
  return {
    id: "aa:bb:cc:00:11:22",
    name: "Test Device",
    mac: "aa:bb:cc:00:11:22",
    ip: "192.168.1.50",
    band: "5 GHz",
    online: true,
    upBps: 250_000,
    downBps: 1_500_000,
    totalUp: 3 * GB,
    totalDown: 4 * GB,
    history: [1_000_000, 1_500_000],
    rateEstimated: false,
    hostnameSource: "mdns",
  };
}

function rollup(mac: string): DeviceRollups {
  return {
    mac,
    weekly: { mac, down_bytes: GB, up_bytes: 2 * GB, sample_count: 10 },
    monthly: { mac, down_bytes: 3 * GB, up_bytes: 4 * GB, sample_count: 20 },
  };
}

describe("TrafficTab networkTotals", () => {
  it("prefers provided networkTotals over summed per-device rollups", () => {
    const d = device();
    render(
      <TrafficTab
        devices={[d]}
        rollups={{ [d.mac]: rollup(d.mac) }}
        gateway={null}
        interfaces={[]}
        routerNote=""
        live={false}
        networkTotals={{
          weekly: { downBytes: 5 * GB, upBytes: 6 * GB, sampleCount: 100 },
          monthly: { downBytes: 50 * GB, upBytes: 60 * GB, sampleCount: 200 },
        }}
      />,
    );
    const weekly = screen.getByRole("region", { name: "Last 7 days" });
    expect(within(weekly).getByText("5.0 GB")).toBeDefined();
    expect(within(weekly).getByText("6.0 GB")).toBeDefined();
    expect(within(weekly).queryByText("1.0 GB")).toBeNull();
    const monthly = screen.getByRole("region", { name: "Last 30 days" });
    expect(within(monthly).getByText("50.0 GB")).toBeDefined();
    expect(within(monthly).getByText("60.0 GB")).toBeDefined();
    expect(within(monthly).queryByText("3.0 GB")).toBeNull();
  });

  it("falls back to summed rollups for each null side", () => {
    const d = device();
    render(
      <TrafficTab
        devices={[d]}
        rollups={{ [d.mac]: rollup(d.mac) }}
        gateway={null}
        interfaces={[]}
        routerNote=""
        live={false}
        networkTotals={{
          weekly: null,
          monthly: { downBytes: 50 * GB, upBytes: 60 * GB, sampleCount: 200 },
        }}
      />,
    );
    const weekly = screen.getByRole("region", { name: "Last 7 days" });
    expect(within(weekly).getByText("1.0 GB")).toBeDefined();
    expect(within(weekly).getByText("2.0 GB")).toBeDefined();
    const monthly = screen.getByRole("region", { name: "Last 30 days" });
    expect(within(monthly).getByText("50.0 GB")).toBeDefined();
  });

  it("falls back to summed rollups when networkTotals is omitted", () => {
    const d = device();
    render(
      <TrafficTab
        devices={[d]}
        rollups={{ [d.mac]: rollup(d.mac) }}
        gateway={null}
        interfaces={[]}
        routerNote=""
        live={false}
      />,
    );
    const weekly = screen.getByRole("region", { name: "Last 7 days" });
    expect(within(weekly).getByText("1.0 GB")).toBeDefined();
    expect(within(weekly).getByText("2.0 GB")).toBeDefined();
    const monthly = screen.getByRole("region", { name: "Last 30 days" });
    expect(within(monthly).getByText("3.0 GB")).toBeDefined();
    expect(within(monthly).getByText("4.0 GB")).toBeDefined();
  });
});
