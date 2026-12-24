# SmartLink (Rust)

**Intelligent Network Manager for Linux** — background daemon, Unix IPC CLI, and native GTK4 desktop client written in Rust.

Current release: **`v0.2.0-alpha.1`** (pre-release).
For the Python / PySide6 reference implementation, see [smartlink-python](https://github.com/YasasPasinduFernando/smartlink-python).

> [!NOTE]
> SmartLink **does not** claim simultaneous multi-Wi-Fi connections on single-radio hardware, **does not** aggregate bandwidth across interfaces, and **does not** store Wi-Fi passwords. NetworkManager remains the credential store.

## Architecture

```text
smartlink-gui (GTK4) / smartlink (CLI)
                │  Unix IPC ($XDG_RUNTIME_DIR/smartlink/smartlink.sock)
                ▼
         smartlink-daemon
                │
    ┌───────────┼──────────┬───────────┐
    ▼           ▼          ▼           ▼
 network     monitor     policy     storage
 (NM/sim)   (probes)    (engine)   (SQLite)
```

- **Library crates:** `smartlink-core`, `smartlink-network`, `smartlink-monitor`, `smartlink-policy`, `smartlink-storage`, `smartlink-ipc`
- **Binaries:** `smartlink-daemon`, `smartlink` (CLI), `smartlink-gui` (GTK4)

## Key Features

- **Ultra-lightweight daemon:** ~8 MiB idle RSS, ~0% idle CPU, single-threaded Tokio runtime.
- **Direct NetworkManager D-Bus integration (`zbus`):** no shelling out for discovery or activation; automatic `connection.metered` detection (`NM_METERED_YES` / `NM_METERED_GUESS_YES`).
- **Safe single-adapter probing:** only probes the active profile (or distinct UP interfaces on multi-interface hosts); never attributes active-route reachability to disconnected saved SSIDs.
- **VPN & standby-leak protection:** read-only `ip route`/`ip link` inspection pauses auto-switching when a VPN owns a default route and reports standby limited-interface leaks in `smartlink doctor`.
- **Captive portal detection:** zero-dependency HTTP/1.1 `generate_204`-style check without following redirects (`http://` only).
- **Safe deactivation:** `deactivate_active()` skips VPN tunnels, bridges, and loopback interfaces.
- **Stale-measurement guard:** stale or non-capacity measurements never keep an unlimited link marked acceptable.
- **Conservative probe budget defaults:** `capacity_sample_max_bytes = 128_000` (128 KB) instead of 2 MB, with config validation.
- **Safe defaults:** simulation mode by default; live mutations require **both** `smartlink-daemon --live` **and** `dry_run = false` in `settings.toml`.

## Requirements

- Linux with NetworkManager (`org.freedesktop.NetworkManager` D-Bus)
- Rust toolchain (edition 2021)
- GTK 4 development packages **only** if building `smartlink-gui` (`libgtk-4-dev`, etc.)

## Quick start

```bash
# Build headless daemon + CLI (no GTK required)
cargo build --release -p smartlink-daemon -p smartlink-cli

# Safe simulation daemon
./target/release/smartlink-daemon --simulate &

# CLI commands
./target/release/smartlink status
./target/release/smartlink networks
./target/release/smartlink doctor
./target/release/smartlink shutdown

# Build GTK4 GUI (requires libgtk-4-dev)
cargo build --release -p smartlink-gui
```

Optional user-local install / uninstall:

```bash
./scripts/install.sh
./scripts/uninstall.sh
```

## Verification

```bash
cargo fmt --all -- --check
cargo clippy --workspace --exclude smartlink-gui --all-targets -- -D warnings
cargo test --workspace --exclude smartlink-gui
cargo audit
```

CI additionally installs GTK4 development headers and builds/checks `smartlink-gui`.

## Documentation

- [Architecture](docs/ARCHITECTURE.md)
- [Selection algorithm](docs/ALGORITHM.md)
- [Benchmarks](docs/BENCHMARKS.md)
- [User guide](docs/USER_GUIDE.md)
- [Troubleshooting](docs/TROUBLESHOOTING.md)
- [Limitations](docs/LIMITATIONS.md)
- [Security](SECURITY.md)
- [Changelog](CHANGELOG.md)
- [Development status](DEVELOPMENT_STATUS.md)

## License

MIT — see [LICENSE](LICENSE).
