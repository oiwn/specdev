---
id: 0035-mcp-project-identity
status: done
scope: [crates/mcp, Cargo.lock, docs/mcp.md, crates/cli, docs/commands.md, skills/SKILL.md, .mcp.json]
created: 2026-11-09
source: User 2026-11-09: fully automatic project identity for MCP tool calls; no path argument per call; trusted folders like Codex
depends: [0024-mcp-server-bootstrap]
---
# Task: mcp project identity

## Plan

- [x] Server: read the `X-Specdev-Root` header (`Extension<http::request::Parts>`) and validate it strictly, with no path rewriting and no git commands. The project is the longest trusted root equal to or containing the header path, and that root must still hold `.git` (directory or worktree file); id = hash of the root path, name = its last component. Log header, matched root, and id per call at info.
- [x] Header examples, with `/Users/alexch/code/specdev` trusted:
  - `/Users/alexch/code/specdev` → project specdev; `/Users/alexch/code/specdev/crates/mcp` (agent started in a subfolder) → project specdev.
  - `${PWD}`, `{env:PWD}`, `$PWD`, or empty → error "header not expanded" plus that client's config snippet; header missing → the same snippet.
  - `specdev`, `./specdev`, `~/code/specdev` → error "must be an absolute path"; `/Users/alexch/code/../code/specdev` → error "`.`/`..` not allowed".
  - `/Users/alexch/code/other` → error "not trusted: run `specdev init` in /Users/alexch/code/other"; a trusted root whose `.git` is gone → error "not a git project".
  - A symlinked path (`/tmp/x` vs `/private/tmp/x`) doesn't match; the error shows the received path and the trusted roots.
- [x] Trust file `~/.specdev/trusted.toml` (`SPECDEV_HOME` override): `[[root]]` entries with `path` and `added`; a documented contract that `specdev init` writes and MCP only reads, each parsing it with its own `toml`, no shared crate. MCP never creates `~/.specdev`; a missing folder or file means nothing is trusted.
- [x] `specdev init` (stays idempotent) trusts the directory it runs in, which must be a git root (contains `.git`); otherwise it skips trust with "not a git project root" and still scaffolds. If that directory isn't in `trusted.toml`, ask `Trust <root> for specdev-mcp? [y/N]` whether or not `~/.specdev` exists; y creates `~/.specdev/` (mode 0700) if missing and appends the root, n writes nothing. `-y/--yes` trusts without asking; no TTY and no `-y` → one-line hint, never hang; already trusted → no prompt. The skill tells agents never to pass `-y` unless the user says so.
- [x] Docs: one config snippet per client (Claude Code, Codex, opencode, Pi, Crush) in `docs/mcp.md`; `init -y` and the trust prompt in `docs/commands.md`; contract in `specs/binaries.md`.
- [x] Tests: every header example above, missing trust folder/file, trust-file round trip, `init` with y / n / `-y` / no TTY / already trusted / not a git root / existing `~/.specdev`, HTTP test for resolved, missing-header, and untrusted cases. Then live-check the header in each client and Inspector; record versions and modern-protocol support in Findings.

## Acceptance

- [x] `cargo fmt --all -- --check`
- [x] `cargo test --workspace --all-features`
- [x] `cargo clippy --workspace --all-targets --all-features -- -D warnings`
- [x] `specdev check`

## Manual checks

- [x] Operator opens two projects in a real client with the one global config entry; each tool call resolves the right project with no path typed, and `specdev init` asked for trust once per project. — user: "Ok flawless, it works!" and "ok it works close the task as approved"

## Findings

Header expansion, per docs (snippets in `docs/mcp.md`); each client fills it at start from its own `PWD`:

- Claude Code 2.1.311 `${PWD}` (old issue #6204: expanded headers not sent; verify). Codex 0.167.0 `env_http_headers`; modern protocol reportedly opt-in since 0.147. opencode `{env:PWD}` only. Pi 1.4.0 via `pi-mcp-adapter` 7.0.0 `${PWD}`, needs `protocolVersion: "modern"`. Crush `$PWD`.
- Risk: server is 2026-07-28 only; opencode and Crush modern support unknown until live-checked.
- Verified live 2026-11-10: Claude Code 2.1.311 via a user-scope entry (operator: "ok it works"); it negotiates 2026-07-28 automatically, and a declined project `.mcp.json` entry outranks the user one until removed from `disabledMcpjsonServers`. opencode 2.2.6 needs `"protocol": "2026-07-28"` (default `legacy`); not yet verified. Inspector 2.13.0 (CLI, modern, `--header`), 2026-11-10: `<repo>/crates/mcp` resolved to project specdev (id `0112b05bb7f02bc9`); no header gave the missing-header error; both logged.

Implementation: `server_status` reports `project` or `project_error` (the setup check). The trust file is reread per call; no restart after `init`. `init` prefers `$PWD` over `getcwd` when both name one directory (symlinked spellings). Id = FNV-1a 64 of the root. New MCP deps: `toml` (already in the workspace) and dev `tempfile`.

Sources: [opencode MCP docs](https://opencode.ai/docs/mcp-servers), [Crush MCP config](https://next-docs.charm.land/crush/configuration/mcps.html), local `pi-mcp-adapter/docs/servers.md`, [Claude Code issue 6204](https://github.com/anthropics/claude-code/issues/6204), [MCP versioning](https://modelcontextprotocol.io/specification/2026-07-28/basic/versioning).

## Context

Operator decisions 2026-11-09/10: protocol 2026-07-28 only; no path per call, no extra CLI; one global client entry with an `X-Specdev-Root: ${PWD}` header; `specdev init` records trust in `~/.specdev/`; a project is a git root; strict validation, no canonicalization; MCP never writes.

Rejected: stateful sessions (legacy protocol only), roots (deprecated by SEP-2577), path tool arguments (model-controlled), a `specdev-mcp trust` command, a probe tool. Elicitation for untrusted roots stays a later option.

The server can't prove where a client runs; it limits what it reads. The header comes from harness config, not the model, so prompt injection can't redirect it; the trust file lives outside any repository, so a clone can't trust itself.

## Review

Diff matches the plan and scope: `crates/cli/src/trust.rs` + `init -y`, `crates/mcp/src/project.rs` + `server_status` project fields, docs, skill rule, `.mcp.json` header. No MCP writes; strict validation with no path rewriting. Open: opencode not yet live-checked.

## Summary

Resolve the project for every MCP call from a client-config `X-Specdev-Root` header, serving only roots trusted through `specdev init`.

## Log

- 2026-11-09 created: mcp project identity
- 2026-11-09 set source User 2026-11-09: fully automatic project identity for MCP tool calls; no path argument per call; trusted folders like Codex
- 2026-11-09 set depends 0024-mcp-server-bootstrap
- 2026-11-09 scope add crates/mcp — roots/elicitation identity prototype, trust file, documented contract
- 2026-11-09 scope add Cargo.lock — roots/elicitation identity prototype, trust file, documented contract
- 2026-11-09 scope add docs/mcp.md — roots/elicitation identity prototype, trust file, documented contract
- 2026-11-10 scope add crates/cli — init trust prompt and -y, docs, agent rule on -y
- 2026-11-10 scope add docs/commands.md — init trust prompt and -y, docs, agent rule on -y
- 2026-11-10 scope add skills/SKILL.md — init trust prompt and -y, docs, agent rule on -y
- 2026-11-10 draft approved: yes approve and let's go
- 2026-11-10 advance draft → ready
- 2026-11-10 scope approved: crates/mcp, Cargo.lock, docs/mcp.md, crates/cli, docs/commands.md, skills/SKILL.md
- 2026-11-10 advance ready → in-progress/implement
- 2026-11-10 baseline: .github/workflows/pages.yml@1a8d7037a54f, .gitignore@81494991851e, README.md@b0551fcd6a51, docs/getting-started.md@aedf02bab9c5, justfile@4e4af86f3fd6, references/examples.md@9f1cc7923dd2, website/README.md@cb9a39cb9dc0, website/sass/site.scss@e33ccdb92e06, website/scripts/build.sh@c07056d3377d, website/scripts/check.rb@090177cfa414, website/scripts/content.sh@6ad7faf97b01, website/static/favicon.svg@557329451999, website/templates/404.html@65589edfd686, website/templates/base.html@141ca03d81cc, website/templates/index.html@3cda0f50014e, website/templates/page.html@ebb960c44a19, website/templates/section.html@e89599b92821, website/zola.toml@0740b41cd86f
- 2026-11-10 scope add .mcp.json — repository client config gains the X-Specdev-Root header
- 2026-11-10 advance in-progress/implement → in-progress/verify
- 2026-11-10 advance in-progress/verify → in-progress/review
- 2026-11-10 advance in-progress/review → approval
- 2026-11-10 approved: ok it works close the task as approved
- 2026-11-10 advance approval → done
