import { useCallback, useEffect, useRef, useState } from "react";
import { makeMockDevices, tickMockRates } from "../lib/mockStarlink";
import {
  listDevices,
  mergeRateTicks,
  onDevicesChanged,
  rescanDevices,
  setNickname,
  toUiDevices,
  type RateTick,
  type UiDevice,
} from "../lib/tauri";

export interface UseDevicesOptions {
  live: boolean;
  /** True once `rates-tick` drives rates; the list poll slows to presence duty. */
  eventsLive?: boolean;
  pollMs?: number;
  slowPollMs?: number;
}

export interface DevicesState {
  devices: UiDevice[];
  error: string | null;
  scanning: boolean;
  /** Sustained backend failure with no rows: render the offline empty state. */
  captureOffline: boolean;
  refresh: () => Promise<void>;
  rescan: () => Promise<void>;
  rename: (mac: string, nickname: string) => Promise<void>;
  applyRates: (ticks: RateTick[]) => void;
}

/** Consecutive poll failures before rows clear to the offline empty state. */
const OFFLINE_AFTER_FAILURES = 3;

function errorMessage(e: unknown): string {
  return e instanceof Error ? e.message : String(e);
}

/**
 * Device list owner: mock fixtures in Vite preview, `list_devices` polling
 * plus `devices-changed` refetch in live mode. `applyRates` merges
 * `rates-tick` samples between polls; when events are live the poll slows
 * to presence duty instead of stopping, so joins/leaves still converge.
 */
export function useDevices({
  live,
  eventsLive = false,
  pollMs = 1500,
  slowPollMs = 15000,
}: UseDevicesOptions): DevicesState {
  const [devices, setDevices] = useState<UiDevice[]>(() => (live ? [] : makeMockDevices()));
  const [error, setError] = useState<string | null>(null);
  const [scanning, setScanning] = useState(false);
  const [captureOffline, setCaptureOffline] = useState(false);
  const failures = useRef(0);

  const refresh = useCallback(async () => {
    if (!live) return;
    try {
      const rows = await listDevices(false);
      setDevices((prev) => toUiDevices(prev, rows));
      setError(null);
      setCaptureOffline(false);
      failures.current = 0;
    } catch (e) {
      const message = errorMessage(e);
      setError(message);
      throw e instanceof Error ? e : new Error(message);
    }
  }, [live]);

  const rescan = useCallback(async () => {
    if (!live || scanning) return;
    setScanning(true);
    try {
      const rows = await rescanDevices(false);
      setDevices((prev) => toUiDevices(prev, rows));
      setError(null);
      setCaptureOffline(false);
      failures.current = 0;
    } catch (e) {
      setError(errorMessage(e));
    } finally {
      setScanning(false);
    }
  }, [live, scanning]);

  const rename = useCallback(
    async (mac: string, nickname: string) => {
      if (!live) return;
      await setNickname(mac, nickname);
      await refresh();
    },
    [live, refresh],
  );

  const applyRates = useCallback((ticks: RateTick[]) => {
    if (ticks.length === 0) return;
    setDevices((prev) => mergeRateTicks(prev, ticks));
  }, []);

  useEffect(() => {
    if (!live) {
      const id = window.setInterval(() => {
        setDevices((prev) => tickMockRates(prev));
      }, pollMs);
      return () => window.clearInterval(id);
    }
    let cancelled = false;
    let unlisten: (() => void) | null = null;
    const poll = () => {
      void refresh().catch(() => {
        // refresh() already recorded the error; clear to the honest
        // offline empty state only on sustained failure, never on a blip.
        if (cancelled) return;
        failures.current += 1;
        if (failures.current >= OFFLINE_AFTER_FAILURES) {
          setDevices([]);
          setCaptureOffline(true);
        }
      });
    };
    poll();
    const id = window.setInterval(poll, eventsLive ? slowPollMs : pollMs);
    void onDevicesChanged(() => {
      if (!cancelled) poll();
    })
      .then((u) => {
        if (cancelled) u();
        else unlisten = u;
      })
      .catch(() => {
        /* Event bridge unavailable; the poll covers joins/leaves. */
      });
    return () => {
      cancelled = true;
      window.clearInterval(id);
      unlisten?.();
    };
  }, [live, eventsLive, pollMs, slowPollMs, refresh]);

  return { devices, error, scanning, captureOffline, refresh, rescan, rename, applyRates };
}
