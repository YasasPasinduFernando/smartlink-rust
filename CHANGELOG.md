# Changelog

All notable changes to this project will be documented in this file.

The format is based on [Keep a Changelog](https://keepachangelog.com/en/1.1.0/),
and this project adheres to [Semantic Versioning](https://semver.org/spec/v2.0.0.html).

## [0.2.1-beta.1] — 2026-12-27

### Fixed (Prompted by Yash Parmar's Community Report)

- **Strict interface binding across all Rust probes:** Audited `smartlink-rust` following **Yash Parmar**'s report on `smartlink-python v0.4.2-beta.1` and discovered the same class of gap — Rust's `sample_http_download()`, `adaptive_capacity_sample()`, `check_captive_portal_http()`, and `TcpProbe` previously did not bind to the target interface.
- Added `validate_interface()` / `is_valid_ifname()` and `connect_bound_tcp()` (`libc::setsockopt(SO_BINDTODEVICE)` with RAII fd cleanup, supporting **IPv4 and IPv6**). Probes **fail closed** with 0 bytes consumed when an interface is invalid, missing, down, has no carrier, or cannot be bound.
- Updated `sample_http_download()` (`https://` now passes strict `curl --interface if!<iface>`), `adaptive_capacity_sample()`, `check_captive_portal_http()`, `ReachabilityProbe::probe_on_interface_sync()`, and `TcpProbe` to bind strictly to the target interface.
- Updated `smartlink-daemon` (`state.rs`) to validate interfaces, require non-empty `p.interface`, track per-connection capacity intervals, run a bound captive check before capacity sampling, and pass `Some(iface)` to every probe.
- Added bracketed IPv6 URL parsing and non-2xx/3xx status rejection on capacity downloads.

### Added

- Isolated Linux network-namespace integration tests (`crates/smartlink-monitor/tests/interface_binding.rs`) verifying zero cross-interface leakage, IPv4/IPv6 bound probes, redirect rejection, and strict `curl --interface if!` behavior.

## [0.2.0-beta.1] — 2026-12-25

### Added

- **Payload-timed HTTP capacity sampling & adaptive confirmation:** Added pure-std HTTP/1.1 range-download sampler (`sample_http_download`), `https://` `curl` write-out fallback, `needs_confirmation_sample()`, and `adaptive_capacity_sample()` in `smartlink-monitor::probe`, wired into `smartlink-daemon` (active profile only, gated by `capacity_sample_interval_seconds` and `minimize_tests_on_limited`).
- **Native GTK4 GUI verified end-to-end:** Built and linked `smartlink-gui` (4.2 MiB) against GTK 4.14.5 + `ksni` StatusNotifierItem tray; passed full-workspace `cargo clippy --workspace --all-targets -- -D warnings` and `cargo test --release --workspace` (**64 passed; 0 failed; 1 ignored**).
- **GUI page launch support:** Added `SMARTLINK_INITIAL_PAGE` (`dashboard|networks|analytics|settings`) for deterministic automated verification and screenshot capture.
- **Authentic screenshots:** Added real GTK4 window captures (`dashboard.png`, `networks.png`, `analytics.png`, `settings.png`) and captured CLI terminal output (`cli.png`).
- **5-iteration fair benchmarks:** `162.30 ms` median cold start to IPC socket, `8.24 MiB` idle `VmRSS`, `0.000%` idle CPU, `4.71 ms` CLI IPC round-trip, `144.20 MiB` GTK4 GUI `VmRSS` (Cairo software renderer under Xvfb).

## [0.2.0-alpha.1] — 2026-12-25

### Security

- Upgraded `rusqlite` (`0.32` → `0.44`) to pull a patched `libsqlite3-sys`, resolving **RUSTSEC-2026-0459** (medium-severity SQLite advisory reported by `cargo audit`).
- Restricted captive-portal checks to `http://` only and disabled redirect following.
- Guarded `NmBackend::deactivate_active()` to skip VPN tunnels, bridges, and loopback interfaces.
- Sanitized repository for public release (fresh Git history; removed host identifiers, ISP demo names, private references, and local restore notes).

### Fixed

- **Stale measurement guard:** `SwitchingEngine::evaluate()` now requires `!m.is_stale && m.is_capacity_estimate` before treating an unlimited link as acceptable.
- **Single-adapter probe guard:** Daemon non-simulation `collect_measurements()` now probes only the active profile (or distinct UP interfaces on multi-interface hosts) instead of probing every saved disconnected SSID.
- **Probe budget default:** Lowered `capacity_sample_max_bytes` default from `2_000_000` (2 MB) to `128_000` (128 KB) and added stricter config validation (`interval_seconds`, `capacity_sample_max_bytes`, `recovery_threshold_mbps`).
- Simplified redundant condition in `recovered_unlimited()`.

### Added

- Read-only routing, VPN default-route, and standby-leak module (`smartlink-network::routing`), surfaced in `smartlink doctor` and pausing auto-switching when a VPN owns default routing.
- Automatic metered-network detection from NetworkManager's `connection.metered` D-Bus setting (`NM_METERED_YES` / `NM_METERED_GUESS_YES`).
- Zero-dependency HTTP/1.1 `generate_204`-style captive-portal helper (`smartlink-monitor::probe::check_captive_portal_http`).
- Regression tests for stale-measurement policy, routing/VPN detection, and captive-portal redirect handling.

## [0.1.0] — 2026-12-09

- Initial Rust Cargo workspace rewrite: `smartlink-core`, `smartlink-policy`, `smartlink-network`, `smartlink-monitor`, `smartlink-storage`, `smartlink-ipc`, `smartlink-daemon`, `smartlink-cli`, `smartlink-gui`.
