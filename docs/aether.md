# Desqlo Aether

Desqlo Aether extends the self-hosted Desqlo gateway and agent so both humans and autonomous AI agents can observe and control enrolled computers over the same end-to-end encrypted (`X25519 + Ed25519 + HKDF-SHA256 + AES-256-GCM`) tunnel.

- **Gateway (`desqlo-server`) remains blind**: semantic queries, control leases, action requests, terminal I/O, and file transfers travel inside encrypted envelopes alongside desktop pixels.
- **No external dependencies**: `aether-mcp` connects directly to your self-hosted Desqlo server over HTTP + WebSocket and speaks MCP JSON-RPC 2.0 on `stdio`.

![Desqlo & Aether Architecture](images/architecture.svg)

## Workspace Crates

| Crate | Purpose |
|---|---|
| `crates/aether-state` | Pure, no-I/O deterministic state engine: `EnvironmentGraph`, `StateRevision`, `Provenance` firewall, `ControlLease`, `Precondition` checks, `IdempotencyJournal`, bounded `TaskStore`, and `ExecutionPolicy`. |
| `crates/aether-mcp` | MCP `stdio` server exposing enrolled Desqlo devices to Claude Code, OpenCode, Codex, and Antigravity CLI. |
| `crates/aether-visual` | Content-addressed `64×64` tile cache, binary op wire codec (`VisualEncoder` / `ClientFramebuffer`), `EncoderMode::AetherFovea` (multi-region verified `CopyRect`, foveated focus sorting, hybrid motion JPEG + settled lossless WebP refinement), and selective tile repair. |
| `crates/aether-bench` | Deterministic synthetic `1920×1080` ablation harness comparing baseline dirty tiles, `+cache`, `+cache+motion`, `AetherFovea`, and packet-loss repair. |

## Wire Channels (`docs/protocol.md`)

- **Channels `1..=5`**: `Control`, `Desktop`, `Input`, `Shell`, `Files` (unchanged Desqlo human viewer channels).
- **Channel `6` (`Channel::Semantic`)**: versioned environment snapshots, bounded AT-SPI accessibility queries (`MAX_QUERY_NODES = 256`), live `SEMANTIC_SUBSCRIBE` / `SEMANTIC_DELTA` / `SEMANTIC_EVENT`, and provenance metadata (`HostNative`, `Accessibility`, `Terminal`, `Degraded`, etc.).
- **Channel `7` (`Channel::Action`)**: time-bounded `ControlLease` negotiation, `HUMAN_TAKEOVER`, `ACTION_REQUEST` / `ACTION_RESULT`, `TASK_UPDATE`, and `APPROVAL_REQUEST` / `APPROVAL_DECISION`.

## Safety & Collaboration Model

Read [Aether Guard](aether-guard.md) before upgrading. Observer is the default. The following controls operate within one session. Raw operator channels bypass task budgets and leases.

1. **Human precedence (`HUMAN_TAKEOVER`)**: any direct human keyboard/mouse activity on `Channel::Input` or an explicit takeover frame immediately revokes an `AgentOnly` lease, sends `ReleaseAll`, and rejects subsequent agent desktop actions with `LeaseDenied`.
2. **Execution Governance (`ExecutionPolicy`)**: evaluates every `ActionRequest` before budget/execution—enforcing operation-specific capabilities, `blocked_command_prefixes`, and automatic `RequireApproval` gates for destructive operations.
3. **Precondition gating**: interactive actions require `expected_revision`. Optional focus and element checks reduce stale input risk. Observation and OS input are separate operations.
4. **Bounded idempotency**: `ACTION_REQUEST` carries an `idempotency_key`; retries within the bounded 512-entry FIFO `IdempotencyJournal` replay the prior `ActionResult` without re-executing side effects.
5. **Degraded mode**: on headless Linux (`--no-default-features`), Raspberry Pi CLI nodes, or macOS (where AT-SPI is absent), `SemanticObserver` returns `Provenance::Degraded` within 350 ms and in trusted-operator mode `terminal_execute`, `list_files`, `read_file`, and `write_file` keep working normally.

## Using `aether-mcp` with AI Agents

Build or install `aether-mcp` from a release tarball / `.deb` / Cargo:

```bash
cargo build --release -p aether-mcp
# binary at target/release/aether-mcp
```

Set credentials via flags or environment variables:

```bash
export DESQLO_SERVER_URL="https://dv.adarsh.one"   # or http://127.0.0.1:8090
export DESQLO_USERNAME="admin"
export DESQLO_PASSWORD="your-owner-password"
# Optional strict device key pinning:
# export DESQLO_EXPECTED_FINGERPRINT="41:4c:12:..."
aether-mcp
```

Example MCP client configuration (`mcp_config.json` / `.mcp.json`):

```json
{
  "mcpServers": {
    "desqlo-aether": {
      "command": "/usr/bin/aether-mcp",
      "env": {
        "DESQLO_SERVER_URL": "https://dv.adarsh.one",
        "DESQLO_USERNAME": "admin",
        "DESQLO_PASSWORD": "<owner-password>"
      }
    }
  }
}
```

### Available MCP Tools

| Tool | Purpose |
|---|---|
| `list_devices` | List enrolled machines, online status, monitors, capabilities, and Ed25519 fingerprints. |
| `connect_device` | Pin fingerprint and perform X25519 + Ed25519 E2EE handshake with an online device. |
| `get_environment` | Retrieve current `StateRevision`, `active_app`, `focused_window_id`, windows, and provenance. |
| `query_accessibility` | Filter semantic nodes by `window_id`, `role`, or `name_contains` (max 256 nodes). |
| `observe_region` | Capture a bounded lossless WebP screenshot crop around `{x, y, width, height}` without streaming the full screen. |
| `acquire_lease` / `release_lease` | Manage agent desktop input lease (`agent_only`, `human_observing_agent`, `collaborative`). |
| `execute_action` | Run leased, precondition-checked `observe_snapshot`, `click_rect_center`, `type_text`, or `terminal_command`. |
| `focus_window` / `click_element` | Focus a window or activate an accessibility node directly by `node_id` (`InvokeSemanticElement`) using host-resolved bounds. |
| `create_task` / `update_task` / `get_task_status` | Create, start, complete or cancel a session-local bounded task (`TaskBudget` limits on actions, observations, timeout, and optional approval gate) and query its lifecycle state (`Queued`, `Running`, `WaitingApproval`, `Completed`, `Failed`, etc.). |
| `list_approvals` | Inspect pending requests. MCP cannot issue approval decisions through its tool interface. |
| `subscribe_events` / `poll_events` | Subscribe to live `SEMANTIC_DELTA` / `SEMANTIC_EVENT` changes and drain buffered events non-blockingly. |
| `terminal_execute` | Execute a command inside an interactive remote PTY shell and return captured output. |
| `list_files` / `read_file` / `write_file` | Browse directories and read/write file chunks with the agent OS user's permissions. |
| `close_session` | Cleanly tear down the active E2EE device session. |

## Visual Cache, Motion & Aether-Fovea Benchmark (`aether-bench`)

Reproduce the `1920×1080` 60-frame ablation benchmark (comparing baseline dirty tiles vs tile cache vs single `CopyRect` motion vs **`AetherFovea`** multi-`CopyRect` + hybrid JPEG/WebP + settled lossless refinement):

```bash
cargo run -p aether-bench --release -- \
  --width 1920 --height 1080 --frames 60 --cache-entries 2048 --cache-mib 32 \
  --loss-permille 50 --fovea --timing \
  --json-out research/results/sprint2-ablation.json \
  --md-out research/results/sprint2-ablation.md
```

Latest generated results live in [`research/results/sprint2-ablation.md`](../research/results/sprint2-ablation.md) (reducing overall steady-state bytes across all 5 workloads to **14.7%** — and cutting `rich_media_motion` from `7733.8 KiB` baseline / `4305.6 KiB` single-motion down to **`1320.6 KiB` (`17.1%`)** before settling 100% bit-exact).

![Aether Bandwidth Ablation](images/aether-ablation.svg)

## Browser Supervision Panel (`🤖 Aether` Tab)

Human operators can inspect live `StateRevision`, `Provenance`, active windows, AT-SPI nodes, pending `ApprovalRequest` items (**✅ Approve / ❌ Deny**), and recent agent `AuditRecord` entries directly inside the browser workspace (subscribed live via `SEMANTIC_SUBSCRIBE`), or click **✋ Take Over Control** to emit `HUMAN_TAKEOVER` on `Channel::Action`:

![Desqlo Aether Supervision Panel](images/ui-aether.png)
