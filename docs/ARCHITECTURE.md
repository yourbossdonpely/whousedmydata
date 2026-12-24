# WhoUsedMyData — Architecture & Knowledge

Everything this project is and does, in one place. Every claim below is
backed by the code, tests, or verified runs in this repo — nothing here
is aspirational.

## Stack

| Layer | Tech |
|---|---|
| Desktop shell | Tauri 2 (Rust backend, WebView frontend) |
| Backend | Rust 2024 edition, rusqlite (bundled), serde, chrono |
| Frontend | Vite + React 19 + TypeScript |
| Storage | Local SQLite file next to the executable (`whousedmydata.db`) |
| Updates | `tauri-plugin-updater` + `tauri-plugin-process`, minisign signatures |
| CI/releases | GitHub Actions (`tauri-action`), tag-triggered |

## Backend (`app/src-tauri/src/`)

| Module | Owns |
|---|---|
| `commands.rs` | All 20 Tauri commands, scan orchestration, background rates ticker, presence-diff stashing |
| `devices.rs` | `Device` model (MAC identity), display-name resolution chain |
| `db.rs` | All SQL: devices, samples, nicknames, settings, alerts, history series, rollups, export rows |
| `rates.rs` | 1 s `RateSampler`, live tick payloads, `rates-tick` / `devices-changed` event builders + emitters; persists measured samples only |
| `starlink.rs` | Router/dish gRPC polling, whole-link context, `block_card` steps, router probes |
| `capture.rs` | Npcap capture sampling: honest lower-bound bytes, never clears `estimated` |
| `grpc.rs`, `hpack.rs`, `proto.rs` | Minimal Starlink gRPC client (HPACK + protobuf over HTTP/2) |
| `net/arp.rs` | ARP table parsing, ping-sweep warmup, `PresenceTracker` (join/leave episodes, 180 s offline flip, last-seen/IP) |
| `net/ndp.rs` | IPv6 neighbor discovery scan leg |
| `net/wifi.rs` | Local-host band detection; remote devices stay `Unknown` (honest: packets carry no band data) |
| `net/hostnames.rs` | Name legs: mDNS, DHCP leases (dnsmasq/ISC/macOS), NetBIOS NBSTAT, UPnP friendly names |
| `net/upnp.rs` | SSDP discovery, UPnP description fetch, WAN totals parsing |
| `net/mod.rs` | Gateway + interface resolution |
| `oui.rs` + `oui.csv` | Bundled ~180-row MAC vendor snapshot with U/L-bit guard, shipped in-binary |
| `lib.rs` | Plugin registration (opener, updater, process), 2 s ticker thread |

### Display-name precedence

nickname → mDNS → DHCP → NetBIOS → UPnP → OUI vendor → `Unknown-<MAC>`.
Nicknames are MAC-keyed in SQLite and survive restart (proven by the
`nickname_survives_reopen_restart` test, which also proves settings survive).

### Measured vs estimated (the core honesty rule)

- Local host: MEASURED from OS interface counters.
- Remote device: MEASURED only with valid per-device router gRPC counters;
  otherwise `rate_estimated=true`, shown with `~`, and never persisted.
- Dish status and UPnP WAN totals are whole-link context, never attributed.
- Npcap observations are lower bounds on a switched LAN, never measurements.

### Tauri bridge

Commands: `list_devices`, `rescan_devices`, `list_interfaces`,
`get_gateway`, `device_rollups`, `block_card`, `router_probe_note`,
`router_probe`, `capture_status`, `capture_sample`, `get_device`,
`set_nickname`, `get_totals`, `get_history`, `get_block_info`,
`export_usage`, `get_settings`, `set_settings`, `list_alerts`.
Events: `rates-tick` (live sample), `devices-changed` (join/leave episodes,
fed by full scans, drained by the ticker).
Frontend invoke keys are camelCase (Tauri v2 `rename_all` default);
return payloads stay snake_case (serde defaults).

## Frontend (`app/src/`)

| Area | Owns |
|---|---|
| `App.tsx` | Shell: glass window, header (traffic lights, badge, tabs), ticker, tab composition, history/deltas/alerts/settings/export wiring, update state + auto-check 2.5 s after live boot |
| `components/DeviceTable.tsx` | Device rows: band pill, presence dot, name + provenance, IP, MAC, last-seen, live rates, nickname editing, block buttons, empty states |
| `components/RateCell.tsx` | Live ↓/↑ cell; `~` exactly when estimated, idle when offline |
| `components/TrafficTab.tsx` | Network totals + graphs + per-device cards + network details; accepts optional `networkTotals` from `get_totals` |
| `components/TotalsCards.tsx` | Weekly/monthly totals + period deltas (pure, props-only) |
| `components/UsageGraphs.tsx` | Live sparkline, hourly/daily bars, top-5 talkers (pure) |
| `components/BlockHelper.tsx` | Block modal: identity card + Starlink-app steps + copy (pure) |
| `components/AlertsPanel.tsx` | Join/threshold/offline alerts list (pure) |
| `components/SettingsPanel.tsx` | Poll interval, alerts toggle, threshold, export section (pure) |
| `components/UpdatePanel.tsx` | Update card: check button, status, notes, progress, install + restart (pure) |
| `components/TrafficLights.tsx` | macOS window dots (decorative; window is frameless) |
| `hooks/useDevices.ts` | Device list owner: 1.5 s poll (15 s once events live), `devices-changed` refetch, rescan/rename, offline empty state after 3 failures |
| `hooks/useRates.ts` | `rates-tick` subscription (inert in mock mode) |
| `lib/tauri.ts` | Typed invoke wrappers, event subscriptions, `UiDevice`/`RateTick` types, tick normalizer (tolerates key/case variants), honest-limit note |
| `lib/updater.ts` | Mock-safe update wrapper: `checkForUpdates` → `downloadAndInstall(onProgress)` → `relaunchApp`, pure progress fold, never throws |
| `lib/format.ts` | Bytes/rates/delta/share/relative-time formatting |
| `lib/mockStarlink.ts` | Fixture-aligned mock devices for browser runs; mocks never count as evidence |

Live mode engages only inside the Tauri shell, detected via
`window.__TAURI_INTERNALS__` (v2) with v1 `window.__TAURI__` fallback.
Outside it, the app runs the mock fixtures with a MOCK badge.

## Storage schema (SQLite)

Tables: `devices` (mac PK, name, ip, last_seen), `samples` (mac, ts,
down/up bytes — measured only), `nicknames` (mac PK), `settings`
(key/value), `alerts` (join/threshold/offline events). Aggregates
(weekly/monthly rollups, history buckets, top talkers, export rows)
are computed by queries in `db.rs` — the only file containing SQL.

## In-place updates

1. App boots (live) → auto-checks `releases/latest/download/latest.json`.
2. Settings → Updates shows status; Check for updates queries the manifest.
3. Download streams with progress; minisign signature verified before install.
4. Windows installs passively (`installMode: passive`); user hits Restart
   now and the app relaunches into the new version.
5. Installs before v0.2.0 predate the updater and need one manual install.

Signing key: minisign pair; public key in `tauri.conf.json`
(`plugins.updater.pubkey`); private key lives ONLY as the
`TAURI_SIGNING_PRIVATE_KEY` repo secret — never in the tree.

## Releases & CI

- Tag `vX.Y.Z` (matching `package.json`, `Cargo.toml`, `tauri.conf.json`)
  triggers `.github/workflows/release.yml`: **Windows builds first**,
  then macOS + Linux together. All three attach signed installers plus
  `.sig` files; `latest.json` merges every platform.
- Artifacts: Windows `.exe` (NSIS) + `.msi`; macOS `.dmg` + `.app.tar.gz`
  (Apple silicon); Linux `.AppImage` + `.deb` + `.rpm`.
- `.github/workflows/ci.yml` runs the gates (`npm test`, build, `cargo
  test`) on pull requests.
- Repo gates that decide done: `cargo test` in `app/src-tauri`;
  `npm test`, `npx tsc --noEmit`, `npm run build` in `app/`.

## Working rules

`RULEBOOK.md` holds the standing gates: complex-task subagent gate,
safety rules, quality bar, always-commit gate, commit-grouping gate,
and the release gate (major changes ship every OS, updater artifacts
mandatory). `TRADEMARK.md` reserves the name/logo (PolyForm Noncommercial code, owned brand; no sale without a commercial license).
Session run ledgers (`.100x/`) stay local by design and are not committed.
