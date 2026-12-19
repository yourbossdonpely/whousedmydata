import { useEffect, useState } from "react";
import { onRatesTick, type RateTick } from "../lib/tauri";

export interface RatesState {
  /** Latest normalized samples (identity changes on every tick). */
  ticks: RateTick[];
  /** True once at least one `rates-tick` event has arrived. */
  eventsLive: boolean;
  tickCount: number;
}

const EMPTY: RateTick[] = [];

/**
 * Subscribe to `rates-tick` in live mode; inert in mock mode. A missed or
 * absent event bridge is not fatal: the `list_devices` poll inside
 * `useDevices` carries live rates as fallback.
 */
export function useRates(live: boolean): RatesState {
  const [ticks, setTicks] = useState<RateTick[]>(EMPTY);
  const [tickCount, setTickCount] = useState(0);

  useEffect(() => {
    if (!live) return;
    let cancelled = false;
    let unlisten: (() => void) | null = null;
    void onRatesTick((samples) => {
      if (cancelled) return;
      setTicks(samples);
      setTickCount((c) => c + 1);
    })
      .then((u) => {
        if (cancelled) u();
        else unlisten = u;
      })
      .catch(() => {
        /* Event bridge unavailable; the list_devices poll covers live rates. */
      });
    return () => {
      cancelled = true;
      unlisten?.();
    };
  }, [live]);

  return { ticks, eventsLive: tickCount > 0, tickCount };
}
