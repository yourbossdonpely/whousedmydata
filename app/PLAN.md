# app/ — Tauri 2 + Rust + Vite React TS plan

Desktop app built with **Tauri 2**: a **Rust** backend (network discovery,
traffic polling, local storage) driving a **Vite + React + TypeScript**
frontend (device table, live rates, totals, trends, graphs).

## Stack (decided)

- Backend: Rust, Tauri 2 commands + background tasks (poll loops, listeners).
- Frontend: Vite + React + TypeScript (Tailwind/shadcn-style components TBD).
- Storage: local-first SQLite via Rust (per-device aggregates, nicknames,
  history). No account, no cloud.
- Tests: `cargo test` for Rust; `vitest`/`tsc` for the frontend.

## Planned layout

```text
app/
  PLAN.md              # this file (shrink once code lands)
  package.json         # Vite React TS frontend
  vite.config.ts
  tsconfig.json
  src/                 # React TS UI
    App.tsx
    components/
      DeviceTable.tsx  # device rows: name, MAC, IP, band, status, rates
      RateCell.tsx     # live up/down rates with arrows
      TotalsCards.tsx  # weekly/monthly totals + trend deltas
      UsageGraphs.tsx  # sparklines, history charts, top talkers
      BlockHelper.tsx  # identify device + Starlink-app block guide
    hooks/             # Tauri invoke bindings, polling, stores
    lib/               # formatting (bytes, rates), types
  src-tauri/           # Rust backend
    Cargo.toml
    tauri.conf.json
    src/
      main.rs
      commands.rs      # Tauri commands: list_devices, rename, totals, history
      discovery.rs     # ARP/NDP scans, DHCP leases, mDNS/SSDP listeners
      naming.rs        # deep name chain: DHCP, mDNS, NetBIOS, UPnP, OUI, nicknames
      monitor.rs       # byte-counter sampling, live rate computation
      store.rs         # SQLite: devices, aggregates, nicknames (only SQL here)
      oui.rs           # MAC vendor lookup data/helpers
  tests/
    e2e/               # Tauri driver smoke tests (later phases)
```

## Backend responsibilities (Rust)

- `discovery`: enumerate LAN clients; report MAC, IP, online/offline,
  last-seen, connection band (2.4/5/6 GHz) where detectable.
- `naming`: resolve display names through the chain
  nickname → DHCP → mDNS → NetBIOS → UPnP → OUI vendor → "Unknown-<MAC>".
- `monitor`: poll per-device byte counters; emit live up/down rates
  (events to the frontend) and roll samples into hourly/daily aggregates.
- `store`: persist devices, nicknames, aggregates; serve weekly/monthly
  totals, trends, and history series. All SQL lives here.

## Frontend responsibilities (React TS)

- Device table: every LAN device with name, MAC, IP, band, online status.
- Live rates: per-device ↓/↑ arrows + values, network-wide total ticker.
- Totals + trends + graphs: weekly/monthly per-device and network totals,
  period-over-period deltas, sparklines/history/top-talker charts.
- Block helper: device identity card (name, vendor, MAC, usage) plus
  step-by-step Starlink-app blocking guidance.

## Tauri bridge (planned commands/events)

- Commands: `list_devices`, `get_device`, `set_nickname`, `get_totals`,
  `get_history`, `get_block_info`.
- Events: `devices-changed`, `rates-tick` (live up/down sample).

## Conventions

- MAC is the stable device identity; IPs are display-only.
- All persistence behind `store.rs`; no SQL elsewhere.
- Every feature ships with a test (`cargo test` and/or `vitest`).
- Behavior changes update `README.md` features/roadmap.
