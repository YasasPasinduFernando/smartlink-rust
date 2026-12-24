# Contributing to SmartLink

Thanks for helping improve SmartLink. This project is a Rust / GTK4 Linux application with a strict safety bias toward simulation and dry-run.

## Development setup

1. Install a recent Rust toolchain via [rustup](https://rustup.rs/).
2. On Debian/Ubuntu/Mint, install build deps for NetworkManager probing and GTK4:

   ```bash
   sudo apt-get install -y \
     build-essential pkg-config \
     libgtk-4-dev libglib2.0-dev \
     libnm-dev network-manager
   ```

3. Clone and build:

   ```bash
   git clone https://github.com/YasasPasinduFernando/smartlink-rust.git
   cd smartlink
   cargo build --workspace
   ```

## Before opening a PR

Run locally:

```bash
cargo fmt --all
cargo clippy --workspace --all-targets -- -D warnings
cargo test --workspace
```

Optional release check:

```bash
cargo build --release --workspace
```

Do **not** require real Wi-Fi hardware for tests. Prefer simulation / mocked NetworkManager paths.

## PR process

1. Branch from `main` with a focused change.
2. Keep commits readable; prefer one logical change per PR when practical.
3. Update docs when behavior or config fields change (`config/smartlink.toml.example`, `docs/`, `CHANGELOG.md`).
4. Describe safety impact in the PR body (does this touch live NM? IPC permissions? defaults?).
5. Wait for CI (fmt, clippy, test, release build, audit) to pass.

## Safety rules

- Never mutate a developer’s live network without explicit approval.
- Prefer `smartlink-daemon --simulate` and dry-run backends in automation.
- Never commit credentials, Wi-Fi passwords, tokens, personal SSIDs, or local `*.db` files.
- Do not force-push shared branches or overwrite unrelated history.

## Code style

- Idiomatic Rust; avoid `unsafe` unless documented and necessary.
- Match existing module boundaries (`core` / `network` / `policy` / `ipc` / …).
- GUI talks to the daemon over IPC only — do not start a second monitor loop inside the GUI.