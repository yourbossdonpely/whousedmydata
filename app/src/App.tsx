import { useCallback, useEffect, useMemo, useRef, useState } from "react";
import TrafficLights from "./components/TrafficLights";
import DeviceTable from "./components/DeviceTable";
import TrafficTab from "./components/TrafficTab";
import BlockHelper from "./components/BlockHelper";
import type { BlockInfo as PanelBlockInfo } from "./components/BlockHelper";
import AlertsPanel from "./components/AlertsPanel";
import type { AlertItem } from "./components/AlertsPanel";
import SettingsPanel from "./components/SettingsPanel";
import type { AppSettings as PanelSettings } from "./components/SettingsPanel";
import UpdatePanel from "./components/UpdatePanel";
import {
  INITIAL_UPDATE_STATE,
  MOCK_UPDATE_MESSAGE,
  checkForUpdates,
  downloadAndInstall,
  relaunchApp,
  type UpdateState,
} from "./lib/updater";
import type { HistoryPoint as GraphHistoryPoint } from "./components/UsageGraphs";
import type { PeriodTotals } from "./components/TotalsCards";
import { useDevices } from "./hooks/useDevices";
import { useRates } from "./hooks/useRates";
import { formatBytes, formatRate } from "./lib/format";
import { sumTotals } from "./lib/mockStarlink";
import {
  blockCard,
  deviceRollups,
  exportUsage,
  getBlockInfo,
  getGateway,
  getHistory,
  getSettings,
  getTotals,
  isTauriRuntime,
  listAlerts,
  listInterfaces,
  routerProbeNote,
  setSettings,
  HONEST_LIMIT_NOTE,
  type AppSettings as BackendSettings,
  type DeviceAlert,
  type DeviceRollups,
  type GatewayInfo,
  type HistoryGranularity,
  type HistoryPoint as BackendHistoryPoint,
  type InterfaceInfo,
  type TotalsResponse,
  type UiDevice,
} from "./lib/tauri";
import "./App.css";

type Tab = "devices" | "traffic" | "alerts" | "settings";

const ROLLUP_MS = 15_000;
const HISTORY_HOURLY_LIMIT = 24;
const HISTORY_DAILY_LIMIT = 30;

const DEFAULT_UI_SETTINGS: PanelSettings = {
  pollIntervalMs: 1500,
  thresholdBytesPerDay: null,
  alertsEnabled: true,
};

const POLL_CHOICES = [1000, 1500, 3000, 5000];

function clampPoll(ms: number): number {
  return POLL_CHOICES.reduce((a, b) => (Math.abs(b - ms) < Math.abs(a - ms) ? b : a));
}

function labelHistory(tsUnix: number, granularity: HistoryGranularity): string {
  const d = new Date(tsUnix * 1000);
  return granularity === "hourly"
    ? d.toLocaleString([], { month: "numeric", day: "numeric", hour: "numeric" })
    : d.toLocaleDateString([], { month: "short", day: "numeric" });
}

/** Sum per-device `get_history` series into one network series by timestamp. */
function mergeHistory(
  series: BackendHistoryPoint[][],
  granularity: HistoryGranularity,
  limit: number,
): GraphHistoryPoint[] {
  const sums = new Map<number, { down: number; up: number }>();
  for (const points of series) {
    for (const p of points) {
      const cur = sums.get(p.ts_unix) ?? { down: 0, up: 0 };
      cur.down += Math.max(0, p.down_bytes);
      cur.up += Math.max(0, p.up_bytes);
      sums.set(p.ts_unix, cur);
    }
  }
  return [...sums.entries()]
    .sort((a, b) => a[0] - b[0])
    .slice(-limit)
    .map(([ts, v]) => ({ label: labelHistory(ts, granularity), downBytes: v.down, upBytes: v.up }));
}

/** Percent change of the last 7 daily buckets vs the prior 7; null when short. */
function weeklyDeltaPct(points: GraphHistoryPoint[]): number | null {
  if (points.length < 14) return null;
  const cur = points.slice(-7).reduce((a, p) => a + p.downBytes + p.upBytes, 0);
  const prev = points.slice(-14, -7).reduce((a, p) => a + p.downBytes + p.upBytes, 0);
  if (prev <= 0) return null;
  return ((cur - prev) / prev) * 100;
}

/** Card-ready period totals from a `get_totals` response; null when the fetch failed. */
function toPeriodTotals(t: TotalsResponse | null): PeriodTotals | null {
  if (!t) return null;
  return {
    downBytes: t.down_bytes,
    upBytes: t.up_bytes,
    sampleCount: t.sample_count,
  };
}

/** Percent change of the trailing window vs the previous window over down+up bytes. */
function totalsDeltaPct(t: TotalsResponse | null): number | null {
  if (!t) return null;
  const prev = t.prev_down_bytes + t.prev_up_bytes;
  if (prev <= 0) return null;
  const cur = t.down_bytes + t.up_bytes;
  return ((cur - prev) / prev) * 100;
}

function mapAlert(row: DeviceAlert): AlertItem {
  const kindText = row.kind.toLowerCase();
  const kind: AlertItem["kind"] = kindText.includes("threshold")
    ? "threshold"
    : kindText.includes("off")
      ? "offline"
      : "join";
  const who = row.mac ? ` (${row.mac.toUpperCase()})` : "";
  const title =
    kind === "join"
      ? `New device joined${who}`
      : kind === "threshold"
        ? `Usage threshold crossed${who}`
        : `Device went offline${who}`;
  return {
    id: String(row.id),
    kind,
    title,
    detail: row.message,
    at: new Date(row.ts_unix * 1000).toISOString(),
  };
}

/** Backend settings arrive as strings; unparsable values fall back. */
function numSetting(s: BackendSettings, key: string): number | null {
  const raw = s[key];
  if (raw === undefined) return null;
  const n = Number(raw);
  return Number.isFinite(n) && n > 0 ? n : null;
}

function fromBackendSettings(s: BackendSettings): PanelSettings {
  const poll = numSetting(s, "poll_interval_ms");
  const thr = numSetting(s, "threshold_bytes_per_day");
  return {
    pollIntervalMs: clampPoll(poll ?? 1500),
    thresholdBytesPerDay: thr === null ? null : Math.round(thr),
    alertsEnabled: (s["alerts_enabled"] ?? "true") !== "false",
  };
}

function App() {
  // Live inside the Tauri shell, mock fallback in plain Vite/browser.
  const [mode] = useState<"live" | "mock">(() => (isTauriRuntime() ? "live" : "mock"));
  const live = mode === "live";
  const [tab, setTab] = useState<Tab>("devices");

  // Live rates: `rates-tick` events when the backend emits them, with the
  // list_devices poll inside useDevices as fallback (slowed to presence
  // duty once events arrive).
  const { ticks, eventsLive } = useRates(live);
  const [uiSettings, setUiSettings] = useState<PanelSettings>(DEFAULT_UI_SETTINGS);
  const { devices, error, scanning, captureOffline, rescan, rename, applyRates } = useDevices({
    live,
    eventsLive,
    pollMs: uiSettings.pollIntervalMs,
  });

  const [rollups, setRollups] = useState<Record<string, DeviceRollups>>({});
  const [gateway, setGateway] = useState<GatewayInfo | null>(null);
  const [interfaces, setInterfaces] = useState<InterfaceInfo[]>([]);
  const [routerNote, setRouterNote] = useState("");
  const [blockInfo, setBlockInfo] = useState<PanelBlockInfo | null>(null);
  const [copied, setCopied] = useState(false);
  const [panelError, setPanelError] = useState<string | null>(null);

  // Traffic-tab history + totals seams (filled from get_history/get_totals).
  const [hourly, setHourly] = useState<GraphHistoryPoint[]>([]);
  const [daily, setDaily] = useState<GraphHistoryPoint[]>([]);
  const [networkTotals, setNetworkTotals] = useState<{
    weekly: PeriodTotals | null;
    monthly: PeriodTotals | null;
  } | null>(null);
  const [backendWeeklyDelta, setBackendWeeklyDelta] = useState<number | null>(null);
  const [backendMonthlyDelta, setBackendMonthlyDelta] = useState<number | null>(null);

  // Alerts + settings (polish views).
  const [alerts, setAlerts] = useState<AlertItem[]>([]);
  const [exporting, setExporting] = useState(false);
  const [exportNote, setExportNote] = useState<string | null>(null);
  const dismissedAlerts = useRef<Set<string>>(new Set());
  const alertsLoaded = useRef(false);
  const backendSettings = useRef<BackendSettings | null>(null);

  // In-app updates (Tauri shell only; mock mode shows the inert card).
  const [updateState, setUpdateState] = useState<UpdateState>(INITIAL_UPDATE_STATE);

  // Merge each rates-tick into the rows (live arrows + network total).
  useEffect(() => {
    if (live) applyRates(ticks);
  }, [live, ticks, applyRates]);

  const devicesRef = useRef(devices);
  devicesRef.current = devices;

  const refreshRollups = useCallback(async () => {
    const macs = devicesRef.current.map((d) => d.mac);
    if (macs.length === 0) return;
    try {
      const results = await Promise.all(macs.map((mac) => deviceRollups(mac)));
      setRollups((prev) => {
        const next = { ...prev };
        for (const r of results) {
          if (r) next[r.mac] = r;
        }
        return next;
      });
    } catch {
      /* SQLite read failed; session totals still render */
    }
  }, []);

  // Live-only metadata: gateway, interfaces, router note, SQLite rollups.
  useEffect(() => {
    if (!live) return;
    let cancelled = false;
    void (async () => {
      try {
        const [gw, ifs, note] = await Promise.all([getGateway(), listInterfaces(), routerProbeNote()]);
        if (cancelled) return;
        setGateway(gw);
        setInterfaces(ifs);
        setRouterNote(note);
      } catch (e) {
        if (!cancelled) setPanelError(e instanceof Error ? e.message : String(e));
      }
    })();
    void refreshRollups();
    const id = window.setInterval(() => void refreshRollups(), ROLLUP_MS);
    return () => {
      cancelled = true;
      window.clearInterval(id);
    };
  }, [live, refreshRollups]);

  // Refresh SQLite totals + history when the Traffic tab is opened.
  useEffect(() => {
    if (!live || tab !== "traffic") return;
    void refreshRollups();
    let cancelled = false;
    void (async () => {
      // One network-aggregated series per granularity (mac=null sums the
      // whole network backend-side): last 24 h in hourly buckets, last 30 d
      // in daily buckets. Network trailing totals come from get_totals.
      const until = Math.floor(Date.now() / 1000);
      let h: BackendHistoryPoint[] = [];
      let d: BackendHistoryPoint[] = [];
      try {
        [h, d] = await Promise.all([
          getHistory(null, 3600, until - 24 * 3600, until),
          getHistory(null, 86400, until - 30 * 86400, until),
        ]);
      } catch {
        /* History unavailable; graphs render their empty state. */
      }
      // Totals settle per side: a failed side stays null and its card
      // falls back to summed per-device rollups (or its empty state).
      const [wSettled, mSettled] = await Promise.allSettled([
        getTotals(null, 7),
        getTotals(null, 30),
      ]);
      const w = wSettled.status === "fulfilled" ? wSettled.value : null;
      const m = mSettled.status === "fulfilled" ? mSettled.value : null;
      if (cancelled) return;
      setHourly(mergeHistory([h], "hourly", HISTORY_HOURLY_LIMIT));
      setDaily(mergeHistory([d], "daily", HISTORY_DAILY_LIMIT));
      setNetworkTotals({ weekly: toPeriodTotals(w), monthly: toPeriodTotals(m) });
      setBackendWeeklyDelta(totalsDeltaPct(w));
      setBackendMonthlyDelta(totalsDeltaPct(m));
    })();
    return () => {
      cancelled = true;
    };
  }, [live, tab, refreshRollups]);

  // Alerts: load once in live mode, refresh whenever the tab is opened.
  useEffect(() => {
    if (!live) return;
    if (tab !== "alerts" && alertsLoaded.current) return;
    let cancelled = false;
    void (async () => {
      try {
        const rows = await listAlerts();
        if (cancelled) return;
        alertsLoaded.current = true;
        setAlerts(rows.filter((r) => !dismissedAlerts.current.has(String(r.id))).map(mapAlert));
      } catch {
        /* Alerts unavailable; the panel shows its empty state. */
      }
    })();
    return () => {
      cancelled = true;
    };
  }, [live, tab]);

  // Settings: load once in live mode; mock mode keeps local defaults.
  useEffect(() => {
    if (!live) return;
    let cancelled = false;
    void (async () => {
      try {
        const s = await getSettings();
        if (cancelled) return;
        backendSettings.current = s;
        setUiSettings(fromBackendSettings(s));
      } catch {
        /* Defaults stand until the settings commands land. */
      }
    })();
    return () => {
      cancelled = true;
    };
  }, [live]);

  // Updates: one silent auto-check shortly after live boot, never in mock
  // mode. The idle-guard keeps it from clobbering a user-initiated check.
  useEffect(() => {
    if (!live) return;
    const id = window.setTimeout(() => {
      void checkForUpdates().then((s) => setUpdateState((prev) => (prev.phase === "idle" ? s : prev)));
    }, 2500);
    return () => window.clearTimeout(id);
  }, [live]);

  const handleCheckUpdates = () => {
    if (!live) {
      setUpdateState({ ...INITIAL_UPDATE_STATE, phase: "mock", message: MOCK_UPDATE_MESSAGE });
      return;
    }
    setUpdateState((prev) => ({ ...prev, phase: "checking", message: "Checking for updates…" }));
    void checkForUpdates().then(setUpdateState);
  };

  const handleInstallUpdate = () => {
    if (!live) return;
    void downloadAndInstall(setUpdateState).then(setUpdateState);
  };

  const handleRestartApp = () => {
    if (!live) return;
    void relaunchApp().catch((e: unknown) =>
      setUpdateState((prev) => ({
        ...prev,
        phase: "error",
        message: `Restart failed: ${e instanceof Error ? e.message : String(e)}`,
      })),
    );
  };

  const handleDismissAlert = (id: string) => {
    dismissedAlerts.current.add(id);
    setAlerts((prev) => prev.filter((a) => a.id !== id));
  };

  const handleClearAlerts = () => {
    for (const a of alerts) dismissedAlerts.current.add(a.id);
    setAlerts([]);
  };

  const handleSettingsChange = (next: PanelSettings) => {
    const prev = uiSettings;
    setUiSettings(next);
    if (!live) return;
    const merged: BackendSettings = {
      ...(backendSettings.current ?? {}),
      poll_interval_ms: String(next.pollIntervalMs),
      threshold_bytes_per_day: next.thresholdBytesPerDay === null ? "" : String(next.thresholdBytesPerDay),
      alerts_enabled: String(next.alertsEnabled),
    };
    void setSettings(merged)
      .then((saved) => {
        backendSettings.current = saved;
        setPanelError(null);
      })
      .catch((e: unknown) => {
        setUiSettings(prev);
        setPanelError(`Couldn't save settings: ${e instanceof Error ? e.message : String(e)}`);
      });
  };

  const handleExport = () => {
    if (exporting) return;
    if (!live) {
      setExportNote("Export needs the Tauri shell — run npm run tauri dev.");
      return;
    }
    setExporting(true);
    setExportNote(null);
    // Last-30-day window; the backend returns CSV text and the shell saves
    // it via a download (schema v1: mac,ip,name,down_bytes,up_bytes).
    const until = Math.floor(Date.now() / 1000);
    const since = until - 30 * 86400;
    void exportUsage(since, until)
      .then((csv) => {
        const rows = Math.max(0, csv.trim().split("\n").length - 1);
        const stamp = new Date().toISOString().slice(0, 10).replace(/-/g, "");
        const filename = `whousedmydata-export-month-${stamp}.csv`;
        const url = URL.createObjectURL(new Blob([csv], { type: "text/csv" }));
        const a = document.createElement("a");
        a.href = url;
        a.download = filename;
        a.click();
        URL.revokeObjectURL(url);
        setExportNote(`Saved ${rows} rows to ${filename}`);
      })
      .catch((e: unknown) => setExportNote(`Export failed: ${e instanceof Error ? e.message : String(e)}`))
      .finally(() => setExporting(false));
  };

  const handleBlock = async (device: UiDevice) => {
    setCopied(false);
    setPanelError(null);
    if (!live) {
      // Mock fallback mirrors the block-card shape locally.
      setBlockInfo({
        deviceName: device.name,
        vendor: null,
        mac: device.mac,
        ip: device.ip,
        weekDownBytes: null,
        weekUpBytes: null,
        copyText: `Block ${device.name} — MAC ${device.mac}, IP ${device.ip}`,
        steps: [
          "Open the Starlink app on your phone (same Wi-Fi network).",
          "Go to Settings → Network (or tap the network diagram people icon).",
          `Find "${device.name}" (MAC ${device.mac}, IP ${device.ip}) in the connected-devices list.`,
          "Tap the device → Pause / Block (wording varies by app version).",
          "Return here and rescan: the device should show Offline.",
        ],
      });
      return;
    }
    try {
      const info = await getBlockInfo(device.mac);
      if (info) {
        setBlockInfo({
          deviceName: info.device_name,
          vendor: info.vendor,
          mac: info.mac,
          ip: info.ip,
          weekDownBytes: info.weekly_down_bytes,
          weekUpBytes: info.weekly_up_bytes,
          copyText: info.copy_text,
          steps: info.steps,
        });
        return;
      }
    } catch {
      /* get_block_info not registered yet; fall through to block_card. */
    }
    try {
      const card = await blockCard(device.name, device.mac, device.ip);
      const rollup = rollups[device.mac];
      setBlockInfo({
        deviceName: card.device_name,
        vendor: device.vendor ?? null,
        mac: card.mac,
        ip: card.ip,
        weekDownBytes: rollup?.weekly.down_bytes ?? null,
        weekUpBytes: rollup?.weekly.up_bytes ?? null,
        copyText: card.copy_text,
        steps: card.steps,
      });
    } catch (e) {
      setPanelError(`Block info unavailable: ${e instanceof Error ? e.message : String(e)}`);
    }
  };

  const handleCopy = async () => {
    if (!blockInfo) return;
    try {
      await navigator.clipboard.writeText(blockInfo.copyText);
      setCopied(true);
    } catch {
      setCopied(false);
    }
  };

  const totals = useMemo(() => sumTotals(devices), [devices]);
  const delta = useMemo(() => weeklyDeltaPct(daily), [daily]);
  // Network live-rate totals mix measured + estimated devices; mark them
  // estimated while any online device lacks a live measurement. Session
  // byte totals need no marker: only measured samples are ever persisted.
  const tickerEstimated =
    live && devices.some((d) => d.online && d.rateEstimated === true);

  return (
    <div className="mg-window">
      {/* Floating pill header: traffic lights top-left, title, badge, segmented tabs */}
      <header className="mg-pill-header wumd-header" data-tauri-drag-region>
        <TrafficLights />
        <div className="wumd-title" data-tauri-drag-region>
          <h1>WhoUsedMyData</h1>
          <p>
            Starlink · {totals.online}/{totals.total} devices online
          </p>
        </div>
        <span
          className={`wumd-badge ${live ? "is-live" : "is-mock"}`}
          title={live ? "Live data from the Tauri backend" : "Mock data (Vite preview, no Tauri shell)"}
        >
          <span className={`wumd-badge-dot ${live ? "on" : "off"}`} aria-hidden />
          {live ? "LIVE" : "MOCK"}
        </span>
        <nav className="mg-segtabs wumd-tabs" aria-label="Views">
          <button
            type="button"
            className={tab === "devices" ? "active" : ""}
            onClick={() => setTab("devices")}
          >
            Devices
          </button>
          <button
            type="button"
            className={tab === "traffic" ? "active" : ""}
            onClick={() => setTab("traffic")}
          >
            Traffic
          </button>
          <button
            type="button"
            className={tab === "alerts" ? "active" : ""}
            onClick={() => setTab("alerts")}
          >
            Alerts
          </button>
          <button
            type="button"
            className={tab === "settings" ? "active" : ""}
            onClick={() => setTab("settings")}
          >
            Settings
          </button>
        </nav>
      </header>

      {/* Network-wide live ticker */}
      <div className="wumd-ticker">
        <span
          className="mg-pill"
          title={
            tickerEstimated
              ? "Network download (includes estimated rates — some devices have no live measurement yet)"
              : undefined
          }
        >
          <span aria-hidden>↓</span> {formatRate(totals.downBps)} network
          {tickerEstimated && (
            <span className="wumd-est" title="Includes estimated rates">
              {" "}
              ~
            </span>
          )}
        </span>
        <span
          className="mg-pill"
          title={
            tickerEstimated
              ? "Network upload (includes estimated rates — some devices have no live measurement yet)"
              : undefined
          }
        >
          <span aria-hidden>↑</span> {formatRate(totals.upBps)} network
          {tickerEstimated && (
            <span className="wumd-est" title="Includes estimated rates">
              {" "}
              ~
            </span>
          )}
        </span>
        <span className="mg-pill">
          Session ↓ {formatBytes(totals.totalDown)} · ↑ {formatBytes(totals.totalUp)}
        </span>
        {live && gateway && (
          <span className="mg-pill" title={`via ${gateway.interface_name}`}>
            Gateway {gateway.ip}
          </span>
        )}
        {live && (
          <button
            type="button"
            className="mg-pill wumd-rescan"
            onClick={() => void rescan()}
            disabled={scanning}
          >
            {scanning ? "Scanning…" : "Rescan"}
          </button>
        )}
      </div>

      {error && (
        <p className="wumd-error" role="alert">
          Backend error: {error}
        </p>
      )}
      {panelError && (
        <p className="wumd-error" role="alert">
          {panelError}
        </p>
      )}

      <main className="wumd-main">
        {tab === "devices" && (
          <>
            <DeviceTable
              devices={devices}
              onBlock={(d) => void handleBlock(d)}
              live={live}
              captureOffline={captureOffline}
              onRename={live ? rename : undefined}
            />
            <p className="wumd-note wumd-mock-hint">{HONEST_LIMIT_NOTE}</p>
          </>
        )}
        {tab === "traffic" && (
          <TrafficTab
            devices={devices}
            rollups={rollups}
            gateway={gateway}
            interfaces={interfaces}
            routerNote={routerNote}
            live={live}
            hourly={hourly}
            daily={daily}
            weeklyDeltaPct={backendWeeklyDelta ?? delta}
            monthlyDeltaPct={backendMonthlyDelta}
            networkTotals={networkTotals}
          />
        )}
        {tab === "alerts" && (
          <AlertsPanel alerts={alerts} onDismiss={handleDismissAlert} onClear={handleClearAlerts} />
        )}
        {tab === "settings" && (
          <>
            <SettingsPanel
              settings={uiSettings}
              onChange={handleSettingsChange}
              onExport={handleExport}
              exporting={exporting}
              exportNote={exportNote}
            />
            <UpdatePanel
              state={updateState}
              live={live}
              onCheck={handleCheckUpdates}
              onInstall={handleInstallUpdate}
              onRestart={handleRestartApp}
            />
          </>
        )}
      </main>

      {blockInfo && (
        <BlockHelper
          info={blockInfo}
          copied={copied}
          onCopy={() => void handleCopy()}
          onClose={() => setBlockInfo(null)}
        />
      )}
    </div>
  );
}

export default App;
