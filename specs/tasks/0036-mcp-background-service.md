---
id: 0036-mcp-background-service
status: draft
scope: [docs/mcp.md, README.md, scripts/install-mcp.sh]
created: 2026-11-09
source: User 2026-11-09: install MCP and run it as a background process (launchd on macOS, systemd on Linux)
depends: [0039-service-protocol-research]
---
# Task: mcp background service

## Plan

- [ ] Write `scripts/install-mcp.sh` (POSIX sh, macOS and Linux): `cargo install specdev-mcp` (`--features decide-metal` on Apple Silicon; `--path crates/mcp` with `--local` for development), then `specdev-mcp prepare`. Print each command before running it; stop on the first failure.
- [ ] macOS: write `~/Library/LaunchAgents/dev.specdev.mcp.plist` (absolute binary path, `serve`, RunAtLoad, KeepAlive on crash, `SPECDEV_MCP_*` variables set at install time copied into the environment) and load it with `launchctl bootstrap gui/$(id -u)`. Linux: write `~/.config/systemd/user/specdev-mcp.service` and run `systemctl --user enable --now`. stdout and stderr go to `~/.specdev/logs/mcp.log` (`SPECDEV_HOME` override).
- [ ] `--uninstall` stops and removes the unit and leaves the binary, logs, and model cache; `--status` shows whether the unit is loaded and whether `/mcp` answers. Rerunning after an upgrade is idempotent (reload, not duplicate).
- [ ] Docs: `docs/mcp.md` and README give three paths — the script, Homebrew (`brew services start specdev-mcp`, via the formula's `service do` block in 0012, after release), and plain `cargo install` plus foreground `serve`. Cover upgrade, restart, uninstall, logs, and client JSON. CLI-only installs never install a service or download weights.
- [ ] Verify on macOS: install, logout/login survival, crash restart, two clients connected at once, reconnect after restart, uninstall. Linux in a VM where possible; record what was tested.

## Acceptance

- [ ] `sh -n scripts/install-mcp.sh`
- [ ] `shellcheck scripts/install-mcp.sh`
- [ ] `specdev check`

## Manual checks

- [ ] Operator installs the service on their Mac, connects two clients, restarts the service, and both reconnect; uninstall leaves nothing running.

## Context

Direction 2026-11-10 (operator): the background service is required. It now depends on 0039, which picks the socket path, permissions, and lifecycle the unit must set up; the `/mcp` check in `--status` becomes the new protocol's status call, and binary names follow 0040's rename. The old dependency on 0033 is dropped (0033 is parked in `tmp/tasks/`).

Operator 2026-11-09: install the MCP and run it as a background process. Replaces the setup half of retired draft 0025 (dual binary workflow); its release half is in 0034, Nix/Homebrew stay in 0011/0012.

Carried over from 0025: document start/stop, client configuration, device setup, upgrades, and recovery; test CLI with MCP absent and MCP with weights absent, and neither install path silently fetches a model. Record client SDK/version, transport, concurrency, disconnect/reconnect, service restart, and failure reporting; support claims cover tested configurations only.

Operator 2026-11-09 (revised): service bootstrap must not be part of the MCP binary. `cargo install` has no post-install hook, so cargo users get this script; Homebrew users get `brew services` from the formula (0012), which drives launchd on macOS and systemd on Linux. The binary keeps only `serve` and `prepare`.

The script writes only `~/Library/LaunchAgents/dev.specdev.mcp.plist` or `~/.config/systemd/user/specdev-mcp.service`, plus `~/.specdev/logs/`. It runs after 0033 in the release 0.5 chain so its docs describe the final tool set; 0034 publishes after it, and the docs name crates.io as the source once 0034 lands.

## Summary

`scripts/install-mcp.sh` installs `specdev-mcp` and runs it as a per-user background service (launchd on macOS, systemd on Linux), with logs in `~/.specdev/logs/`; no service code in the binary.

## Log

- 2026-11-09 created: mcp background service
- 2026-11-09 set source User 2026-11-09: install MCP and run it as a background process (launchd on macOS, systemd on Linux)
- 2026-11-09 set depends 0024-mcp-server-bootstrap
- 2026-11-09 scope add crates/mcp — service install/uninstall/status subcommands and setup docs
- 2026-11-09 scope add docs/mcp.md — service install/uninstall/status subcommands and setup docs
- 2026-11-09 scope add README.md — service install/uninstall/status subcommands and setup docs
- 2026-11-09 set depends 0033-remove-cli-stats
- 2026-11-09 scope rm crates/mcp — service setup moves out of the binary into an install script
- 2026-11-09 scope add scripts/install-mcp.sh — cargo-user install script writing the launchd/systemd unit
- 2026-11-10 set depends 0039-service-protocol-research
