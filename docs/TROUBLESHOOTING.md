# Troubleshooting

## Daemon not reachable

```text
SmartLink daemon is not running (no socket at …)
```

Start it:

```bash
smartlink-daemon --simulate
# or
systemctl --user status smartlink-daemon
systemctl --user start smartlink-daemon
```

Check the socket:

```bash
ls -l "${XDG_RUNTIME_DIR:-/run/user/$UID}/smartlink/"
smartlink doctor
```

Only one daemon instance can hold the lock. If a stale process exists, stop it before restarting.

## `nmcli` / NetworkManager unavailable

Live and dry-run modes need NetworkManager:

```bash
systemctl status NetworkManager
nmcli general
```

Use simulation when NM or D-Bus is unavailable (CI, containers, headless SSH without a user session):

```bash
smartlink-daemon --simulate
```

## GUI does not start

- Ensure `libgtk-4` runtime libraries are installed.
- Ensure a display is available (`echo $DISPLAY` or Wayland session).
- Confirm the daemon is running (`smartlink doctor`) — the GUI is an IPC client.
- Build with: `cargo build -p smartlink-gui` (needs `libgtk-4-dev` at compile time).

## Switches not applying

1. Confirm mode: `smartlink status` should not say simulation-only if you expect live changes.
2. Live mutations need **`smartlink-daemon --live`** and **`dry_run = false`** in `settings.toml`.
3. Check you are not paused (`smartlink resume`) or locked (`smartlink lock --clear`).
4. Cooldown may delay switches (`switching.cooldown_seconds`).

## Unexpected data usage on limited 5G

- Confirm the network category is `limited`.
- Enable hard limits / review budgets in config or GUI.
- Standby interfaces may still receive OS traffic; raise the interface route metric in NetworkManager rather than expecting SmartLink to rewrite firewall/VPN policy.

## Capacity looks wrong while idle

Idle RX/TX counters are diagnostics only. Capacity estimates come from explicit samples. If samples are stale, wait for the next monitoring cycle or check `measurement_stale_after_seconds`.

## Permission errors

- Do not run the GUI or daemon as root.
- Connection activation uses the same privileges as your desktop NetworkManager session.
- IPC socket must remain user-private (`0600`); do not chmod it world-writable.

## Build / CI failures

```bash
cargo fmt --all -- --check
cargo clippy --workspace --all-targets -- -D warnings
cargo test --workspace
```

Missing GTK headers: install `libgtk-4-dev` `libglib2.0-dev` `pkg-config`.

## Uninstall leftovers

`./scripts/uninstall.sh` removes SmartLink binaries and the user unit only. It **never** deletes NetworkManager profiles. Config/data under `~/.config/smartlink` and `~/.local/share/smartlink` are left for manual removal.
