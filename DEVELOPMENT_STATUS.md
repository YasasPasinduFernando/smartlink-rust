# SmartLink (Rust) — Development Status

Last updated: 2026-12-25  
Version: **`v0.2.0-alpha.1`** (pre-release)

## Repository

- https://github.com/YasasPasinduFernando/smartlink-rust (public)
- Stack: Rust (Cargo workspace) + `zbus` (NetworkManager D-Bus) + SQLite (`rusqlite 0.44`) + GTK4 GUI (`smartlink-gui`)
- Checks (headless crates):
  - `cargo fmt --all -- --check` — **clean**
  - `cargo clippy --workspace --exclude smartlink-gui --all-targets -- -D warnings` — **0 warnings**
  - `cargo test --workspace --exclude smartlink-gui` — **54 passed; 0 failed**
  - `cargo audit` — **0 vulnerabilities** (4 upstream `unmaintained` warnings documented in `SECURITY.md`)
- Release binaries: `smartlink-daemon` (**6.7 MiB**), `smartlink` CLI (**1.8 MiB**)

## Feature matrix

| Requirement | Status |
|-------------|--------|
| Hardware capability detection (sysfs) | Implemented + unit tested |
| Prefer unlimited / limited fallback / failback | Implemented + integration tested |
| Stale measurement & capacity guard | Fixed in `0.2.0-alpha.1` + tested |
| Single-adapter probe guard | Fixed in `0.2.0-alpha.1` |
| VPN default-route pause & standby-leak check | Added in `0.2.0-alpha.1` (`smartlink-network::routing`) |
| Captive portal check (no redirect, `http://` only) | Added in `0.2.0-alpha.1` (`smartlink-monitor::probe`) |
| Metered network awareness (`connection.metered`) | Added in `0.2.0-alpha.1` (`smartlink-network::nm`) |
| Payload-timed HTTP capacity sampling | **Not yet implemented** (planned for beta; Python reference has this) |
| Daemon / Unix IPC / CLI | Implemented + smoke tested |
| GTK4 GUI (`smartlink-gui`) | Code present; requires `libgtk-4-dev` (verified in CI, not built on headless host) |
| Conservative probe cap (`128_000` B) | Fixed in `0.2.0-alpha.1` |
| Live NM switching acceptance | **Not executed automatically** — requires `--live` and `dry_run = false` |

## Measured performance (simulation daemon)

- Idle `VmRSS`: **8.12 MiB** (`VmHWM`: **8.12 MiB**, 2 threads, **0.000%** idle CPU over 10 s)
- Cold start to IPC socket ready: **152.37 ms**
- CLI `status` round-trip: **3.98 ms**
