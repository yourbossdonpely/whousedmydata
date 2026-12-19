# Usage export schema (`export_usage`)

Contract pin for the Phase 6 usage export (ask 7). Producer: the
`export_usage(since_unix, until_unix)` Tauri command returning CSV text
(schema v1, see `build_export_csv`); typed wrapper
`exportUsage(since_unix, until_unix)` in `app/src/lib/tauri.ts` returning
the CSV string, which the frontend saves via download.

## File

- Format: CSV, UTF-8, LF line endings, with a header row.
- Filename: `whousedmydata-export-<period>-<yyyymmdd>.csv`
  (`period` is `week` or `month`).
- One row per device that has measured samples in the period, ordered by
  `down_bytes` descending.

## Columns (schema v1)

| Column | Type | Meaning |
|---|---|---|
| `mac` | lowercase `aa:bb:cc:dd:ee:ff` | Stable device identity (only key). |
| `ip` | string | Last-seen IP, display-only. |
| `name` | string | Display name at export time. |
| `down_bytes` | u64 | Measured downloaded bytes in the period. |
| `up_bytes` | u64 | Measured uploaded bytes in the period. |

## Example

```csv
mac,ip,name,down_bytes,up_bytes
f0:18:98:3b:77:aa,192.168.1.34,Don's MacBook,4500000000,300000000
a4:5e:60:c1:09:f2,192.168.1.21,Living-Room TV,240000000,60000000
```

## Honesty rules (binding)

- Measured rows only: devices with `rate_estimated=true` and no measured
  samples are excluded, never exported as zeros or guesses.
- MAC is the only identity: rows key on MAC; IPs are display-only and may
  change across exports after DHCP churn.
- Whole-link aggregates (dish `getStatus`, UPnP WAN totals) never appear as
  device rows.
- Empty export (no measured samples): the CSV still contains the header
  row only (zero data rows).
