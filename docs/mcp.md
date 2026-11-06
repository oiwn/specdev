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

The endpoint is `http://127.0.0.1:3847/mcp`. It binds only to loopback and requires no token. The server supports MCP protocol `2026-07-28`; older protocol revisions are unsupported.

The repository's [.mcp.json](../.mcp.json) contains this client configuration:

```json
{
  "mcpServers": {
    "specdev": {
      "type": "http",
      "url": "http://127.0.0.1:3847/mcp",
      "protocolVersion": "2026-07-28"
    }
  }
}
```

Client configuration formats vary. Configure your client's HTTP transport with this endpoint and protocol; select the protocol explicitly where the client otherwise defaults to an older revision.

## Tools and readiness

- `server_status()` reports version, protocol, model state, device, load count, active/waiting work, errors, and load/queue/inference timings. It stays responsive during loading and inference.
- `decide(state, questions)` returns probabilities, top answers, confidence, and scores for boolean, choice, or score questions. Results are advisory; they do not authorize actions or modify task state.

Weights load on the first decision call by default. Initial `model: "absent"` means the model is unloaded; it does not establish that files are missing. A successful call changes it to `ready` and increments `model_loads`. A failed load reports its error; run `prepare` if cached assets are missing.

## Settings

- `SPECDEV_MCP_PORT`: loopback port, default `3847`.
- `SPECDEV_MCP_DEVICE`: `cpu` (default) or `metal`; Metal requires the build feature above.
- `SPECDEV_MCP_PRELOAD`: `1` to load cached weights at startup; default `0`.
- `SPECDEV_MCP_QUEUE_CAPACITY`: waiting-request limit, default `8`.
- `SPECDEV_MCP_TIMEOUT_SECONDS`: request deadline, default `30`.
- `HF_HOME`: model cache root.

One worker handles inference. Queue overflow is retryable; expired or cancelled queued work is skipped. Running device operations finish normally and can delay shutdown.

The binary also provides `specdev-mcp decide` for one-shot JSON input on stdin. It loads cached weights for each invocation; use the MCP service to reuse the loaded model. `SPECDEV_DECIDE_FORMAT` selects `json` (default), `text`, or `toon` for one-shot output.
