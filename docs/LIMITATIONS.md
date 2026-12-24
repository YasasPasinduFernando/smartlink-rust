# Technical Limitations

SmartLink is intentionally honest about what it can and cannot do. This document mirrors the product spec (§19 and related non-goals).

## Session interruption

Switching from one ISP or network to another can change the public IP address and interrupt existing TCP (and related) sessions.

Possible interruptions include:

- SSH sessions
- VPN connections
- Video calls
- Online games
- Downloads
- WebSocket connections

On a **single Wi-Fi adapter**, changing SSID/profile is typically break-before-make: connectivity drops briefly while the new association completes. SmartLink will **not** claim seamless switching unless a verified make-before-break path is implemented and tested.

Multi-interface make-before-break can reduce downtime where a second interface is already up, but it still does **not** guarantee uninterrupted sessions.

## Not bandwidth aggregation

Having multiple interfaces connected does **not** mean throughput is the sum of those links.

SmartLink does **not** implement:

- Bandwidth aggregation
- MPTCP bonding
- Per-flow load balancing across uplinks as a combined pipe

Do not advertise “faster because two networks are up” unless a real aggregation feature exists and is measured.

## Distinction of terms

| Term | What SmartLink means |
|------|----------------------|
| Automatic Wi-Fi switching | Choosing among saved NM Wi-Fi profiles based on policy |
| Failover | Moving to a backup/limited link when the preferred path fails or is too slow |
| Failback | Returning to unlimited when it recovers above threshold |
| Load balancing | **Not implemented** (splitting flows across interfaces) |
| Bandwidth aggregation | **Not implemented** |
| Seamless session continuity | **Not claimed** for single-adapter switches |

## Data accounting

- Local SQLite counters estimate usage from host-visible statistics and SmartLink’s own samples.
- They are **not** ISP billing meters and may diverge from carrier invoices.
- Standby interfaces can still carry OS traffic outside SmartLink’s control.

## Security / policy boundaries

- Does not store Wi-Fi passwords (NetworkManager remains the store).
- Does not bypass VPN routing or rewrite firewall / DNS policy.
- Does not automatically join unknown public Wi-Fi networks.
- Does not send private network metadata to external telemetry services.
- Probe interface binding (`SO_BINDTODEVICE`) is best-effort and may fail under VPN or policy routing.

## Hardware assumptions

- Default development environment is a **single** Wi-Fi adapter. Multi-adapter behavior is supported in policy where interfaces exist, but tests must not assume USB Wi-Fi or tether hardware.
- Capability detection is required; the app must never hard-code “two radios.”

## Operational limits

- Live NetworkManager mutations are disabled unless explicitly opted in (`--live` and `dry_run = false`).
- Only one daemon instance per user runtime directory (socket lock).
- Capacity tests are capped; they are estimates, not certified speed tests.
- Suspend/resume handling is best-effort via optional logind signals.

## Future work (explicitly out of MVP)

See [ARCHITECTURE.md](ARCHITECTURE.md) “Future extension points”: MPTCP, tunnel-assisted seamless handoff, aggregation, per-app routing, prediction models, non-Linux backends.
