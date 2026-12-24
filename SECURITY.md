# Security Policy

## Threat model (summary)

SmartLink can change which NetworkManager connection is active. An attacker who can control the daemon or its IPC channel could disrupt connectivity, force failover onto a limited (metered) link, or thrash switching.

SmartLink is a **local, single-user** tool. It is not a multi-tenant service and does not accept remote network connections.

### In scope

- Unauthorized local users abusing a world-writable IPC socket
- Malicious or malformed IPC requests crashing or confusing the daemon
- Accidental live NetworkManager mutations during development / CI
- Credential leakage if the app ever stored Wi-Fi passwords (it must not)
- Supply-chain issues in Rust dependencies used for network/IPC

### Out of scope (for now)

- Kernel / NetworkManager privilege-escalation bugs
- Physical access to an unlocked desktop session
- Compromised user account that already owns the systemd user session

## Safeguards

| Control | Behavior |
|---------|----------|
| Safe defaults | Daemon starts in **simulation** unless configured/flagged otherwise. Live mutations need `--live` **and** `dry_run = false`. |
| No password storage | SmartLink uses existing NetworkManager profiles only. It never reads, writes, or caches Wi-Fi PSKs. |
| IPC permissions | Socket under `$XDG_RUNTIME_DIR/smartlink/` (mode `0700` dir, `0600` socket). Single-instance lock alongside the socket. |
| Request validation | IPC messages are length-prefixed JSON; malformed requests are rejected. |
| No root GUI | `smartlink-gui` runs as the desktop user. |
| No remote telemetry | No private network metadata is sent to external services. |
| Rollback | Failed switches attempt to restore the previous working connection where possible. |
| VPN / firewall | SmartLink does not rewrite firewall rules or bypass VPN routing policy. |

## Reporting a vulnerability

Please **do not** open a public GitHub issue for security-sensitive reports.

1. Email or message the maintainers privately (repository owner: see GitHub profile for contact), or open a **private** security advisory if the repository enables that feature.
2. Include: affected version / commit, environment (distro), reproduction steps, and impact.
3. Allow reasonable time for a fix before public disclosure.

We will acknowledge reports and coordinate a fix / advisory when appropriate.

## Dependency review

CI runs `cargo audit` on `Cargo.lock`:

- **0 vulnerabilities** as of `v0.2.0-alpha.1` (`rusqlite` upgraded to `0.44` / `libsqlite3-sys 0.41.0` to resolve `RUSTSEC-2026-0459`).
- 4 upstream **unmaintained** informational warnings remain with no fixed upgrade available yet (`chrono`, `zbus_names`, `zvariant`, `zvariant_derive`). These are monitored and will be updated as upstream releases become available.