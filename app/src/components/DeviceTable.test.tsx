import { cleanup, fireEvent, render, screen } from "@testing-library/react";
import { afterEach, describe, expect, it, vi } from "vitest";
import emptyFixture from "../../tests/fixtures/empty.json";
import type { MockDevice } from "../lib/mockStarlink";
import DeviceTable from "./DeviceTable";

// Vitest runs without globals, so @testing-library's auto-cleanup is off:
// unmount after every test to keep queries scoped to one render.
afterEach(() => cleanup());

function device(overrides: Partial<MockDevice> = {}): MockDevice {
  return {
    id: "aa:bb:cc:00:11:22",
    name: "Test Device",
    mac: "aa:bb:cc:00:11:22",
    ip: "192.168.1.50",
    band: "5 GHz",
    online: true,
    upBps: 250_000,
    downBps: 1_500_000,
    totalUp: 3_100_000_000,
    totalDown: 48_000_000_000,
    history: [1_000_000, 1_500_000],
    rateEstimated: false,
    hostnameSource: "mdns",
    ...overrides,
  };
}

describe("DeviceTable empty state (ask 9)", () => {
  it("renders a clear message and no rows when no devices are seen", () => {
    expect(emptyFixture.devices).toHaveLength(0);
    render(<DeviceTable devices={[]} onBlock={() => {}} live={true} />);
    expect(screen.getByText(/No devices seen yet/)).toBeDefined();
    expect(screen.queryByRole("table")).toBeNull();
  });
});

describe("DeviceTable rows", () => {
  it("renders name, uppercased MAC, IP, band, and status", () => {
    render(<DeviceTable devices={[device()]} onBlock={() => {}} live={true} />);
    expect(screen.getByText("Test Device")).toBeDefined();
    expect(screen.getByText("AA:BB:CC:00:11:22")).toBeDefined();
    expect(screen.getByText("192.168.1.50")).toBeDefined();
    expect(screen.getByText("5 GHz")).toBeDefined();
    expect(screen.getByText("Online")).toBeDefined();
  });

  it("shows provenance only in live mode", () => {
    const { rerender } = render(<DeviceTable devices={[device()]} onBlock={() => {}} live={true} />);
    expect(screen.getByText(/via mDNS/)).toBeDefined();
    rerender(<DeviceTable devices={[device()]} onBlock={() => {}} live={false} />);
    expect(screen.queryByText(/via mDNS/)).toBeNull();
  });

  it("badges estimated rows with ~ in live mode only", () => {
    const estimated = device({ rateEstimated: true });
    const { rerender, container } = render(
      <DeviceTable devices={[estimated]} onBlock={() => {}} live={true} />,
    );
    // One ~ per arrow (down + up).
    expect(container.querySelectorAll(".wumd-est")).toHaveLength(2);
    rerender(<DeviceTable devices={[estimated]} onBlock={() => {}} live={false} />);
    expect(container.querySelectorAll(".wumd-est")).toHaveLength(0);
  });

  it("shows no ~ for measured rows", () => {
    const { container } = render(
      <DeviceTable devices={[device({ rateEstimated: false })]} onBlock={() => {}} live={true} />,
    );
    expect(container.querySelectorAll(".wumd-est")).toHaveLength(0);
  });

  it("renders offline devices idle with no rates", () => {
    render(<DeviceTable devices={[device({ online: false })]} onBlock={() => {}} live={true} />);
    expect(screen.getByText("— idle —")).toBeDefined();
    expect(screen.getByText("Offline")).toBeDefined();
  });

  it("fires onBlock with the exact device when Block is clicked", () => {
    const onBlock = vi.fn();
    const d = device();
    render(<DeviceTable devices={[d]} onBlock={onBlock} live={true} />);
    fireEvent.click(screen.getByRole("button", { name: "How to block Test Device" }));
    expect(onBlock).toHaveBeenCalledTimes(1);
    expect(onBlock).toHaveBeenCalledWith(d);
  });
});
