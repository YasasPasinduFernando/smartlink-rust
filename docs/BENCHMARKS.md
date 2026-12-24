# Benchmarks

Measured in an isolated simulation environment (no live NetworkManager mutations). Do not treat figures as guarantees on other hardware.

## Environment

| Field | Value |
|-------|-------|
| Date | 2026-12-25 |
| Distro / kernel | Linux (Ubuntu noble / Linux Mint family) |
| Build | `cargo build --release -p smartlink-daemon -p smartlink-cli` (`opt-level=3`, `lto=thin`, `codegen-units=1`, `strip=symbols`) |
| Mode | `--simulate` (isolated temp `XDG_RUNTIME_DIR` / `XDG_DATA_HOME` / `XDG_CONFIG_HOME`) |
| Binaries | `smartlink-daemon` **6.7 MiB**; `smartlink` CLI **1.8 MiB** |

## Measured results (side-by-side simulation daemon)

| Metric | Rust `v0.2.0-alpha.1` | Python `v0.4.1b1` |
|--------|-----------------------|-------------------|
| Idle `VmRSS` (`/proc/<pid>/status`) | **8.12 MiB** | 25.64 MiB |
| Peak `VmHWM` | **8.12 MiB** | 25.64 MiB |
| Idle CPU (10 s window) | **0.000%** | 0.000% |
| Threads | 2 | 2 |
| Cold start to ready | **152.37 ms** (IPC socket) | 3,090.43 ms (status JSON) |
| CLI `status` round-trip | **3.98 ms** (Unix socket) | — |
| Probe default cap | 128 KB (~92.5 MB/day worst-case unlimited) | 128 KB (~92.5 MB/day worst-case unlimited) |

## Not yet measured

| Metric | Status |
|--------|--------|
| `smartlink-gui` (GTK4) idle RSS | Pending `libgtk-4-dev` installation locally (verified in CI) |
| Live NM mode resource cost | Not measured (requires explicit `--live` opt-in) |
| Long-duration soak (hours) | Pending |

## How to reproduce

```bash
cargo build --release -p smartlink-daemon -p smartlink-cli
TMP="$(mktemp -d)"
./target/release/smartlink-daemon --simulate --runtime-dir "$TMP" &
pid=$!
sleep 2
grep -E 'VmRSS|VmHWM|Threads' /proc/$pid/status
./target/release/smartlink --socket "$TMP/smartlink.sock" status
./target/release/smartlink --socket "$TMP/smartlink.sock" shutdown
rm -rf "$TMP"
```
