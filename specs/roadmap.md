# Roadmap

Committed future direction, in rough priority order. The task pipeline ("Dark Factory", design in `specs/factory.md`) is implemented through `task done`, `check`, the quality gate, and `fmt` — see CHANGELOG.md 2026-10-03 to 2026-10-05.

## Next — distribution, then parallel work

0.4.0 shipped (trust + papercuts: approve gate, explicit-only tasks, grades, skill-stale, config reference — CHANGELOG 2026-10-25). Next up, install without a Rust toolchain, then the parallel-tasks design.

- **Nix flake** (task 0011): `flake.nix` + lock at the repo root; `nix run github:oiwn/specdev`.
- **Homebrew tap** (task 0012): release workflow builds and attaches per-target tarballs + checksums; formula drafted here for the user's `oiwn/homebrew-tap` repo; `brew install oiwn/tap/specdev`. Consumes the "Release binaries" idea.
- **Parallel-tasks design** (#21 item 5): a design task in `ctx.md` extending `factory.md` — entity/component registry (`[entity.cli]`, future `[entity.server]`), non-overlapping in-progress tasks, `plan`/graph waves for an external orchestrator. Entity shape (first-class scope unit vs path alias) decided inside the design.
- **Local decision model** (#24): runtime proven by 0013/0017/0018; Candle/TinyJev live in the separate service binary, called by the CLI. Application research 0026 must justify ranking (0015) and complexity hints (0016) before their plans are rewritten for the new boundary.
- **Rust code stats** (#25): engine delivered in 0014; application research 0027 evaluates actual review/refactoring and symbol-index value, including what the service should index and useful inputs for 0016.

## Small CLI and local service

Agreed 2026-11-04, revised 2026-11-10; contract: `specs/binaries.md`. CLI and service are separate binaries with independent build/install/release workflows. Markdown remains authoritative. Agents call the `specdev` CLI; the CLI calls a local service for heavy work (code stats with a SurrealDB cache, AST, name-based call graph, TinyJev) and sends the project root with each request. MCP is no longer the main interface. Initial measurements remain in research 0022.

- Done: 0023 slim CLI/workspace, 0024 MCP bootstrap with persistent inference, 0035 project identity.
- Now: 0039 picks the CLI-to-service protocol and lifecycle; 0027 runs on today's `specdev stats` and decides what the service indexes first.
- Release 0.5: 0038 feedback skill → 0034 publish workflow → 0032 release.
- After 0039: transport implementation (drafted by 0039) → 0040 remove MCP and rename the binary. Storage 0028 (SurrealDB) → code index 0029 → spec index 0037 and memory 0030. Background service 0036 (required) once 0039 fixes the socket and lifecycle. All of these are reached through CLI commands, not MCP tools.
- Parked in `tmp/tasks/`: 0033 (removing CLI `stats`), since `stats` stays as a service client.
- Later: 0026 TinyJev applications; 0011/0012 Nix and Homebrew.

## Later

- **Parallel tasks** (#21 item 5): multiple in-progress tasks with non-overlapping scopes, `specdev plan` computing waves for an external orchestrator (see "Future: parallel execution" in `factory.md`). Design is queued in Next; implementation follows it.
- **Entity registry**: `[entity.<name>]` components (cli today, server someday) as scope units and per-entity defaults — shaped by the parallel-tasks design above.
- **Tap bump automation**: the release workflow updates `oiwn/homebrew-tap` after publishing, once the tap exists and the manual bump has proven the formula.
- **Task sizing overrides** (#18, #21 item 8): per-task limit overrides or a `kind: design` task shape, so large working-manual tasks comply without weakening global defaults.
- **Done-task scope attribution** (#20 item 1): files of a `done` task become out-of-scope errors before the tree is committed; track a pending-commit scope or warn for unclaimed changes.
- **Spec hygiene suite** (#21 items 1–4): `spec rm`, internal link checker, `specdev audit`, spec frontmatter schema validation.
- **`--format json|toon` for `init` and `skill`** (then remove `output::require_text`), run as real tasks through the pipeline.
- **Examples expansion**: a full task lifecycle plus more routing examples in `references/examples.md`, drawn from real projects.
- **Log line numbers**: `log-*` diagnostics point at the offending `## Log` line (`LogEntry` keeps its source line).
- **Replay checks `source`/`depends`**: compare them with the logged `set` values.
- **Replay-side draft-approval gate**: once no pre-0.4.0 logs remain, have `replay` enforce `draft approved` for draft → ready too, not just `advance`.
- **Scan improvements**: surface ctx checkbox progress inside `scan` too, and group `^^^` remarks by file with a one-line health summary.
- **Freshness thresholds**: warn when `ctx.md` hasn't been touched in N days while a task is marked in-progress (possible stale task).
- **Tune `[quality]` defaults** from what real tasks hit.
