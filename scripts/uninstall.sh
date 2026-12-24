#!/usr/bin/env bash
# Remove SmartLink user-local binaries and systemd unit only.
# NEVER deletes NetworkManager connection profiles or system NM config.
set -euo pipefail

PREFIX="${PREFIX:-$HOME/.local}"
BIN_DIR="$PREFIX/bin"
APP_DIR="$PREFIX/share/applications"
UNIT_DIR="$HOME/.config/systemd/user"

echo "Stopping SmartLink user service (if present)…"
systemctl --user disable --now smartlink-daemon.service 2>/dev/null || true
# Legacy Python unit name, if somehow still installed:
systemctl --user disable --now smartlink.service 2>/dev/null || true

rm -f "$UNIT_DIR/smartlink-daemon.service"
rm -f "$UNIT_DIR/smartlink.service"

rm -f "$BIN_DIR/smartlink-daemon"
rm -f "$BIN_DIR/smartlink"
rm -f "$BIN_DIR/smartlink-gui"
rm -f "$APP_DIR/smartlink.desktop"

# Old Python venv layout (harmless if absent)
rm -rf "$PREFIX/share/smartlink/venv"

systemctl --user daemon-reload 2>/dev/null || true

echo "SmartLink binaries and user units removed."
echo
echo "Left in place (remove manually if desired):"
echo "  ~/.config/smartlink"
echo "  ~/.local/share/smartlink"
echo "  ~/.local/state/smartlink"
echo
echo "NetworkManager profiles were NOT modified or deleted."
