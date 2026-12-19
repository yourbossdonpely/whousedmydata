# app/ — Tauri 2 + Rust + Vite React TS plan

Desktop app built with **Tauri 2**: a **Rust** backend (network discovery,
traffic polling, local storage) driving a **Vite + React + TypeScript**
frontend (device table, live rates, totals, trends, graphs).

## Stack (decided)

- Backend: Rust, Tauri 2 commands + background tasks (poll loops, listeners).
- Frontend: Vite + React + TypeScript (Tailwind/shadcn-style components TBD).
- Storage: local-first SQLite via Rust (per-device aggregates, nicknames,
  history). No account, no cloud.
- Tests: `cargo test` for Rust (inline `#[cfg(test)]` + `src-tauri/tests/`
  proof tests); `npm test` (`vitest run`) + `tsc` for the frontend.

## Planned layout

```text
app/
  PLAN.md              # this file
  package.json         # Vite React TS frontend (`test` = vitest run)
  vite.config.ts
  vitest.config.ts     # jsdom + src/**/*.test.{ts,tsx}
  src/                 # React TS UI
    App.tsx
    components/
      DeviceTable.tsx  # device rows: name, MAC, IP, band, status, rates
      RateCell.tsx     # live up/down rates with arrows
      TotalsCards.tsx  # weekly/monthly totals + trend deltas
      UsageGraphs.tsx  # sparklines, history charts, top talkers
      BlockHelper.tsx  # identify device + Starlink-app block guide
    hooks/             # Tauri invoke bindings, polling, stores
    lib/               # tauri.ts bridge, format.ts, mockStarlink.ts (mirrors fixtures)
  src-tauri/           # Rust backend
    src/
      commands.rs      # Tauri commands (sole registration in lib.rs)
      devices.rs       # device model (MAC identity)
      db.rs            # SQLite store (only SQL here)
      rates.rs         # live rate sampler + persist gate
      capture.rs       # Npcap capture status/sample
      grpc.rs / proto.rs / hpack.rs / starlink.rs  # router/dish polling
      net/             # arp, ndp, wifi, upnp, hostnames, mod
    tests/
      proof_hog.rs     # ask 8: planted hog + reconciliation + rate math
      proof_offline.rs # ask 9: empty/offline + naming chain
  tests/
    fixtures/          # lan-sample, hog-case, empty, offline (JSON)
    export-schema.md   # `export_usage` CSV contract
```

## Backend responsibilities (Rust)

- `net` (arp/ndp/wifi/upnp/hostnames): enumerate LAN clients; report
  MAC, IP, online/offline, last-seen, connection band where detectable.
- `net/hostnames` + `oui`: resolve display names through the chain
  nickname → DHCP → mDNS → NetBIOS → UPnP → OUI vendor → "Unknown-<MAC>".
- `rates` + `starlink`/`capture`: poll per-device byte counters; emit live
  up/down rates (`rates-tick`) and roll measured samples into aggregates.
- `db`: persist devices, nicknames, aggregates; serve weekly/monthly
  totals, trends, and history series. All SQL lives here.

## Measured vs estimated rates (shipped)

- Local host: MEASURED (OS interface byte counters).
- Remote device: MEASURED only when the router serves valid per-device byte
  counters over gRPC `wifi_get_clients` (Starlink router :9200, read-only).
  Otherwise `rate_estimated=true` with a `~` marker, and nothing is
  persisted for that device.
- Dish `getStatus` (192.168.100.1:9200) and UPnP IGD WAN totals are whole-link
  aggregates: shown as context, never attributed to a device.
- Npcap capture (`capture_status` / `capture_sample`) reports real observed
  per-MAC bytes, but passive capture on a switched LAN cannot see other
  devices' unicast, so it never flips `estimated` to false.
- Diagnostics: `router_probe` (dish + router + HTTP + UPnP evidence),
  `router_probe_note` (fast live reachability line).

## Frontend responsibilities (React TS)

- Device table: every LAN device with name, MAC, IP, band, online status.
- Live rates: per-device ↓/↑ arrows + values, network-wide total ticker.
- Totals + trends + graphs: weekly/monthly per-device and network totals,
  period-over-period deltas, sparklines/history/top-talker charts.
- Block helper: device identity card (name, vendor, MAC, usage) plus
  step-by-step Starlink-app blocking guidance.

## Tauri bridge (planned commands/events)

- Commands: `list_devices`, `rescan_devices`, `get_device`,
  `set_nickname`, `get_totals`, `get_history`, `get_block_info`,
  `export_usage`, `get_settings`, `set_settings`, `list_alerts`
  (plus `list_interfaces`, `get_gateway`, `device_rollups`, `block_card`,
  `router_probe_note`, `router_probe`, `capture_status`, `capture_sample`).
- Events: `devices-changed`, `rates-tick` (live up/down sample).
- Updater (no custom commands): `check()` from
  `@tauri-apps/plugin-updater` (null = up to date, else an `Update` with
  `version`/`currentVersion`/`body`), `update.downloadAndInstall(cb)`
  streaming `Started`/`Progress`/`Finished` events, then `relaunch()`
  from `@tauri-apps/plugin-process`. Manifest endpoint + minisign pubkey
  live in `tauri.conf.json` `plugins.updater`; `updater:default` /
  `process:default` capabilities gate the frontend calls.

## Conventions

- MAC is the stable device identity; IPs are display-only.
- All persistence behind `store.rs`; no SQL elsewhere.
- Every feature ships with a test (`cargo test` and/or `vitest`).
- Behavior changes update `README.md` features/roadmap.
