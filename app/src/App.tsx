import { useCallback, useEffect, useMemo, useRef, useState } from "react";
import TrafficLights from "./components/TrafficLights";
import DeviceTable from "./components/DeviceTable";
import TrafficTab from "./components/TrafficTab";
import { formatBytes, formatRate } from "./lib/format";
import { makeMockDevices, sumTotals, tickMockRates } from "./lib/mockStarlink";
import type { MockDevice } from "./lib/mockStarlink";
import {
  blockCard,
  deviceRollups,
  getGateway,
  isTauriRuntime,
  listDevices,
  listInterfaces,
  rescanDevices,
  routerProbeNote,
  toUiDevices,
} from "./lib/tauri";
import type { BlockCard, DeviceRollups, GatewayInfo, InterfaceInfo } from "./lib/tauri";
import "./App.css";

type Tab = "devices" | "traffic";

const TICK_MS = 1500;
const ROLLUP_MS = 15_000;

function App() {
  // Live inside the Tauri shell, mock fallback in plain Vite/browser.
  const [mode] = useState<"live" | "mock">(() => (isTauriRuntime() ? "live" : "mock"));
  const [tab, setTab] = useState<Tab>("devices");
  const [devices, setDevices] = useState<MockDevice[]>(() =>
    mode === "mock" ? makeMockDevices() : [],
  );
  const [rollups, setRollups] = useState<Record<string, DeviceRollups>>({});
  const [gateway, setGateway] = useState<GatewayInfo | null>(null);
  const [interfaces, setInterfaces] = useState<InterfaceInfo[]>([]);
  const [routerNote, setRouterNote] = useState("");
  const [card, setCard] = useState<BlockCard | null>(null);
  const [copied, setCopied] = useState(false);
  const [scanning, setScanning] = useState(false);
  const [error, setError] = useState<string | null>(null);

  const devicesRef = useRef(devices);
  devicesRef.current = devices;
  const live = mode === "live";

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

  // Live tick: poll list_devices; mock tick: jitter local fixtures.
  useEffect(() => {
    if (!live) {
      const id = window.setInterval(() => {
        setDevices((prev) => tickMockRates(prev));
      }, TICK_MS);
      return () => window.clearInterval(id);
    }
    let cancelled = false;
    const poll = async () => {
      try {
        const rows = await listDevices(false);
        if (cancelled) return;
        setDevices((prev) => toUiDevices(prev, rows));
        setError(null);
      } catch (e) {
        if (!cancelled) setError(e instanceof Error ? e.message : String(e));
      }
    };
    void poll();
    const id = window.setInterval(() => void poll(), TICK_MS);
    return () => {
      cancelled = true;
      window.clearInterval(id);
    };
  }, [live]);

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
        if (!cancelled) setError(e instanceof Error ? e.message : String(e));
      }
    })();
    void refreshRollups();
    const id = window.setInterval(() => void refreshRollups(), ROLLUP_MS);
    return () => {
      cancelled = true;
      window.clearInterval(id);
    };
  }, [live, refreshRollups]);

  // Refresh SQLite totals when the Traffic tab is opened.
  useEffect(() => {
    if (live && tab === "traffic") void refreshRollups();
  }, [live, tab, refreshRollups]);

  const handleRescan = async () => {
    if (!live || scanning) return;
    setScanning(true);
    try {
      const rows = await rescanDevices(false);
      setDevices((prev) => toUiDevices(prev, rows));
      setError(null);
    } catch (e) {
      setError(e instanceof Error ? e.message : String(e));
    } finally {
      setScanning(false);
    }
  };

  const handleBlock = async (device: MockDevice) => {
    setCopied(false);
    if (!live) {
      // Mock fallback mirrors the Rust block_card shape locally.
      setCard({
        device_name: device.name,
        mac: device.mac,
        ip: device.ip,
        copy_text: `Block ${device.name} — MAC ${device.mac}, IP ${device.ip}`,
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
      setCard(await blockCard(device.name, device.mac, device.ip));
    } catch (e) {
      setError(e instanceof Error ? e.message : String(e));
    }
  };

  const handleCopy = async () => {
    if (!card) return;
    try {
      await navigator.clipboard.writeText(card.copy_text);
      setCopied(true);
    } catch {
      setCopied(false);
    }
  };

  const totals = useMemo(() => sumTotals(devices), [devices]);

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
        </nav>
      </header>

      {/* Network-wide live ticker */}
      <div className="wumd-ticker">
        <span className="mg-pill">
          <span aria-hidden>↓</span> {formatRate(totals.downBps)} network
        </span>
        <span className="mg-pill">
          <span aria-hidden>↑</span> {formatRate(totals.upBps)} network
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
            onClick={() => void handleRescan()}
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

      <main className="wumd-main">
        {tab === "devices" ? (
          <DeviceTable devices={devices} onBlock={(d) => void handleBlock(d)} />
        ) : (
          <TrafficTab
            devices={devices}
            rollups={rollups}
            gateway={gateway}
            interfaces={interfaces}
            routerNote={routerNote}
            live={live}
          />
        )}
      </main>

      {card && (
        <div className="wumd-modal-backdrop" onClick={() => setCard(null)}>
          <div
            className="mg-card wumd-modal"
            role="dialog"
            aria-modal="true"
            aria-label={`Block ${card.device_name}`}
            onClick={(e) => e.stopPropagation()}
          >
            <h2>Block {card.device_name}</h2>
            <p className="wumd-ip">
              {card.ip} · {card.mac}
            </p>
            <ol className="wumd-steps">
              {card.steps.map((s) => (
                <li key={s}>{s}</li>
              ))}
            </ol>
            <div className="wumd-modal-actions">
              <button type="button" className="mg-pill wumd-btn" onClick={() => void handleCopy()}>
                {copied ? "Copied!" : "Copy"}
              </button>
              <button type="button" className="mg-pill wumd-btn" onClick={() => setCard(null)}>
                Close
              </button>
            </div>
          </div>
        </div>
      )}
    </div>
  );
}

export default App;
