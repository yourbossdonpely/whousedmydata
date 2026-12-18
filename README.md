# WhoUsedMyData

A Starlink LAN monitor: see every device on your Starlink network, how much
data each one uses, and which device is hogging your bandwidth — live.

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

## How it works (planned)

1. Discover LAN clients via scans + listeners (no Starlink account needed).
2. Resolve names through the deep-discovery chain; fall back to vendor + MAC.
3. Sample per-device byte counters on a poll loop; compute live rates and
   roll them into hourly/daily/weekly/monthly aggregates stored locally.
4. Render the device table, live rates, totals, trends, and graphs in the UI.

All data stays on your machine (local-first). See `app/PLAN.md` for the
technical plan.

## Roadmap

- [ ] Phase 0 — Scaffold Tauri 2 + Rust + Vite React TS app (see `app/PLAN.md`)
- [ ] Phase 1 — LAN discovery: device list with MAC, IP, online status, band
- [ ] Phase 2 — Deep device-name discovery + nicknames + vendor lookup
- [ ] Phase 3 — Live up/down rates with arrows + network total
- [ ] Phase 4 — Weekly/monthly totals, trends, graphs, history store
- [ ] Phase 5 — Block helper: device identification + Starlink-app guide
- [ ] Phase 6 — Polish: alerts (new device joins), export, settings

## Layout

- `app/` — application source (see [app/PLAN.md](app/PLAN.md))
- `RULEBOOK.md` — working rules, incl. the complex-task subagent gate
- `TRADEMARK.md` — trademark policy (name/logo owned by Don Pely; forks rebrand)
- `LICENSE` — GPL-3.0-or-later

## Tech stack

Tauri 2 desktop app: Rust backend (discovery, polling, storage) + Vite +
React + TypeScript frontend (device table, rates, graphs). Details in
[app/PLAN.md](app/PLAN.md).

## License

Code is GPL-3.0-or-later. See [LICENSE](LICENSE). The WhoUsedMyData name and
logo are trademarks of Don Pely — see [TRADEMARK.md](TRADEMARK.md).
