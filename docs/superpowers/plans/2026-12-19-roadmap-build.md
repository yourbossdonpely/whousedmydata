# Roadmap Build Plan — WhoUsedMyData Phases 0–6 (2026-12-19)

## Goal

Build out the README roadmap end to end in this repo until the desktop app
discovers the Starlink LAN, names every device, shows live and historical
usage, and guides blocking, with the repo's own checks green. Working code
plus tests in `app/src` and `app/src-tauri/src` close each roadmap checkbox
with runnable evidence.

## Architecture

Tauri 2 desktop app. A Rust backend owns discovery, naming, rate sampling,
SQLite storage, and the command/event bridge. A Vite + React 19 + TypeScript
frontend renders the device table, live rates, totals, graphs, block helper,
and polish views. All persistence lives behind the Rust store module; no SQL
anywhere else. MAC is the only identity key. Live updates flow through
`rates-tick` / `devices-changed` events with polling as fallback.

```
LAN sources (ARP/NDP, mDNS, DHCP, UPnP, router gRPC :9200, OS counters)
  -> Rust discovery + naming + monitor (rates slice + store slice)
  -> SQLite store (store slice) + Tauri commands/events (store slice)
  -> React App composition + table + graphs (table slice + graphs slice)
  -> fixtures + proof/unit tests (tests slice)
```

## Tech Stack

- Backend: Rust, Tauri 2 commands + background tasks, `rusqlite` (bundled),
  `default-net`, `sysinfo` (network only), `chrono`, `serde`.
- Frontend: Vite + React 19 + TypeScript, `@tauri-apps/api` v2.
- Storage: local-first SQLite, one file under the app data dir.
- Tests: `cargo test` (Rust, inline `#[cfg(test)]` + integration tests);
  `tsc` + `vitest` (frontend).
- Run: `npm run tauri dev` from `app/` (desktop), `npm run dev` (UI-only),
  `npm run build` (frontend gate), `cargo test` from `app/src-tauri`
  (backend gate).

## Spec (.100x/project.md — asks 1 to 13, binding)

- [ ] 1. Phase 0 scaffold runs: `npm run build` in `app/` exits 0 and
  `cargo test` in `app/src-tauri` passes; `npm run tauri dev` boots to the
  device table.
- [ ] 2. Phase 1 discovery: the table lists LAN clients with MAC, IP,
  online/offline plus last-seen, and band where detectable; evidence is
  `list_devices` returning real rows on a live LAN (or a seeded-fixture
  test passing plus a screenshot).
- [ ] 3. Phase 2 naming: display names resolve nickname first, then DHCP,
  mDNS, NetBIOS, UPnP, OUI vendor, finally `Unknown-<MAC>`; nicknames set
  in the UI persist across restart; evidence is a `set_nickname` round-trip
  test plus a vendor name shown for a known fixture MAC.
- [ ] 4. Phase 3 live rates: per-device down/up values with arrows plus a
  network total tick through `rates-tick`; measured rows exact, estimated
  rows carry `~` with `rate_estimated=true`, local host measured from OS
  counters; evidence is `rates-tick` firing in a dev run plus unit tests on
  the rate math.
- [ ] 5. Phase 4 history: weekly/monthly per-device and network totals,
  period deltas, and sparkline/history/top-talker graphs backed by SQLite
  aggregates, with nothing persisted for estimated devices; evidence is
  `get_totals`/`get_history` tests plus graphs rendered on seeded data.
- [ ] 6. Phase 5 block helper: an identity card (name, vendor, MAC, usage)
  plus step-by-step Starlink-app blocking guidance for the selected device;
  evidence is a `get_block_info` test plus a screenshot of the guide for a
  fixture device.
- [ ] 7. Phase 6 polish: new-device-join alert, usage export to CSV, and a
  settings screen; evidence is an alert firing on a fixture join, an export
  file matching the documented schema, and settings surviving restart.
- [ ] 8. Proof (planted case): a fixture LAN with a known hog (X bytes down
  in Y minutes) attributes exactly X to that MAC, and measured per-device
  sums reconcile against whole-link context within 1 percent.
- [ ] 9. Proof (control): empty or offline capture shows an empty state with
  a clear message and never stale rows; an offline run exits clean.
- [ ] 10. Proof (honest limit): the README and an in-app note state the
  estimated-vs-measured policy and the switched-LAN capture limits.
- [ ] 11. Packaging: README roadmap boxes checked with evidence links, and
  the one-command run (`npm run tauri dev` from `app/`) documented.
- [ ] 12. (stretch) Per-device usage-threshold alerts.
- [ ] 13. (stretch) Glass visual pass following the prior thread's decided
  direction.

## Global Constraints (verbatim, apply to every slice)

1. MAC-only identity: nicknames, history, and totals key on MAC while IPs
   are display-only; devices with no observable MAC render as Unknown rows
   with no persisted history.
2. Measured-vs-estimated policy: a device shows an estimated row with `~`
   or nothing at all, never a fabricated exact number; `~` shows exactly
   when `rate_estimated` is true; nothing is persisted for estimated
   devices; whole-link aggregates (dish `getStatus` and UPnP WAN totals)
   appear as network context only, never attributed to a device.
3. Local-first SQLite: all data stays on this machine in one SQLite file
   under the app data dir; no account, no cloud; OUI vendor data ships as
   a bundled snapshot file, never a live lookup service.
4. Repo gates decide done: `cargo test` plus `tsc`/`vitest` decide done;
   stage checks (shots, judges) ride along and never replace them.

## Slice Rules (apply to every slice)

- Touch ONLY the files listed under your slice's Files. Never touch another
  slice's files. Never run `git` (no commit, stage, push, revert, checkout).
  Never revert another slice's work.
- Read the current content of every file you will modify BEFORE editing it:
  the tree holds uncommitted owner work that must be preserved and extended,
  never overwritten or deleted.
- Wiring owners per seam (exactly one owner each):
  - Rust `lib.rs` command registration and all of `commands.rs`:
    slice-backend-store.
  - `App.tsx` composition (which components render, tab wiring, data flow):
    slice-ui-table.
  - Pure presentational components (props in, no `invoke` calls):
    slice-ui-graphs; slice-ui-table wires them into `App.tsx`.
  - Test fixtures, proof tests, export schema doc: slice-tests.
- A slice needing a change in another slice's file files a handoff note in
  its report; it does not make the edit itself.

## Review Focus (5 failure modes most likely to bite + pinning test)

1. Wrong-device attribution (bytes credited to the wrong MAC, or IP-keyed
   history after DHCP churn). Pinning test: fixture LAN with a known hog
   attributes exactly X bytes to that MAC after an IP change (ask 8).
2. Fabricated precision (estimated rows shown exact, `~` missing, or
   whole-link context attributed to a device). Pinning test: every fixture
   estimated row carries `rate_estimated=true` with `~`, and measured
   per-device sums never exceed whole-link context (asks 4, 8, 10).
3. Stale rows on empty/offline runs (last run's devices shown when capture
   is offline). Pinning test: empty/offline fixture run renders the empty
   state with a clear message and exits clean (ask 9).
4. Nickname/history loss across restart (SQLite write path or MAC-key
   mismatch). Pinning test: `set_nickname` round-trip persists across a
   simulated restart; weekly totals equal the sum of daily aggregates for
   a seeded MAC (asks 3, 5).
5. Missed join/offline transitions (new device appears without alert, or
   offline device never flips with last-seen). Pinning test: a device
   joining mid-run fires an alert within 2 poll intervals; a vanishing
   device flips offline with a last-seen time (asks 2, 7).

## Recon baseline (from prior results 1–3, read first)

- Backend strongest in Phases 1–4 core paths: ARP discovery, mDNS/DHCP/UPnP
  naming, honest measured/estimated rates, SQLite weekly/monthly rollups.
- Backend gaps: nicknames, OUI vendor, NetBIOS, NDP, offline presence,
  remote band, `rates-tick`/`devices-changed` events, history series,
  trends, block-card usage enrichment, all of Phase 6.
- Frontend: Phases 0/1/3 substantially exist; Phase 2 partial (provenance
  labels only); Phase 4 partial (7d/30d + sparkline, no deltas/hourly/
  top-talkers); Phase 5 exists minus vendor/usage card; Phase 6 missing.
- Commands registered today (10): `greet`, `list_devices`,
  `rescan_devices`, `list_interfaces`, `get_gateway`, `device_rollups`,
  `block_card`, `router_probe_note`, `router_probe`, `capture_status`,
  `capture_sample`. Missing: `get_device`, `set_nickname`, `get_totals`,
  `get_history`, `get_block_info`, alert/export/settings commands; no
  `emit` of any event exists in `src`.
- Frontend has NO test runner (no vitest/jest, no test script) and no
  `tests/` dir anywhere; backend has 86 inline `#[test]` fns across
  13 files. Mock-only rows (`mockStarlink.ts`) never count as evidence.

---

## Slice 1: slice-backend-rates (discovery + live rates backend)

Owns LAN discovery sources and the live per-device rate pipeline.

### Files

- Create: `app/src-tauri/src/net/ndp.rs` (IPv6 NDP scan leg).
- Modify: `app/src-tauri/src/net/arp.rs`,
  `app/src-tauri/src/net/mod.rs`,
  `app/src-tauri/src/net/wifi.rs`,
  `app/src-tauri/src/net/upnp.rs`,
  `app/src-tauri/src/rates.rs`,
  `app/src-tauri/src/capture.rs`,
  `app/src-tauri/src/grpc.rs`,
  `app/src-tauri/src/proto.rs`,
  `app/src-tauri/src/hpack.rs`,
  `app/src-tauri/src/starlink.rs`.
- Test: inline `#[cfg(test)]` modules inside the owned Modify files only;
  run with `cargo test` from `app/src-tauri`. No other test files.

### Interfaces

- Consumed (internal sources, not Tauri): router gRPC
  `wifi_get_clients` (:9200), dish `getStatus` (192.168.100.1:9200), OS
  interface counters, Npcap capture.
- Produced events: `rates-tick` (live up/down sample per device),
  `devices-changed` (join/leave transitions). Emission sites live in this
  slice's modules; command registration stays with slice-backend-store.
- Produced Tauri commands: none (all command wrappers and `lib.rs`
  registration belong to slice-backend-store). Exposes Rust APIs consumed
  by `commands.rs`: discovery listing, sampler tick, capture sample.

### Steps

1. Read current content of all 10 owned Modify files, then add the NDP
   scan leg (`net/ndp.rs`) and wire it into the discovery path.
   Command: `cargo test ndp` from `app/src-tauri`.
   Expected output: `test result: ok` with the new NDP tests passing.
2. Implement offline presence tracking (online flip + last-seen) and
   remote-band honesty (Unknown where undetectable) in the discovery
   modules. Command: `cargo test presence` from `app/src-tauri`.
   Expected output: `test result: ok`.
3. Harden the rate sampler: two-sample `dt > 0` gate, counter-reset
   rebase, estimated `0 bps` honesty, measured-only persistence hook.
   Command: `cargo test rates` from `app/src-tauri`.
   Expected output: `test result: ok` (all 16+ rate-math tests pass).
4. Emit `rates-tick` each sampler tick and `devices-changed` on
   join/leave from the owned modules. Command: `cargo test emit` from
   `app/src-tauri`. Expected output: `test result: ok`.
5. Full backend gate. Command: `cargo test` from `app/src-tauri`.
   Expected output: `test result: ok`, 0 failures.

### Done criteria

- Ask 2: discovery returns real rows with MAC/IP/status/last-seen/band.
- Ask 4: `rates-tick` fires in a dev run; rate-math unit tests pass;
  estimated rows carry `rate_estimated=true`, local host measured.

## Slice 2: slice-backend-store (naming + store + commands + lib wiring)

Owns the name chain, SQLite, all Tauri command wrappers, and lib wiring.
Sole owner of `lib.rs` registration.

### Files

- Create: `app/src-tauri/src/oui.rs` (bundled OUI snapshot lookup),
  `app/src-tauri/src/oui.csv` (bundled vendor snapshot data).
- Modify: `app/src-tauri/src/lib.rs`,
  `app/src-tauri/src/main.rs`,
  `app/src-tauri/src/commands.rs`,
  `app/src-tauri/src/devices.rs`,
  `app/src-tauri/src/db.rs`,
  `app/src-tauri/src/net/hostnames.rs`.
- Test: inline `#[cfg(test)]` modules inside the owned Modify/Create
  `.rs` files only; run with `cargo test` from `app/src-tauri`.

### Interfaces

- Consumed: Rust APIs exposed by slice-backend-rates (discovery listing,
  sampler tick, capture sample); SQLite store.
- Produced Tauri commands: `list_devices`, `rescan_devices`,
  `list_interfaces`, `get_gateway`, `device_rollups`, `block_card`,
  `router_probe_note`, `router_probe`, `capture_status`,
  `capture_sample`, `greet` (existing, keep registered) plus new
  `get_device`, `set_nickname`, `get_totals`, `get_history`,
  `get_block_info`, `export_usage`, `get_settings`, `set_settings`,
  `list_alerts`.
- Produced events: none directly (emission sites belong to
  slice-backend-rates; this slice registers/owns the command surface).

### Steps

1. Read current content of all owned files, then close the naming chain:
   NetBIOS leg + OUI vendor lookup + `Unknown-<MAC>` fallback, keeping
   nickname first and mDNS > DHCP > UPnP precedence.
   Command: `cargo test naming` from `app/src-tauri`.
   Expected output: `test result: ok`.
2. Add nickname persistence + settings tables to `db.rs` (MAC-keyed,
   restart-safe) and hourly/daily aggregates + history-series queries.
   Command: `cargo test store` from `app/src-tauri`.
   Expected output: `test result: ok`.
3. Implement and register in `commands.rs` + `lib.rs`: `get_device`,
   `set_nickname`, `get_totals`, `get_history`, `get_block_info`
   (with usage history + vendor), `export_usage`, `get_settings`,
   `set_settings`, `list_alerts`. Command: `cargo test commands` from
   `app/src-tauri`. Expected output: `test result: ok`.
4. Enrich `block_card`/`get_block_info` with DB totals + vendor; keep
   enforcement guidance in the Starlink app only.
   Command: `cargo test block` from `app/src-tauri`.
   Expected output: `test result: ok`.
5. Full backend gate. Command: `cargo test` from `app/src-tauri`.
   Expected output: `test result: ok`, 0 failures.

### Done criteria

- Ask 3: `set_nickname` round-trip persists across restart; vendor name
  shown for a known fixture MAC; full chain resolves.
- Ask 5 (backend half): `get_totals`/`get_history` tests pass; estimated
  samples never reach aggregates.
- Ask 6 (backend half): `get_block_info` test passes with name, vendor,
  MAC, usage.
- Ask 7 (backend half): export + settings + alerts commands work with a
  documented schema.

## Slice 3: slice-ui-table (App composition + device table + live rates UI)

Owns `App.tsx` composition and the device table with live rates. Sole
owner of App composition and the Tauri bridge wrapper module.

### Files

- Create: `app/src/components/RateCell.tsx` (extracted live-rate cell),
  `app/src/hooks/useDevices.ts`, `app/src/hooks/useRates.ts`.
- Modify: `app/src/App.tsx`, `app/src/components/DeviceTable.tsx`,
  `app/src/lib/tauri.ts`.
- Test: repo frontend gate only (`npx tsc --noEmit`, `npm run build`
  from `app/`); all new test files belong to slice-tests.

### Interfaces

- Consumed Tauri commands: `list_devices`, `rescan_devices`,
  `get_device`, `set_nickname`, `get_totals`, `get_history`,
  `get_block_info`, `export_usage`, `get_settings`, `set_settings`,
  `list_alerts` (typed wrappers in `lib/tauri.ts`; data passed down to
  slice-ui-graphs pure components as props).
- Consumed events: `devices-changed`, `rates-tick` (subscribe; keep the
  1500 ms poll as fallback until events fire in dev).
- Produced: none (renders UI; composes slice-ui-graphs components).

### Steps

1. Read current content of `App.tsx`, `DeviceTable.tsx`, `tauri.ts`,
   then extend `tauri.ts` with typed wrappers for the new commands and
   event subscriptions. Command: `npx tsc --noEmit` from `app/`.
   Expected output: exit 0, no errors.
2. Extract `RateCell.tsx`, add `useDevices`/`useRates` hooks, render
   last-seen + nickname editing + `~` estimated markers in the table.
   Command: `npx tsc --noEmit` from `app/`.
   Expected output: exit 0, no errors.
3. Wire `rates-tick`/`devices-changed` into live arrows + network total
   ticker with poll fallback. Command: `npm run build` from `app/`.
   Expected output: exit 0 (`tsc && vite build` succeed).
4. Compose slice-ui-graphs pure components into `App.tsx` tabs/views
   (tabs, block modal, polish views) with an empty state for
   empty/offline runs. Command: `npm run build` from `app/`.
   Expected output: exit 0.
5. Dev boot check. Command: `npm run tauri dev` from `app/` (manual).
   Expected output: app boots to the device table; `rates-tick`
   drives live arrows.

### Done criteria

- Ask 1: `npm run build` exits 0; `npm run tauri dev` boots to the
  device table.
- Ask 2 (UI half): table renders MAC/IP/status/last-seen/band rows.
- Ask 3 (UI half): nickname editing in the table persists via
  `set_nickname`.
- Ask 4 (UI half): live arrows + network total tick through
  `rates-tick`; estimated rows badged `~`.

## Slice 4: slice-ui-graphs (totals + graphs + block helper + polish UI)

Owns pure presentational components only: props in, no `invoke` calls.
Slice-ui-table wires them into `App.tsx`.

### Files

- Create: `app/src/components/TotalsCards.tsx`,
  `app/src/components/UsageGraphs.tsx`,
  `app/src/components/BlockHelper.tsx`,
  `app/src/components/AlertsPanel.tsx`,
  `app/src/components/SettingsPanel.tsx`.
- Modify: `app/src/components/TrafficTab.tsx`, `app/src/lib/format.ts`,
  `app/src/App.css`, `app/src/theme.css`.
- Test: repo frontend gate only (`npx tsc --noEmit`, `npm run build`
  from `app/`); all new test files belong to slice-tests.

### Interfaces

- Consumed Tauri commands: none directly (pure components receive data
  via props from `App.tsx`, which fetches through `get_totals`,
  `get_history`, `get_block_info`, `export_usage`, `list_alerts`).
- Consumed events: none directly (props only).
- Produced: none (presentational components + formatting helpers).

### Steps

1. Read current content of `TrafficTab.tsx` and `format.ts`, then build
   `TotalsCards` (weekly/monthly + period deltas) and `UsageGraphs`
   (live sparkline, hourly/daily history, top-talker breakdown) as pure
   components. Command: `npx tsc --noEmit` from `app/`.
   Expected output: exit 0, no errors.
2. Build `BlockHelper` identity card (name, vendor, MAC, usage) plus
   step-by-step Starlink-app guidance as a pure component.
   Command: `npx tsc --noEmit` from `app/`.
   Expected output: exit 0, no errors.
3. Build `AlertsPanel` (new-device-join + threshold alerts, ask 12
   stretch) and `SettingsPanel` (poll interval, export, preferences)
   as pure components. Command: `npx tsc --noEmit` from `app/`.
   Expected output: exit 0, no errors.
4. Rework `TrafficTab` to compose the new pure components; styling
   updates in `App.css`/`theme.css` (glass pass is ask-13 stretch,
   function first). Command: `npm run build` from `app/`.
   Expected output: exit 0.
5. Seeded-data render check (data supplied by slice-tests fixtures via
   `App.tsx`). Command: `npm run build` from `app/`.
   Expected output: exit 0; totals/graphs/block/polish render on seed.

### Done criteria

- Ask 5 (UI half): totals, deltas, sparkline/history/top-talker graphs
  render on seeded data.
- Ask 6 (UI half): block guide names the exact selected device with
  correct steps (screenshot on a fixture device).
- Ask 7 (UI half): alert, export, and settings views render.
- Asks 12–13 (stretch): threshold alerts + glass pass if time allows.

## Slice 5: slice-tests (fixtures + proof tests + missing unit tests)

Owns all fixtures, proof tests, frontend test infra, and the docs lines
that describe behavior (README honest-limit note, roadmap evidence).

### Files

- Create: `app/tests/fixtures/lan-sample.json` (8 devices: known MACs,
  vendors, byte counts), `app/tests/fixtures/hog-case.json` (planted
  hog: X bytes down in Y minutes), `app/tests/fixtures/empty.json`,
  `app/tests/fixtures/offline.json`,
  `app/src-tauri/tests/proof_hog.rs`,
  `app/src-tauri/tests/proof_offline.rs`,
  `app/src/lib/format.test.ts`, `app/src/lib/tauri.test.ts`,
  `app/src/components/DeviceTable.test.tsx`,
  `app/vitest.config.ts`, `app/tests/export-schema.md`.
- Modify: `app/package.json` (add `test` script + vitest deps),
  `app/vite.config.ts` (vitest config reference if needed),
  `app/src/lib/mockStarlink.ts` (align mocks with fixtures; mocks
  never count as evidence), `README.md` (honest-limit note per ask 10,
  roadmap boxes + evidence links + one-command run per ask 11),
  `app/PLAN.md` (shrink/align once code lands).
- Test: the files above ARE the tests; run `cargo test` from
  `app/src-tauri` and `npm test` from `app/`.

### Interfaces

- Consumed Tauri commands (invoked inside tests): `list_devices`,
  `set_nickname`, `get_device`, `get_totals`, `get_history`,
  `get_block_info`, `export_usage`, `get_settings`, `set_settings`.
- Consumed events: `rates-tick`, `devices-changed` (asserted in
  integration/dev-firing tests where feasible).
- Produced: none (fixtures, tests, docs).

### Steps

1. Read current content of `package.json`, `vite.config.ts`,
   `mockStarlink.ts`, `README.md`, then create the four fixture files
   (synthetic/anonymized MACs and IPs only; copy before mutation).
   Command: `npx tsc --noEmit` from `app/`.
   Expected output: exit 0, no errors.
2. Install frontend test runner: add vitest + `test` script, write
   `format.test.ts`, `tauri.test.ts`, `DeviceTable.test.tsx` touching
   real project functions (no mock-only assertions).
   Command: `npm test -- --run` from `app/`.
   Expected output: all frontend tests pass.
3. Write `proof_hog.rs`: planted hog attributes exactly X to its MAC;
   measured sums reconcile vs whole-link context within 1%.
   Command: `cargo test --test proof_hog` from `app/src-tauri`.
   Expected output: `test result: ok`.
4. Write `proof_offline.rs`: empty/offline fixtures show the empty
   state, never stale rows; offline run exits clean.
   Command: `cargo test --test proof_offline` from `app/src-tauri`.
   Expected output: `test result: ok`.
5. Full gates + docs: `cargo test`, `npm test -- --run`,
   `npm run build`, then README honest-limit note (ask 10), roadmap
   boxes with evidence links + one-command run (ask 11), export schema
   doc. Command: `cargo test` from `app/src-tauri`.
   Expected output: `test result: ok`, 0 failures.

### Done criteria

- Ask 8: planted-hog proof passes; reconciliation within 1%.
- Ask 9: empty/offline proof passes; clean exit.
- Ask 10: README + in-app note state the estimated-vs-measured policy
  and switched-LAN limits (in-app note text supplied; rendering wired
  by slice-ui-table).
- Ask 11: roadmap boxes checked with evidence links; one-command run
  documented.
- Asks 1–7 (test half): missing unit tests close every gap not covered
  by slice-inline tests.

## File-disjointness check

No file appears in more than one slice's Files list. Untouched by all
slices (intentionally): `app/src/main.tsx`, `app/src/assets/*`,
`app/tsconfig.json`, `app/src-tauri/Cargo.toml`,
`app/src-tauri/tauri.conf.json`, `RULEBOOK.md`, `TRADEMARK.md`, `LICENSE`.
Any slice needing one of these files requests it via handoff instead of
editing.
