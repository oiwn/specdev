# Local MCP server

`specdev-mcp` is optional and independent of the CLI. It serves local decision-model inference over HTTP, sharing one loaded model across clients. Current tools are `server_status` and `decide`; project storage and memory are not implemented yet.

## Install and start

From a repository checkout, install the CPU build:

```sh
cargo install --path crates/mcp
specdev-mcp prepare
specdev-mcp serve
```

`prepare` explicitly downloads the model assets into the Hugging Face cache. Set `HF_HOME` to choose another cache root. Starting the service and calling tools never download weights.

For Metal on macOS, install with the feature and select the device at startup:

```sh
cargo install --path crates/mcp --features decide-metal
specdev-mcp prepare
env SPECDEV_MCP_DEVICE=metal specdev-mcp serve
```

These commands work in fish and POSIX shells. CPU is the default. Run in the foreground and stop with Ctrl-C; SIGTERM also shuts the service down gracefully. Reinstalling the binary does not delete cached model assets.

## Connect a client

The endpoint is `http://127.0.0.1:3847/mcp`. It binds only to loopback and requires no token. The server prefers MCP protocol `2026-07-28` and also accepts the legacy revisions `2025-03-26` to `2025-11-25`, so clients connect without a protocol setting. Every request is served statelessly in both eras; `server_status` reports the revision a request used.

The repository's [.mcp.json](../.mcp.json) contains this client configuration:

```json
{
  "mcpServers": {
    "specdev": {
      "type": "http",
      "url": "http://127.0.0.1:3847/mcp",
      "protocolVersion": "2026-07-28",
      "headers": { "X-Specdev-Root": "${PWD}" }
    }
  }
}
```

Client configuration formats vary. Configure your client's HTTP transport with this endpoint; pinning `2026-07-28` is optional.

## Project identity

The server learns the project from the `X-Specdev-Root` header. Its value is the directory the agent was started in, filled in by the client from `PWD` when it starts; you write the placeholder, never a path. Add it once to the global entry and it works for every project. Header syntax per client:

- Claude Code: `claude mcp add --scope user --transport http specdev http://127.0.0.1:3847/mcp --header 'X-Specdev-Root: ${PWD}'` (single quotes keep `${PWD}` literal). A project `.mcp.json` entry with the same name outranks the user entry; if it was declined at the approval prompt, remove `specdev` from `disabledMcpjsonServers` in `.claude/settings.local.json`.
- Codex (`~/.codex/config.toml`, under `[mcp_servers.specdev]`): `env_http_headers = { "X-Specdev-Root" = "PWD" }`
- opencode (`~/.config/opencode/opencode.jsonc`, under `"mcp"`): `"type": "remote"` and `"headers": { "X-Specdev-Root": "{env:PWD}" }`; add `"protocol": "2026-07-28"` to use the modern revision (default `legacy` also works)
- Pi with `pi-mcp-adapter`: `"headers": { "X-Specdev-Root": "${PWD}" }`; `"protocolVersion": "modern"` is optional
- Crush: `"headers": { "X-Specdev-Root": "$PWD" }`

The server serves only projects trusted with `specdev init`, which asks once per project and records the root in `~/.specdev/trusted.toml` (`SPECDEV_HOME` moves `~/.specdev`); `specdev init -y` trusts without asking. A project is a git root (it contains `.git`); a header naming a folder inside a trusted root resolves to that root.

The header is checked strictly and never rewritten: it must be an absolute path without `.` or `..` parts. A missing or unexpanded header (`${PWD}` arriving literally), a relative path, or an untrusted folder is an error naming the fix. A path spelled through a symlink (`/tmp/x` for `/private/tmp/x`) must match the spelling `init` recorded. `server_status` reports the resolved `project` (id, name, root) or `project_error`, so it doubles as a setup check. The server only reads the trust file; it never creates `~/.specdev`.

## Tools and readiness

- `server_status()` reports version, protocol, model state, device, load count, active/waiting work, errors, load/queue/inference timings, and the resolved project or why there is none. It stays responsive during loading and inference.
- `decide(state, questions)` returns probabilities, top answers, confidence, and scores for boolean, choice, or score questions. Results are advisory; they do not authorize actions or modify task state.

`serve` loads cached weights at startup by default, in the background: the endpoint accepts requests right away, `server_status` reports `model: "loading"` until the load finishes, and decisions wait for it. With `SPECDEV_MCP_PRELOAD=0` weights load on the first decision call instead, and `model: "absent"` means unloaded, not that files are missing. A successful load sets `ready` and increments `model_loads`. A failed load reports its error and is retried on the next decision; run `prepare` if cached assets are missing.

## Settings

- `SPECDEV_MCP_PORT`: loopback port, default `3847`.
- `SPECDEV_MCP_DEVICE`: `cpu` (default) or `metal`; Metal requires the build feature above.
- `SPECDEV_MCP_PRELOAD`: `1` (default) loads cached weights at startup; `0` defers loading to the first decision call.
- `SPECDEV_MCP_QUEUE_CAPACITY`: waiting-request limit, default `8`.
- `SPECDEV_MCP_TIMEOUT_SECONDS`: request deadline, default `30`.
- `SPECDEV_MCP_LOG`: stderr log filter, default `info,rmcp=warn`. Takes a level (`debug`) or a `target=level` list (`info,rmcp=debug`); `debug` adds rmcp's protocol detail, which helps when a client fails to connect. `RUST_LOG` is ignored.
- `HF_HOME`: model cache root.

At `info`, the log shows startup settings, model load start, finish, and failure, and one line per tool call with its outcome; `decide` lines add the question count and queue/inference times. Request content (state, questions) is never logged.

One worker handles inference. Queue overflow is retryable; expired or cancelled queued work is skipped. Running device operations finish normally and can delay shutdown.

The binary also provides `specdev-mcp decide` for one-shot JSON input on stdin. It loads cached weights for each invocation; use the MCP service to reuse the loaded model. `SPECDEV_DECIDE_FORMAT` selects `json` (default), `text`, or `toon` for one-shot output.
