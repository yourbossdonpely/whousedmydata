<div align="center">
  <img src="app/app-icon.png" width="160" alt="WhoUsedMyData logo: a white monitor slab with a graphite clock dial and blue second hand">
  <h1>WhoUsedMyData</h1>
  <p><strong>See every device on your Starlink LAN, live — and know exactly who used your data.</strong></p>
  <p>
    <a href="https://github.com/yourbossdonpely/whousedmydata/releases"><img src="https://img.shields.io/github/v/tag/yourbossdonpely/whousedmydata?label=version&sort=semver" alt="Latest release"></a>
    <a href="LICENSE"><img src="https://img.shields.io/badge/license-PolyForm%20Noncommercial-blue.svg" alt="License: PolyForm Noncommercial 1.0.0"></a>
    <img src="https://img.shields.io/badge/platform-Windows%20%7C%20macOS%20%7C%20Linux-lightgrey" alt="Windows, macOS, Linux">
    <img src="https://img.shields.io/badge/Tauri-2-FFC131?logo=tauri&logoColor=white" alt="Tauri 2">
    <img src="https://img.shields.io/badge/Rust-edition%202024-orange?logo=rust" alt="Rust backend">
    <img src="https://img.shields.io/badge/frontend-React%2019%20%2B%20TS-61DAFB?logo=react" alt="React 19 + TypeScript frontend">
    <img src="https://img.shields.io/badge/build-Vite-646CFF?logo=vite&logoColor=white" alt="Vite build">
  </p>
</div>

## Vision

Starlink tells you almost nothing about what's happening on your own LAN.
WhoUsedMyData fixes that: one desktop app that shows **every device on the
Starlink LAN**, names it, tracks it, and answers "who used my data?" at a
glance — live, this week, and this month.

Core promise: open the app and immediately see every device, whether it's
online, what it's doing right now, and what it has consumed over time.

## Features

- **Every device on the Starlink LAN** — full client list discovered from the
  local network (ARP/NDP scans, DHCP leases, mDNS/SSDP listeners, Starlink
  router data where available). Nothing hidden.
- **Connection band + online status** — each device shows its Wi-Fi band
  (**2.4 / 5 / 6 GHz**) where detectable, plus a clear **online / offline**
  presence indicator with last-seen time.
- **Deep device-name discovery** — layered hostname resolution so devices show
  real names, not just IPs: DHCP hostname, mDNS/Bonjour, NetBIOS, UPnP/SSDP
  friendly names, OUI vendor lookup from MAC, plus user-assigned nicknames
  that stick to the MAC.
- **MAC address** — shown per device, used as the stable identity for
  nicknames, history, and totals (IPs change; MACs don't).
- **Live up/down rates with arrows** — per-device live throughput with
  ↓ down / ↑ up indicators, plus a network-wide live total. Spot the hog
  the second it starts streaming.
- **Weekly/monthly totals + trends + graphs** — per-device and whole-network
  usage totals for the week and month, trend deltas (up/down vs. prior
  period), and graphs: live sparkline, hourly/daily history charts, and
  top-talker breakdowns.
- **Block helper** — identify the mystery device (name, vendor, MAC, usage
  history), then block it in the Starlink app with guided steps. The helper
  shows exactly which device to block and how; enforcement stays in the
  official Starlink app.

## Screenshots

<p align="center">
  <img src="docs/screenshots/devices-table.png" width="700" alt="Device table: every LAN device with band, status, live rates, and block buttons"><br>
  <em>Every device on the LAN — band, status, live up/down rates, one-click block helper.</em>
</p>
<p align="center">
  <img src="docs/screenshots/traffic-graphs.png" width="700" alt="Traffic tab: totals, history charts, top talkers, per-device cards"><br>
  <em>Traffic tab — network totals, history charts, top talkers, per-device sparklines.</em>
</p>
<p align="center">
  <img src="docs/screenshots/block-helper.png" width="700" alt="Block helper modal with device identity card and Starlink-app steps"><br>
  <em>Block helper — device identity card plus step-by-step Starlink-app guidance.</em>
</p>
<p align="center">
  <img src="docs/screenshots/alerts-panel.png" width="700" alt="Alerts panel for device joins, offline, and threshold events"><br>
  <em>Alerts — new-device joins, offline and threshold events.</em>
</p>
<p align="center">
  <img src="docs/screenshots/settings-panel.png" width="700" alt="Settings panel with refresh interval, alerts toggle, threshold, and CSV export"><br>
  <em>Settings — refresh interval, alerts, usage thresholds, one-click CSV export.</em>
</p>

## Run

One-command desktop run from `app/`:

```sh
npm run tauri dev
```

Repo gates (these decide done, per phase):

| Gate | Command | Where |
|---|---|---|
| Backend tests | `cargo test` | `app/src-tauri` |
| Frontend tests | `npm test` | `app/` |
| Type check | `npx tsc --noEmit` | `app/` |
| Frontend build | `npm run build` | `app/` |

Seeded fixtures for tests and renders live in `app/tests/fixtures/`
(`lan-sample.json`, `hog-case.json`, `empty.json`, `offline.json`).
Mock rows (`mockStarlink.ts`) mirror the fixture identities but never count
as evidence.

## Updates (in-place upgrades)

- The app auto-checks for updates shortly after a live boot; Settings →
  Updates offers Check for updates, download progress, install, and
  Restart now. Everything outside the Tauri shell shows the mock-safe
  idle state instead.
- Updates are minisign-signed; the app reads
  `releases/latest/download/latest.json`. Windows installs passively.
- Installs before v0.2.0 predate the updater — install v0.2.0+ once
  manually and self-updates apply from then on.

## Releases

- Tag `vX.Y.Z` (same version in `app/package.json`,
  `app/src-tauri/Cargo.toml`, `tauri.conf.json`) to release: CI builds
  **Windows first**, then macOS + Linux, and attaches signed installers
  plus `.sig` files and `latest.json` to the GitHub release.
- Per-OS artifacts: Windows `.exe` + `.msi`; macOS `.dmg` +
  `.app.tar.gz` (Apple silicon); Linux `.AppImage` + `.deb` + `.rpm`.
- Signing uses the `TAURI_SIGNING_PRIVATE_KEY` repo secret; the public
  key lives in `tauri.conf.json`. Forks need their own keypair.

## Honest limits (measured vs estimated)

- A device row is **measured** only when the backend holds real per-device
  byte counters for it: the local host via OS interface counters, or a
  remote device via router gRPC `wifi_get_clients` counters.
- Otherwise the row shows `~` with `rate_estimated=true` (or nothing at
  all) — never a fabricated exact number. Nothing is persisted for
  estimated devices.
- Whole-link aggregates (dish `getStatus`, UPnP WAN totals) appear as
  network context only, never attributed to a device.
- Passive capture on a switched LAN cannot see other devices' unicast
  traffic, so Npcap observations are lower bounds and never flip a device
  to measured.

In-app note (rendered by the app; copy owned here):

> `~` means estimated: this device has no live measurement yet, so its rate
> is a placeholder, not a reading. This PC is measured from its own network
> counters; other devices are measured only when the router shares
> per-device counters. Whole-network totals are context, not attribution.

## How it works

1. Discover LAN clients via scans + listeners (no Starlink account needed).
2. Resolve names through the deep-discovery chain; fall back to vendor + MAC.
3. Sample per-device byte counters on a poll loop; compute live rates and
   roll them into hourly/daily/weekly/monthly aggregates stored locally.
4. Render the device table, live rates, totals, trends, and graphs in the UI.

All data stays on your machine (local-first). See `app/PLAN.md` for the
technical plan.

## Roadmap

All phases landed with green gates (`cargo test`: 136 lib + 9 + 9;
`npm test`: 29; `tsc` + `vite build` clean), inspected screenshots in
[`docs/screenshots/`](docs/screenshots/), and a live boot on this machine
(real gateway, real LAN rows in SQLite: 165 devices, 6,172 measured
samples at last check).

- [x] Phase 0 — Scaffold Tauri 2 + Rust + Vite React TS app (see `app/PLAN.md`) — evidence: `npm run build` + `cargo test` green, `npm run tauri dev` boots to the device table
- [x] Phase 1 — LAN discovery: device list with MAC, IP, online status, band — evidence: [devices table](docs/screenshots/devices-table.png), `app/tests/fixtures/lan-sample.json`, join/offline pins in `app/src-tauri/tests/proof_offline.rs`
- [x] Phase 2 — Deep device-name discovery + nicknames + vendor lookup — evidence: naming-chain tests in `app/src-tauri/tests/proof_offline.rs` (mDNS > DHCP > UPnP precedence, Unknown fallback), nickname + settings reopen test in `app/src-tauri/src/db.rs`
- [x] Phase 3 — Live up/down rates with arrows + network total — evidence: rate-math tests in `app/src-tauri/tests/proof_hog.rs`, `~` badge tests in `app/src/components/DeviceTable.test.tsx`, `rates-tick` emission + `devices-changed` presence episodes in `app/src-tauri/src/commands.rs`
- [x] Phase 4 — Weekly/monthly totals, trends, graphs, history store — evidence: [traffic graphs](docs/screenshots/traffic-graphs.png), `hog_attributes_exactly_x_to_its_mac` + `measured_sums_reconcile_within_one_percent` in `app/src-tauri/tests/proof_hog.rs`, `get_totals`/`get_history` consumed by the Traffic tab
- [x] Phase 5 — Block helper: device identification + Starlink-app guide — evidence: [block guide](docs/screenshots/block-helper.png), `onBlock` device-identity test in `app/src/components/DeviceTable.test.tsx`, `block_info_carries_identity_and_usage` in `app/src-tauri/src/commands.rs`
- [x] Phase 6 — Polish: alerts (new device joins), export, settings — evidence: [alerts](docs/screenshots/alerts-panel.png), [settings](docs/screenshots/settings-panel.png), `app/tests/export-schema.md`, join-alert recording + `list_alerts`, settings round-trip + reopen proof

## Layout

- `app/` — application source (see [app/PLAN.md](app/PLAN.md))
- `docs/ARCHITECTURE.md` — full technical knowledge: every module, the Tauri bridge, storage, updater, CI
- `docs/screenshots/` — verified UI captures used above
- `RULEBOOK.md` — working rules, incl. the complex-task subagent gate
- `TRADEMARK.md` — trademark policy (name/logo owned by Don Pely; forks rebrand)
- `LICENSE` — PolyForm Noncommercial 1.0.0 (free noncommercial use; name stays; no sale without permission)
- `NOTICE` — attribution notice redistributors must preserve

## Tech stack

Tauri 2 desktop app: Rust backend (discovery, polling, storage) + Vite +
React + TypeScript frontend (device table, rates, graphs). Details in
[app/PLAN.md](app/PLAN.md).

## License

Code is source-available under PolyForm Noncommercial 1.0.0: anyone may
use, copy, modify, and share it for noncommercial purposes, keeping the
copyright and license notices, so Don Pely's name stays in every copy.
Selling it — or any commercial use — needs a separate written license:
contact Don Pely via [whousedmydata](https://github.com/yourbossdonpely/whousedmydata).
See [LICENSE](LICENSE) and [NOTICE](NOTICE). The WhoUsedMyData name and
logo are trademarks of Don Pely — see [TRADEMARK.md](TRADEMARK.md).
