# SmartLink Architecture

## Goals

1. Prefer unlimited networks when measured performance is acceptable.
2. Use limited mobile data only as a last-resort fallback.
3. Minimize test traffic, especially on limited links.
4. Keep the UI responsive; never run the GUI as root; GUI never owns the monitor loop.
5. Fail safe: simulation / dry-run by default; live NM only with explicit opt-in; rollback on failed switches.

## Crate diagram

```text
┌─────────────────┐   ┌──────────────────┐
│  smartlink-gui  │   │ smartlink (CLI)  │
│     (GTK4)      │   │  smartlink-cli   │
└────────┬────────┘   └────────┬─────────┘
         │                     │
         └──────────┬──────────┘
                    │ length-prefixed JSON over Unix stream
                    ▼
         ┌──────────────────────┐
         │   smartlink-ipc      │
         └──────────┬───────────┘
                    ▼
         ┌──────────────────────┐
         │  smartlink-daemon    │
         └──────────┬───────────┘
     ┌──────────────┼──────────────┬────────────────┐
     ▼              ▼              ▼                ▼
smartlink-     smartlink-     smartlink-      smartlink-
 network        monitor         policy          storage
     │              │              │                │
     └──────────────┴──────┬───────┴────────────────┘
                           ▼
                    smartlink-core
                 (models, config, scoring)
```

| Crate | Role |
|-------|------|
| `smartlink-core` | Shared models, `AppConfig`, scoring helpers, XDG paths |
| `smartlink-network` | NM / dry-run / simulation backends, hardware discovery |
| `smartlink-monitor` | Reachability + capped capacity probes |
| `smartlink-policy` | Switching engine (hysteresis, cooldown, failover/failback) |
| `smartlink-storage` | SQLite persistence (measurements, usage, history) |
| `smartlink-ipc` | Protocol, framing, client/server, lock + socket paths |
| `smartlink-daemon` | Control loop + IPC server binary |
| `smartlink-cli` | `smartlink` CLI binary |
| `smartlink-gui` | GTK4 client binary |

## Daemon vs GUI

| Concern | Owner |
|---------|-------|
| Monitoring loop | **Daemon only** |
| Switching decisions | **Daemon** (`smartlink-policy`) |
| NetworkManager mutations | **Daemon** (live mode only) |
| Persistence | **Daemon** (`smartlink-storage`) |
| Presentation / user actions | **GUI / CLI** via IPC |
| Closing the GUI window | Exits GUI process; **daemon keeps running** |

## IPC

- Socket: `$XDG_RUNTIME_DIR/smartlink/smartlink.sock` (fallback `/tmp/smartlink-$UID/`)
- Lock: `smartlink.lock` beside the socket (single instance)
- Permissions: runtime directory `0700`, socket `0600`
- Framing: `u32` little-endian length + JSON body
- Commands include status, networks, connect, auto enable/disable, pause/resume, usage, history, config get/set, doctor, simulate, lock, emergency 5G, shutdown

## Policy engine (summary)

1. If auto-switch is paused or locked → honor that.
2. If active link loses reachability → accelerated failover.
3. Prefer unlimited when download ≥ `min_acceptable_mbps` (default 7).
4. After consecutive low samples, try other unlimited networks.
5. If none meet the minimum → activate limited fallback.
6. While on limited, periodically test unlimited recovery ≥ `recovery_threshold_mbps` (default 10) with consecutive confirmations.
7. Cooldown + hysteresis prevent thrashing.
8. Failed switch attempts roll back to the previous working connection.

## Monitoring principles

- Idle `/sys/class/net/*/statistics` counters are **not** internet capacity.
- Full-bandwidth tests are avoided; samples are capped and configurable.
- Limited links minimize capacity tests (`minimize_tests_on_limited`).
- Measurements older than `measurement_stale_after_seconds` are marked stale.
- Interface binding for probes is best-effort (`SO_BINDTODEVICE`); VPN policy is never bypassed.

## Run modes

| Mode | How selected | NM mutations |
|------|--------------|--------------|
| Simulation | Default without `--live`, or `--simulate` / `simulation_mode` | None |
| Dry-run | `--dry-run`, or `--live` while `dry_run=true` | Discovery only |
| Live | `--live` **and** `dry_run=false` | Yes |

## Limitations (architecture-level)

- Single Wi-Fi adapter SSID switches can interrupt TCP sessions (SSH, VPN, calls, games).
- SmartLink does **not** implement bandwidth aggregation or MPTCP.
- Local usage counters are not ISP billing.
- See [LIMITATIONS.md](LIMITATIONS.md) for the full honest list.

## Future extension points (not MVP)

- Multi-interface load balancing / MPTCP
- Seamless tunnel-assisted switching
- Bandwidth aggregation
- Per-application routing
- Performance prediction models
- Non-Linux backends
