# Development Guide

## Setup

```bash
git clone https://github.com/YasasPasinduFernando/smartlink-rust.git
cd smartlink

# Toolchain
curl --proto '=https' --tlsv1.2 -sSf https://sh.rustup.rs | sh
rustup component add rustfmt clippy

# System packages (Debian/Ubuntu/Mint)
sudo apt-get install -y \
  build-essential pkg-config \
  libgtk-4-dev libglib2.0-dev \
  network-manager
```

## Workspace layout

```text
crates/
  smartlink-core/      # models, AppConfig, scoring
  smartlink-network/   # NM / dry-run / simulation
  smartlink-monitor/   # probes
  smartlink-policy/    # switching engine
  smartlink-storage/   # SQLite
  smartlink-ipc/       # Unix IPC protocol
  smartlink-daemon/    # daemon binary
  smartlink-cli/       # `smartlink` binary
  smartlink-gui/       # GTK4 binary
config/smartlink.toml.example
packaging/systemd/smartlink-daemon.service
scripts/{install,uninstall}.sh
```

## Common commands

```bash
cargo build --workspace
cargo test --workspace
cargo fmt --all
cargo clippy --workspace --all-targets -- -D warnings

# Simulation daemon + CLI
cargo run -p smartlink-daemon -- --simulate
cargo run -p smartlink-cli -- status

# GUI (requires display + daemon)
cargo run -p smartlink-gui

# Release binaries
cargo build --release -p smartlink-daemon -p smartlink-cli -p smartlink-gui
```

Binaries after release build:

- `target/release/smartlink-daemon`
- `target/release/smartlink`
- `target/release/smartlink-gui`

## Safety rules

- Never mutate the developer’s live network without explicit approval.
- Prefer `--simulate` and dry-run backends in automation and CI.
- Never commit credentials, Wi-Fi passwords, tokens, personal SSIDs, or local `*.db` files.
- Live mode requires `--live` and `dry_run = false` — keep that dual gate intact.

## Simulation scenarios

The network crate ships a deterministic demo backend (`SimulationBackend::demo`) used by the daemon’s `--simulate` path. Drive scenarios through the CLI when the daemon is in simulation mode:

```bash
smartlink simulate <scenario>
```

Extend scenarios in `crates/smartlink-network` rather than inventing ad-hoc networks in the GUI.

## Config / XDG

| Path | Purpose |
|------|---------|
| `~/.config/smartlink/settings.toml` | `AppConfig` |
| `~/.local/share/smartlink/smartlink.db` | SQLite |
| `$XDG_RUNTIME_DIR/smartlink/smartlink.sock` | IPC |
| Overrides | `SMARTLINK_CONFIG_DIR`, `SMARTLINK_DB_PATH` |

Keep `config/smartlink.toml.example` in sync with `AppConfig` in `crates/smartlink-core/src/config.rs`.

## Agent knowledge

Cursor project skills (committed with the repo) live under `.cursor/skills/`:

- `smartlink` — architecture, defaults, commands
- `smartlink-safety` — live-network rules
- `smartlink-restore` — clone and rebuild after a PC format

`AGENTS.md` points agents at those skills. After reinstalling Linux, clone this repository; do not expect local `target/`, SQLite history, or rustup to survive.

## Packaging notes

- User install: `./scripts/install.sh` → `~/.local/bin`, systemd user unit, desktop file.
- Unit file: `packaging/systemd/smartlink-daemon.service` (`Type=simple`, no `sd_notify`).
- Future `.deb` sketches live under `packaging/debian/`.
- Uninstall must **never** delete NetworkManager connection profiles.
