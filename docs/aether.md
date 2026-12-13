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
4. **Bounded idempotency**: `ACTION_REQUEST` carries an `idempotency_key`; retries within the bounded 512-entry FIFO `IdempotencyJournal` require an identical request apart from its action ID. See [retry behavior and memory limits](protocol.md#retrying-an-action).
5. **Mac desktop operators** can inspect up to 32 visible application windows and 96 controls from the focused window. The agent reads accessibility roles and labels without requesting field values. Window titles and labels can contain sensitive information. Screen Recording and Accessibility permissions are required. Headless and view-only Mac sessions do not expose this inventory.
6. **Processes** refreshes every five seconds while the authorized Mac or Linux desktop operator is viewing Aether. The default **Agentic** filter shows Desqlo Agent, known AI tools and children of those tools. It uses executable names and parent IDs, so generic launchers can be missed. Choose **All processes** to inspect the full sample. Search by name or PID and sort by CPU, memory, name or PID. The agent returns up to 2,048 entries with process and parent IDs, status, CPU usage, resident memory and elapsed time. It does not request command arguments or environment variables. A process may start and exit between samples. Elapsed time does not indicate percent complete. Active Tasks shows Desqlo session tasks and their budgets separately.
7. **Host activity** shows the last 100 events in this session, including Configure scans, inventory changes, plan review, installation steps, results and Codex terminal events. Switching tabs keeps activity visible. Disconnecting clears this log.
8. **Start task** opens a review for the selected host. A pinned, timed operator needs a host project in `DESQLO_AGENT_WORKSPACE` and a directory containing the trusted Codex executable in `DESQLO_AGENT_BIN_DIR`. **Start Codex task** launches an interactive Codex terminal in **Agents**. Review approvals in **Agents**. **Aether → Codex task** mirrors the live terminal and up to 160 recent scrollback rows. Closing the terminal ends the interactive session and leaves the last output visible until another launch or disconnect. A live terminal can be idle or waiting for approval. This route uses operator terminal access and does not issue an Aether execution lease or enforce MCP budgets.
7. **Degraded mode** applies when a desktop observation is unavailable. In trusted-operator mode, shell and file tools can still work independently.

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
# Set this from an independently verified device fingerprint.
export DESQLO_EXPECTED_FINGERPRINT="<complete colon-separated SHA-256 fingerprint>"
aether-mcp
```

### Local fleet policy

See [fleet monitoring and rollout review](command-center.md#agent-workflow-and-rollout-review) for the read-only `fleet_alerts` and `rollout_gate` tools.

Connections require an operator-configured fingerprint or a fleet file. Without either, only discovery is available before a connection. The tool argument `expected_fingerprint` can add a check but cannot establish trust or override configuration. Use HTTPS outside loopback. The MCP HTTP client refuses redirects.

For multiple hosts, omit `DESQLO_EXPECTED_FINGERPRINT` and set `DESQLO_FLEET_POLICY` or pass `--fleet-policy` with an absolute path to a local JSON file. Keep the file outside the agent's editable workspace and restrict writes to the operator. Replace both illustrative values below using enrollment records verified independently of the relay.

```json
[
  {
    "device_id": "11111111-1111-4111-8111-111111111111",
    "fingerprint": "00:01:02:03:04:05:06:07:08:09:0a:0b:0c:0d:0e:0f:10:11:12:13:14:15:16:17:18:19:1a:1b:1c:1d:1e:1f",
    "access": "observer"
  }
]
```

Each device needs a unique UUID and key. The default access is `observer`. Explicit `trusted-operator` permits operator tools only when the destination also allows them. Single-pin mode follows the destination profile. MCP filters the device list using fingerprints recomputed from public keys and verifies the signed handshake. A denied policy check preserves the current connection. Stop the MCP process and restart with an updated file to revoke or rotate a pin.

These restrictions apply to this MCP process. Anyone with owner credentials or control of the process environment could use a different client. Keep destination-side restrictions enabled. Inject the password through your local secret manager and avoid committing MCP credentials.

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

## Adaptive screen pacing

The agent checks each viewer’s outstanding screen data before capturing the next desktop frame. The same policy applies to baseline tiles and negotiated visual cache batches. Waiting before capture preserves the ordering of dependent deltas. The viewer continues to acknowledge completed frames over the existing encrypted channel.

- Start at 512 KiB and allow at most three outstanding frames. Count encoded tile packets including metadata, excluding transport, encryption, frame-end markers and out-of-band repair traffic. This is a soft threshold. A single admitted frame can cross it.
- Measure from the first packet entering the send path to acknowledgement at the agent. This includes queueing, delivery and rendering. At 180 ms or more, halve the budget down to 128 KiB. Four consecutive acknowledgements at 90 ms or less add 64 KiB up to 2 MiB.
- Only an outstanding frame ID can release that frame and its predecessors. Expire individual entries three seconds after enqueue completes and return to the minimum budget. Stopping or selecting a display starts a fresh window.
- When a browser hides the page, the active Desktop panel releases held input and requests a stream stop. On return it reselects the monitor for a fresh baseline. In-flight data can still arrive. This is a bandwidth optimization and does not revoke the session.

### Reproduce the queue simulation

```sh
cargo test --locked -p desqlo-agent --lib --no-default-features compare_fixed_and_adaptive_queue_delay -- --nocapture
```

A ten-second deterministic simulation offers one 192 KiB frame every 16 ms to an 8 Mbit/s serial link with 40 ms of return delay.

| Policy | Median enqueue to acknowledgement | Frames acknowledged |
| --- | ---: | ---: |
| Three-frame limit alone | 584 ms | 50 |
| Adaptive byte budget plus three-frame limit | 237 ms | 42 |

The adaptive policy traded throughput for fresher frames. The 4 KiB control case produced identical counts and median times. These simulated values exclude codec costs, encryption overhead, packet loss and network jitter. A high-latency link with spare capacity may also trigger a smaller window. Measure the actual deployment before making latency or throughput guarantees.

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
