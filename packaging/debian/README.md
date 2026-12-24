# Debian packaging (sketch)

SmartLink does not yet ship a polished `.deb`. This directory is a placeholder for a future package.

## Suggested approach

1. Prefer user-local install for now: `./scripts/install.sh` (binaries under `~/.local`, systemd **user** unit).
2. For a system package later, use `cargo deb` or a minimal `dh` sequence that:
   - Builds release binaries from the Cargo workspace
   - Installs `smartlink-daemon`, `smartlink`, `smartlink-gui` under `/usr/bin`
   - Installs a **system or user** unit from `packaging/systemd/smartlink-daemon.service` (adjust paths)
   - Installs `smartlink.desktop` under `/usr/share/applications`
   - Ships `config/smartlink.toml.example` as `/usr/share/doc/smartlink/examples/`
3. Runtime dependencies: `network-manager`, GTK 4 libraries (`libgtk-4-1` and friends).
4. **Never** ship or delete NetworkManager connection profiles from package scripts.

## Draft control metadata

See `control` in this directory for a starting point. Fields are illustrative until the first upload to a PPA or apt repo.
