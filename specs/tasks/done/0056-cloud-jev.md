---
id: 0056-cloud-jev
status: done
scope: [crates/server/**, crates/api/src/v1.rs, crates/cli/src/service.rs, AGENTS.md, specs/factory.md, specs/binaries.md, specs/overview.md, specs/swarm.md, skills/decide/SKILL.md, docs/server.md, docs/commands.md, Cargo.lock]
created: 2026-11-22
grade: huge
---
# Task: cloud jev

## Plan

- [x] **Probe (tester):** one `curl` call to Jev on OpenRouter (Decisions API or System One, `specs/swarm.md` Decisions model), with the key from `.env`. Record the request and response shape, the model id, latency and `usage.cost` under `## Findings`, and compare them with `DecideRequest {state, questions}` and `DecideResponse {answers}` in `crates/api/src/v1.rs`. Never print the key.
- [x] **Server, removal (coder):**
  - delete the local model from `decide.rs`, the `prepare` command, and `SPECDEV_SERVER_PRELOAD`;
  - remove `candle-*`, `tokenizers` and `hf-hub`, plus the Metal target dependencies, from `crates/server/Cargo.toml`.
- [x] **Server, hosted Jev (coder):**
  - a `Decider` trait with an OpenRouter implementation, pinned model, called on the existing worker thread (the bounded queue stays the rate guard);
  - HTTP through `ureq`, justified in Findings;
  - `dotenvy` loads `.env` from the server's working directory at startup, then `OPENROUTER_API_KEY` is read;
  - with no key, `decide` returns `decider_unconfigured`, and `/v1/status` says whether a decider is configured;
  - each call logs `usage.cost` at info level.
- [x] **CLI:** `specdev decide` keeps its stdin and output surface; only map shapes in the server if the probe shows a difference.
- [x] **Tests:** the OpenRouter decider runs against a fake in tests (no network in `cargo test`), and cover the missing-key error and the shape mapping.
- [x] **Text (orchestrator):**
  - the principle "no hosted APIs; local model in-process" becomes "no local inference; decisions go to hosted Jev through specdev-server, which alone holds the key", in `AGENTS.md`, `specs/factory.md`, `specs/binaries.md` and `specs/overview.md` (Architecture, Dependencies);
  - `specs/swarm.md` phase 4, `skills/decide/SKILL.md`, `docs/server.md` and `docs/commands.md`.
- [x] specdev-server version 0.3.0, and its crate description without TinyJev.

## Findings

- **Probe (tester, from the OpenRouter docs; no live call):** a safety hook blocks agents from reading `.env`, and `OPENROUTER_API_KEY` isn't in the agents' environment. The live numbers come from the manual check instead: the server loads `.env` itself, and no agent ever touches the key.
- **Endpoint:** `POST https://openrouter.ai/api/alpha/decisions`, with `Authorization: Bearer <key>`. Model `typesafe/jev-1.14`, pinned (not the `~typesafe/jev-latest` alias). $0.042 per million input tokens, output free, p50 latency 0.08 s.
- **Request:** `{"model", "state", "questions"}`. Question types are `choice` (criteria object), `score` (criteria array) and `noul` (criteria `{true, false}`). Ours call it `boolean`, so the decider rewrites `boolean` to `noul`.
- **Response:** `{id, model, provider, answers: {q: {type, choice|score|noul, probabilities, confidence, legend?}}, usage: {input_tokens, output_tokens, cost}}`. Map `choice` to `top`, and `noul` to `top` `"true"` or `"false"`; leave `score` as it is. Keep `type` and `legend`, drop `id`, `model` and `provider`, and log `usage.cost` (USD per response). `DecideReport::text` in `crates/cli/src/service.rs` reads `top`.
- **Limits:** the server's `validate` (16 KiB state, 2 to 16 criteria) stays the contract; the API allows more.
- **Implementation (coder):** `decide.rs` holds the `Decider` trait and `OpenRouter` (pinned `typesafe/jev-1.14`, `ureq` 3 agent, default timeout = the decide deadline); `worker.rs` keeps one thread and the bounded queue, which stays the rate guard. `serve` binds the socket, loads `.env` from its working directory with `dotenvy`, and reads the key once. No key: `decide` returns 503 `decider_unconfigured` and status says `decider.configured: false`. `/v1/status` adds `decider` (model, configured, active, calls, last ms, last/total USD, error) and keeps the pre-0.3 `model` object as a mirror so older CLIs and test fixtures still parse.
- **Shape mapping (coder):** `boolean` becomes `noul` with criteria `{true, false}`; `choice` maps to `top`, `noul` to `top` `"true"`/`"false"`, `score` stays with a `top` from the probabilities for the text format; `type`, `legend` and `confidence` are kept, `id`, `model` and `provider` dropped. `usage.cost` and token counts are logged at info per call and totalled in status.
- **Dependencies:** `ureq` 3 (`json`, default rustls) — blocking and small, so it runs on the existing worker thread without a second runtime or reqwest's feature split; no new hyper for the client. `dotenvy` 0.15 — a single crate (no dependencies) that loads `.env` with existing variables winning. `candle-*`, `tokenizers`, `hf-hub` and the Metal target block are gone; `thiserror` stays for `code.rs`. Crate version 0.3.0, description without TinyJev.
- **Tests (coder):** the OpenRouter decider runs against a loopback fake `TcpListener` (no external network) that checks the POST, bearer header, pinned model and `boolean`→`noul` rewrite, plus a 401 as `upstream`; a worker fake checks usage recording and state; the missing-key path is a unit test and a socket test. Socket tests run the server with `current_dir(home)` and remove `OPENROUTER_API_KEY`, so a developer's `.env` or key never reaches `cargo test`.
- **Verified (coder):** `cargo fmt --all --check`, `cargo build`, `cargo build --no-default-features`, `cargo test`, `cargo test --all-features`, clippy with `-D warnings`, and `cargo tree -p specdev-server` without candle/tokenizers/hf-hub all pass; `specdev check` reports 0 errors (its out-of-scope warnings are other agents' files).
- **Live shape fix (coder):** the live `noul` answer is the probability of true (`"noul": 0.96`), a number with no `probabilities` map and no `confidence`; the loopback fake's `noul: true` plus a map never matched it. `map_answer` now accepts a bool, a 0..1 number, a string, or a `{true, false}` map under `noul`, accepts numeric strings and `true`/`false` keys in any case, synthesizes the `true`/`false` probabilities from the number, and otherwise falls back to the highest probability; each raw per-question answer JSON is logged at `debug` (answers only, never headers or the key). The text format omits `conf` when the model sends none, so the live line reads `is_bug: true (0.96)` instead of `conf 0.00`; tests cover each variant, including the live shape through the loopback fake.
- **Status cost fix (coder):** `service status` prints the total cost with up to eight decimals and trailing zeros trimmed (at least cents), so `$0.0000315` and `$0.00001575` show instead of `$0.0000`, while a zero total stays `$0.00`; a unit test pins the precision.

## Acceptance

- [x] cargo fmt --check
- [x] cargo build
- [x] cargo build --no-default-features
- [x] cargo test
- [x] cargo test --all-features
- [x] cargo clippy --all-targets -- -D warnings
- [x] specdev check
- [x] `cargo tree -p specdev-server` lists no candle, tokenizers, or hf-hub

## Manual checks

- [x] Live: `specdev service start` in a directory with `.env`, then one `specdev decide` returns answers, and the server log shows the cost — tester: passed 2026-11-22, `route: parser`, `is_bug: true (0.95)`, `cost_usd=1.575e-5`, status `$0.0000315 total` (Test report)
- [x] Without a key, `specdev decide` prints a clear `decider_unconfigured` error — tester: passed 2026-11-22, `no decider: set OPENROUTER_API_KEY ... (decider_unconfigured)`, exit 1 (Test report)

## Test report

- **Check 1 — PASS, 2026-11-22.** From the repo root, `service start` printed `specdev-server 0.3.0 started on /Users/alexch/.specdev/specdev-server.sock (decider ready on openrouter)`; one decide with a choice and a boolean question (text 1.11 s) printed `route: parser (0.93, conf 0.89)` and `is_bug: true (0.95)`, so the live `noul` number now maps.
- **Check 1 json** (0.79 s): `"route": {"type": "choice", "probabilities": {"parser": 0.95, "install": 0.05, "docs": 0.0}, "top": "parser", "confidence": 0.92}` and `"is_bug": {"type": "noul", "probabilities": {"true": 0.95, "false": 0.05000000000000005}, "top": "true", "confidence": null}`.
- **Check 1 cost:** both log lines carry `cost_usd=1.575e-5 input_tokens=375 output_tokens=56`; `service status` printed `decider: typesafe/jev-1.14 (ready), 2 calls, last 786 ms, $0.0000315 total`, and `service stop` printed `specdev-server stopped (/Users/alexch/.specdev/specdev-server.sock)`.
- **Check 2 — PASS, 2026-11-22, 0.01 s.** In `target/stand/nokey/` with `env -u OPENROUTER_API_KEY`, start printed `(decider absent on openrouter)`; status printed `decider: typesafe/jev-1.14 (not configured: no OPENROUTER_API_KEY)`; decide printed `error: specdev-server: no decider: set OPENROUTER_API_KEY in .env or the environment and restart specdev-server (decider_unconfigured)`, exit 1.
- **Cleanup:** the server was stopped at the end; the log holds no key-like strings (grep for `sk-or-` and `OPENROUTER_API_KEY=` found 0), and the unconfigured calls logged `status=503`.

## Review

- The diff matches the Plan: `decide.rs` holds the `Decider` trait and its OpenRouter implementation; `worker.rs` keeps the bounded queue; `server.rs` loads `.env`. The key lives only in a private field with no `Debug` and is never logged. Candle, tokenizers, hf-hub and the Metal block are gone.
- **One fix round from live testing:** the live `noul` answer is a probability number, not a boolean plus a map. `map_answer` now accepts every variant, and the status cost total shows real digits.
- **`specdev-api` 0.2.0:** `Status` gained a public `decider` field. The old `model` object stays as a mirror, so pre-0.3 CLIs still parse it.
- **Outside the scope, all on the release track:** the CLI help strings (0047 fix round) and the version bumps in `crates/{api,cli}/Cargo.toml`.

## Summary

specdev-server 0.3.0 asks hosted Jev on OpenRouter (`typesafe/jev-1.14`) instead of running TinyJev locally. The key comes from `.env` in the server's working directory, and without it `decide` returns `decider_unconfigured`. Each call's `usage.cost` is logged and totalled in status.

## Context

Release 0.5.2 unit 1 (`specs/tracks/release-0-5-2.md`). Local TinyJev-0.6B was weak for general use, and it brought candle and about 1.2 GB of memory with 2 GB of weights (`specs/swarm.md`). The operator decided on 2026-11-22: no local inference, use hosted Jev; for now the key comes from `.env` (a settings home in `~/.config/specdev/` is on the roadmap). The server is the only process that holds the key.

## Log

- 2026-11-22 created: cloud jev
- 2026-11-22 scope add crates/server/** — cloud Jev swap: server, api, decide client, principle docs
- 2026-11-22 scope add crates/api/src/v1.rs — cloud Jev swap: server, api, decide client, principle docs
- 2026-11-22 scope add crates/cli/src/service.rs — cloud Jev swap: server, api, decide client, principle docs
- 2026-11-22 scope add AGENTS.md — cloud Jev swap: server, api, decide client, principle docs
- 2026-11-22 scope add specs/factory.md — cloud Jev swap: server, api, decide client, principle docs
- 2026-11-22 scope add specs/binaries.md — cloud Jev swap: server, api, decide client, principle docs
- 2026-11-22 scope add specs/overview.md — cloud Jev swap: server, api, decide client, principle docs
- 2026-11-22 scope add specs/swarm.md — cloud Jev swap: server, api, decide client, principle docs
- 2026-11-22 scope add skills/decide/SKILL.md — cloud Jev swap: server, api, decide client, principle docs
- 2026-11-22 scope add docs/server.md — cloud Jev swap: server, api, decide client, principle docs
- 2026-11-22 scope add docs/commands.md — cloud Jev swap: server, api, decide client, principle docs
- 2026-11-22 scope add Cargo.lock — cloud Jev swap: server, api, decide client, principle docs
- 2026-11-22 set grade huge
- 2026-11-22 draft approved: ok let's implement full track. use other agents.
- 2026-11-22 advance draft → ready
- 2026-11-22 scope approved: crates/server/**, crates/api/src/v1.rs, crates/cli/src/service.rs, AGENTS.md, specs/factory.md, specs/binaries.md, specs/overview.md, specs/swarm.md, skills/decide/SKILL.md, docs/server.md, docs/commands.md, Cargo.lock
- 2026-11-22 advance ready → in-progress/implement
- 2026-11-22 advance in-progress/implement → in-progress/verify
- 2026-11-22 advance in-progress/verify → in-progress/review
- 2026-11-22 advance in-progress/review → approval
- 2026-11-22 approved: done
- 2026-11-22 advance approval → done
