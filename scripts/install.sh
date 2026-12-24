#!/usr/bin/env bash
# User-local installation for SmartLink (Rust binaries).
# Safe defaults: systemd unit starts the daemon WITHOUT --live.
set -euo pipefail

ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
PREFIX="${PREFIX:-$HOME/.local}"
BIN_DIR="$PREFIX/bin"
APP_DIR="$PREFIX/share/applications"
UNIT_DIR="$HOME/.config/systemd/user"

# Prefer cargo from rustup if present.
if [[ -f "$HOME/.cargo/env" ]]; then
  # shellcheck disable=SC1091
  source "$HOME/.cargo/env"
fi

if ! command -v cargo >/dev/null 2>&1; then
  echo "error: cargo not found. Install Rust via https://rustup.rs/" >&2
  exit 1
fi

echo "Building release binaries…"
cargo build --release \
  --manifest-path "$ROOT/Cargo.toml" \
  -p smartlink-daemon \
  -p smartlink-cli \
  -p smartlink-gui

mkdir -p "$BIN_DIR" "$APP_DIR" "$UNIT_DIR" \
  "$HOME/.config/smartlink" \
  "$HOME/.local/share/smartlink"

install -m 755 "$ROOT/target/release/smartlink-daemon" "$BIN_DIR/smartlink-daemon"
install -m 755 "$ROOT/target/release/smartlink" "$BIN_DIR/smartlink"
install -m 755 "$ROOT/target/release/smartlink-gui" "$BIN_DIR/smartlink-gui"

if [[ ! -f "$HOME/.config/smartlink/settings.toml" ]]; then
  cp "$ROOT/config/smartlink.toml.example" "$HOME/.config/smartlink/settings.toml"
  echo "Installed example config -> $HOME/.config/smartlink/settings.toml"
fi

# Desktop entry launches the GUI only; daemon is separate (systemd or manual).
cat > "$APP_DIR/smartlink.desktop" <<EOF
[Desktop Entry]
Name=SmartLink
Comment=Intelligent Network Manager for Linux
Exec=$BIN_DIR/smartlink-gui
Icon=network-wireless
Terminal=false
Type=Application
Categories=Network;System;
StartupNotify=true
EOF

# Install unit with ExecStart pointing at the installed binary; keep simulation-safe (no --live).
cat > "$UNIT_DIR/smartlink-daemon.service" <<EOF
[Unit]
Description=SmartLink intelligent network switching daemon
Documentation=https://github.com/YasasPasinduFernando/smartlink-rust
After=NetworkManager.service
Wants=NetworkManager.service

[Service]
Type=simple
ExecStart=$BIN_DIR/smartlink-daemon
Restart=on-failure
RestartSec=5
Environment=RUST_LOG=info

[Install]
WantedBy=default.target
EOF

echo
echo "Installed:"
echo "  $BIN_DIR/smartlink-daemon"
echo "  $BIN_DIR/smartlink"
echo "  $BIN_DIR/smartlink-gui"
echo "  $UNIT_DIR/smartlink-daemon.service"
echo "  $APP_DIR/smartlink.desktop"
echo
echo "Next steps (optional):"
echo "  systemctl --user daemon-reload"
echo "  systemctl --user enable --now smartlink-daemon"
echo
echo "Safety: the unit does NOT pass --live. Daemon defaults to simulation."
echo "Live NM mutations require editing the unit / CLI flags AND dry_run=false."
echo "Ensure $BIN_DIR is on your PATH."
