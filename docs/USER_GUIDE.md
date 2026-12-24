# SmartLink User Guide

## Concepts

SmartLink runs a **daemon** that monitors networks and (optionally) switches NetworkManager connections. The **CLI** and **GTK4 GUI** are thin clients over a local Unix socket.

Safe defaults: the daemon prefers **simulation**. Live switching is an explicit opt-in.

## First launch (safe)

```bash
# Terminal 1 — simulation daemon
smartlink-daemon --simulate
# or: cargo run -p smartlink-daemon -- --simulate

# Terminal 2 — inspect
smartlink status
smartlink networks
smartlink doctor

# Optional GUI
smartlink-gui
```

## Day-to-day with NetworkManager

```bash
# Discover via NM; plan only (no mutations)
smartlink-daemon --dry-run

# Apply real switches (also set dry_run = false in settings.toml)
smartlink-daemon --live
```

Or install the user unit (still simulation-safe by default):

```bash
./scripts/install.sh
systemctl --user enable --now smartlink-daemon
smartlink-gui
```

## CLI cheat sheet

| Command | Purpose |
|---------|---------|
| `smartlink status` | Active network, auto-switch state, mode |
| `smartlink networks` | Known / discovered profiles |
| `smartlink connect <uuid>` | Manual connect |
| `smartlink auto enable\|disable` | Toggle automatic switching |
| `smartlink pause` / `resume` | Temporarily stop / resume auto decisions |
| `smartlink usage` | Local data usage summary |
| `smartlink history` | Recent switch events |
| `smartlink config` | Print daemon config |
| `smartlink config --set file.toml` | Apply a TOML config |
| `smartlink doctor` | Diagnose daemon / environment |
| `smartlink simulate <scenario>` | Drive simulation (sim mode only) |
| `smartlink lock <uuid>` / `--clear` | Pin or unpin a connection |
| `smartlink emergency5g` | Emergency override onto limited mobile data |
| `smartlink shutdown` | Stop the daemon |
| `smartlink daemon` | Print how to start the daemon |
| `smartlink --json …` | Machine-readable output |

## GUI

- Dashboard shows active network, estimated capacity, auto-switch state, and adapters.
- Network management edits category / priority / budget metadata; credentials stay in NetworkManager.
- Settings map to `AppConfig` fields (monitoring, switching, data budget, dry-run / simulation).
- Closing the window exits the GUI only; the daemon keeps monitoring.
- Optional tray (status notifier) when the `tray` feature is enabled at build time.

## Configuration

Default path: `~/.config/smartlink/settings.toml`

```bash
cp config/smartlink.toml.example ~/.config/smartlink/settings.toml
```

| Setting | Default | Meaning |
|---------|---------|---------|
| `dry_run` | `true` | Block live mutations even with `--live` until cleared |
| `simulation_mode` | `false` | Force simulation backend when true |
| `switching.min_acceptable_mbps` | 7 | Unlimited below this is “too slow” |
| `switching.recovery_threshold_mbps` | 10 | Unlimited must recover above this to reclaim traffic |
| `switching.preferred_target_mbps` | 20 | Scoring saturation point |
| `switching.cooldown_seconds` | 30 | Minimum time between switches |
| `monitoring.interval_seconds` | 15 | Background cycle period |
| `data_budget.warn_at_pct` | 50/75/90/100 | Local budget warnings |

## Data protection

- Daily/monthly counters are stored locally in SQLite (`~/.local/share/smartlink/`).
- Warnings fire at configured percentages of a network’s limit.
- Hard limits can block auto-use of a limited network until emergency override.
- **Local totals are not ISP bills.**

## Single vs multiple adapters

- **Single Wi-Fi adapter:** switching SSIDs may briefly drop TCP sessions. SmartLink will not claim this is seamless.
- **Multiple adapters / USB tether:** limited 5G can stay available as a standby path; SmartLink still prefers unlimited when acceptable.
- **No aggregation:** using two interfaces does not sum their bandwidth into one pipe.
