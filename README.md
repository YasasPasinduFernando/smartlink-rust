# SmartLink (Rust)

**Intelligent Network Manager for Linux** — background daemon, Unix IPC CLI, and native GTK4 desktop client + StatusNotifierItem tray written in Rust.

Current release: **`v0.2.1-beta.1`** (pre-release).
For the Python / PySide6 reference implementation, see [smartlink-python](https://github.com/YasasPasinduFernando/smartlink-python).

> [!NOTE]
> SmartLink **does not** claim simultaneous multi-Wi-Fi connections on single-radio hardware, **does not** aggregate bandwidth across interfaces, and **does not** store Wi-Fi passwords. NetworkManager remains the credential store.

## Screenshots (Native GTK4 & CLI — Simulation Mode)

| Dashboard | Networks |
|-----------|----------|
| ![Dashboard](docs/screenshots/dashboard.png) | ![Networks](docs/screenshots/networks.png) |

| Analytics | Settings |
|-----------|----------|
| ![Analytics](docs/screenshots/analytics.png) | ![Settings](docs/screenshots/settings.png) |

![CLI Output](docs/screenshots/cli.png)

## Architecture

```text
smartlink-gui (GTK4 + ksni tray) / smartlink (CLI)
                │  Unix IPC ($XDG_RUNTIME_DIR/smartlink/smartlink.sock)
                ▼
         smartlink-daemon
                │
    ┌───────────┼──────────┬───────────┐
    ▼           ▼          ▼           ▼
 network     monitor     policy     storage
 (NM/sim)   (probes)    (engine)   (SQLite)
```

## Key Features

- **Ultra-lightweight daemon:** `8.24 MiB` median idle `VmRSS`, `0.000%` idle CPU (10 s), `162.3 ms` median cold start to IPC socket, `4.71 ms` CLI round-trip.
- **Direct NetworkManager D-Bus (`zbus`):** automatic `connection.metered` detection (`NM_METERED_YES` / `NM_METERED_GUESS_YES`) and safe `deactivate_active()` skipping VPN/bridge/loopback.
- **Strict interface-bound probing:** TCP reachability, captive-portal checks, and HTTP/HTTPS capacity samples validate the target interface via sysfs and bind strictly via `SO_BINDTODEVICE` (`curl --interface if!<iface>` for HTTPS; IPv4 & IPv6 supported). Invalid, missing, down, disconnected (`carrier=0`), or unbindable interfaces **fail closed** with 0 bytes consumed and never fall back to another route *(audited and fixed following Yash Parmar's report on `smartlink-python v0.4.2-beta.1`)*. Hostname DNS resolution uses the OS resolver; pass IP literals for strict per-interface DNS isolation.
- **Payload-timed HTTP capacity sampling:** pure-std `http://` range-download sampler (and strict-bound `curl` write-out fallback for `https://`) with adaptive near-threshold confirmation (`needs_confirmation_sample`), redirect/non-2xx rejection, and strict `http`/`https` scheme validation.
- **Captive portal detection:** zero-dependency redirect-free `generate_204`-style HTTP check.
- **Single-adapter probe guard:** non-simulation daemon ticks probe only the active profile (or distinct UP interfaces on multi-interface hosts).
- **VPN & standby-leak protection:** read-only `smartlink-network::routing` inspection pauses auto-switching when a VPN owns a default route and surfaces status in `smartlink doctor`.
- **Native GTK4 GUI + StatusNotifierItem tray (`ksni`):** built, linked, and verified against GTK 4.14.5 under Xvfb (`Dashboard`, `Networks`, `Analytics`, `Settings`).
- **Safe defaults:** simulation mode by default; live mutations require **both** `smartlink-daemon --live` **and** `dry_run = false`.

## Measured Performance (Simulation, 5-Iteration Median)

| Metric | Rust `v0.2.0-beta.1` | Python `v0.4.2-beta.1` |
|--------|----------------------|------------------------|
| Daemon idle `VmRSS` | **8.24 MiB** | 25.62 MiB |
| Daemon idle CPU (10 s) | **0.000%** | 0.000% |
| Daemon cold start to ready | **162.30 ms** (IPC socket) | 285.15 ms (`status.json`) |
| CLI IPC `status` round-trip | **4.71 ms** | — |
| GUI `VmRSS` | 144.20 MiB *(GTK4 cairo/Xvfb)* | **79.84 MiB** *(PySide6 offscreen)* |
| Binary sizes | `6.8M` daemon · `4.2M` GUI · `1.8M` CLI | venv (~250 MB w/ Qt) |

See [docs/BENCHMARKS.md](docs/BENCHMARKS.md) for methodology and renderer caveats.

## Verification

- `cargo fmt --all -- --check` — clean
- `cargo clippy --workspace --all-targets -- -D warnings` (incl. `smartlink-gui`) — **0 warnings**
- `cargo test --release --workspace` (incl. `smartlink-gui`) — **64 passed; 0 failed; 1 ignored**
- `cargo audit` — **0 vulnerabilities** *(4 upstream `unmaintained` warnings documented in [SECURITY.md](SECURITY.md))*
- `gitleaks` & `trufflehog` — **0 secrets found**

## Quick start

```bash
# Headless daemon + CLI
cargo build --release -p smartlink-daemon -p smartlink-cli
./target/release/smartlink-daemon --simulate &
./target/release/smartlink status
./target/release/smartlink doctor

# Native GTK4 GUI (requires libgtk-4-dev)
cargo build --release -p smartlink-gui
./target/release/smartlink-gui
```

## Credits

Thanks to **Yash Parmar** for reporting the interface-binding bug in `smartlink-python v0.4.2-beta.1`, which prompted the cross-repo audit and strict binding fix in `smartlink-rust`.

## License

MIT — see [LICENSE](LICENSE).
