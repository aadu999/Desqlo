# Desqlo Wire Protocol (v1)

This document is the single source of truth shared by `desqlo-proto`, `desqlo-agent`,
`desqlo-server`, and the `web/` client.

## 1. Relay layer (WebSocket, server-visible)

Endpoints:

- Agent: `GET /ws/agent` (outbound from the agent).
- Viewer: `GET /ws/viewer/{device_id}` (requires the `desqlo_session` cookie; `401` without it,
  `403` when step-up is required, `503` when the agent is offline).

### Browser and session controls

Set `DESQLO_RP_ORIGIN` to the public HTTP(S) origin, including the port if nonstandard. The relay and API reject mismatched or duplicate Origin headers. Native clients can omit Origin and Fetch Metadata. They still need their normal credentials. Preserve these headers through reverse proxies.

Logout signals all viewer sockets sharing the deleted login session on this server. Active viewers also check SQLite every second for expiry or external deletion. Database validation has a one-second timeout. On invalidation the relay detaches the viewer, notifies the agent if a session was open and attempts WebSocket close code `1008` with reason `session ended`. The web app clears the workspace on this notice. If delivery fails, normal connection loss and authentication checks apply. Step-up remains an admission check. Disconnect cannot renew an already expired grant.

The viewer WebSocket accepts messages up to 1 MiB. The agent accepts decrypted viewer packets up to 512 KiB and queues at most 128 pending packets per session. Overload closes the session to preserve ordered input. The dispatcher stops accepting queued work on closure. File operations already executing in blocking workers and other completed effects cannot be rolled back. These limits do not cover all internal queues or decoder memory.

### Device access

`GET /api/devices` includes `quarantined` and `access_revision`. To change access, send `POST /api/devices/{id}/quarantine` with JSON fields `fingerprint` (full colon-separated SHA-256), `access_revision` (last observed integer), and `quarantined` (boolean). This uses the configured owner step-up policy. A successful change returns 204. A stale revision or a key mismatch returns 409. Refresh before retrying. The revision and block are shared by enrollments of that fingerprint. Viewer admission for a blocked key returns 403.

The host bounds the screen command queue to 64 and the PTY output queue to 64 events of at most 32 KiB of data each. Full queues apply backpressure. Session shutdown interrupts the dispatcher even when waiting to forward a command.

Two frame encodings are used on both sockets:

1. **JSON text frames** — `RelayWireMsg` serialized with `serde` (`{"type": "...", ...}`).
   Fixed-size byte arrays (`[u8; 32]`, `[u8; 16]`) and `Vec<u8>` are JSON arrays of numbers.
2. **Binary envelope frames** — used for every `RelayEnvelope` (the server always emits this form;
   it also accepts JSON `RelayEnvelope` text frames):

   ```text
   [0xE1][sid_len: u8][session_id: utf8 (sid_len bytes)][seq: u64 big-endian][ciphertext ...]
   ```

Relay messages relevant to the viewer:

| Direction        | Message                                                                                       |
|------------------|-----------------------------------------------------------------------------------------------|
| viewer → server  | `{"type":"OpenSession","session_id":S,"viewer_eph_pk":[32],"session_nonce":[16]}`             |
| server → viewer  | `{"type":"HandshakeAck","session_id":S,"agent_eph_pk":[32],"signature":[64]}`                 |
| both             | binary envelope (`RelayEnvelope`)                                                             |
| both             | `{"type":"SessionClosed","session_id":S,"reason":R}`                                          |
| server → viewer  | `{"type":"TakeoverNotice","reason":R}` then close code `4000`                                 |
| viewer → server  | `{"type":"Ping"}` every 25 s (server answers `{"type":"Pong"}`)                               |

`session_id` is a random UUID string chosen by the viewer (≤ 255 bytes).

### Optional fleet metadata

An authenticated agent can send `{"type":"TestReport","summary":"[]"}` to replace the current device snapshot. The string contains a JSON array of up to 20 runs and at most 8192 bytes. See [the schema](../crates/desqlo-proto/src/monitor.rs) and [publishing instructions](command-center.md). This is relay-readable telemetry outside the E2EE session. The server selects the device from the active connection and ignores viewer reports. It ignores further updates for four seconds per connection. The agent polls every ten seconds, resending on change or reconnect. There is no delivery acknowledgement. Inventory responses carry `alerts` and `test_runs`. Upgrade the gateway before enabling agents.

## 2. E2EE handshake

1. Viewer generates an ephemeral X25519 key pair and a random 16-byte `session_nonce`, sends `OpenSession`.
2. Agent generates its ephemeral X25519 key pair and signs with its Ed25519 identity key:

   ```text
   transcript = b"desqlo-e2ee-v1" || utf8(session_id) || viewer_eph_pk(32) || agent_eph_pk(32) || session_nonce(16)
   ```

3. Viewer verifies the 64-byte Ed25519 signature against the **pinned** device public key
   (`ed25519_pk_b64`, standard base64 of 32 bytes; fingerprint = lowercase colon-separated SHA-256 hex
   of the 32 raw bytes). Abort on failure.
4. Both compute `shared = X25519(own_eph_sk, peer_eph_pk)` (reject all-zero) and derive with
   HKDF-SHA256 (`salt = session_nonce`, `ikm = shared`):
   - `c2a_key = HKDF-Expand(info = "desqlo-c2a", L = 32)` — viewer → agent
   - `a2c_key = HKDF-Expand(info = "desqlo-a2c", L = 32)` — agent → viewer
5. AES-256-GCM, no AAD, 128-bit tag appended to ciphertext. Nonce (12 bytes):

   ```text
   [dir, 0, 0, 0, seq: u64 big-endian]   dir = 0x01 viewer→agent, 0x02 agent→viewer
   ```

   Each direction's `seq` starts at 0 and increments by 1 per envelope. The receiver rejects any
   `seq` lower than the next expected value (replay); the counter only advances after the tag verifies.

## 3. Application packets (inside the ciphertext)

```text
[channel: u8][kind: u8][meta_len: u32 big-endian][meta: UTF-8 JSON][payload: raw bytes]
```

Channels: `1 Screen`, `2 Input`, `3 Shell`, `4 Files`, `5 Control`, `6 Semantic` (Aether), `7 Action` (Aether).

### Control (5)

| kind | name           | dir | meta                                                                              |
|------|----------------|-----|-----------------------------------------------------------------------------------|
| 1    | KEEPALIVE_PING | ↔   | `{"t": <ms>}` — peer replies with PONG echoing `t`                                |
| 2    | KEEPALIVE_PONG | ↔   | `{"t": <ms>}`                                                                     |
| 5    | SESSION_INFO   | a→v | `{"hostname","os","capabilities":[string],"displays":[DisplayInfo],"operator_until":unix_seconds_or_null}` sent after any required operator verification. Observer sessions include `observer` and omit `shell` and `files`. |
| 7    | DIRECT_BARRIER | a→v | Final encrypted packet via relay before switching the observer downlink. |
| 8    | DIRECT_HEARTBEAT | v→a | Encrypted relay heartbeat every five seconds during direct mode. |
| 9 | OPERATOR_PROOF | v→a | First encrypted browser packet. Empty JSON object or a paired MFA code, with a 64-byte signature payload or zero bytes. |

[Optional observer downlink](direct-downlink.md) adds `direct` to SESSION_INFO, either null or an object containing `url` and a single-use `ticket` (32 random bytes encoded as unpadded base64url). The browser checks the URL against the single page configuration or the fingerprint-bound `direct_url` from authenticated device inventory. In fleet mode this field is omitted for offline, quarantined, unmapped and non-observer devices. The page connection policy allows only the configured destinations in addition to its own origin. The agent accepts one loopback WebSocket with the configured Origin and path within ten seconds, requiring the ticket in its first text message. While holding the session send lock it queues DIRECT_BARRIER on the relay and redirects subsequent encrypted envelopes to a bounded eight-message queue. The browser decrypts the barrier before sending the literal text `ready` on the direct socket. The agent waits up to eight seconds before abandoning the switch. Only existing binary envelopes flow downstream. The sequence and keys continue unchanged until teardown. A new handshake is required for fallback after switching.

`DisplayInfo = {"index": u32, "name": str, "width": u32, "height": u32, "is_primary": bool}`.

### Screen (1)

| kind | name             | dir | meta / payload                                                                       |
|------|------------------|-----|--------------------------------------------------------------------------------------|
| 3    | SELECT_DISPLAY   | v→a | `{"display_idx": n}` — starts (or switches) streaming; implies a full keyframe       |
| 4    | REQUEST_KEYFRAME | v→a | `{}` — resend every tile on the next frame                                           |
| 6    | STREAM_STOP      | v→a | `{}` — stop streaming (Desktop tab hidden)                                           |
| 2    | DISPLAY_LIST     | a→v | `{"displays":[DisplayInfo],"active": n}` — sent on SELECT_DISPLAY and on resolution change, always before tiles of the new geometry |
| 1    | TILE_UPDATE      | a→v | `TileMeta = {"display_idx","x","y","width","height","encoding":"WebP"\|"Jpeg"\|"RawRgba"}`; payload = encoded image (`image/webp`, `image/jpeg`, or raw RGBA) |
| 7    | FRAME_END        | a→v | `{"frame_id": u64, "display_idx", "width", "height"}` — all tiles of the frame sent   |
| 5    | FRAME_ACK        | v→a | `{"frame_id": u64}` — sent once the frame's tiles are drawn (agent keeps ≤ 2 frames un-acked) |

### Input (2)

Coordinates are in captured-frame pixels of the given display.

| kind | name          | meta                                                                                   |
|------|---------------|----------------------------------------------------------------------------------------|
| 1    | MOUSE_MOVE    | `{"display_idx": n, "x": i32, "y": i32}`                                               |
| 2    | MOUSE_BUTTON  | `{"button": "left"\|"right"\|"middle"\|"back"\|"forward", "down": bool}`               |
| 3    | MOUSE_WHEEL   | `{"dx": i32, "dy": i32}` — notches; positive `dy` scrolls down, positive `dx` right     |
| 4    | KEY_EVENT     | `{"key": UnifiedKey, "down": bool}`                                                    |
| 5    | CLIPBOARD_SET | `{"text": str}` — agent types the text into the focused window                         |
| 6    | CLIPBOARD_TRANSFER | Timed Mac or Linux desktop operator, request and response with matching `id` |

When encrypted SESSION_INFO advertises `text_clipboard` (or the older `mac_clipboard` flag), send `{id: u32, op: "copy" | "fetch" | "paste", text?: string}`. Copy requests a new selection, fetch reads existing text and paste writes plain text before sending Command+V on macOS or Ctrl+V on Linux. Linux copy checks for changed text, so use fetch to retrieve an unchanged selection. Replies carry the same ID and either text, an error, or an acknowledgement without text. The limit is 64 KiB UTF-8. Other input messages are viewer to agent only.


`UnifiedKey` JSON: a string for named keys (`"Return"`, `"NumpadEnter"`, `"Space"`, `"Tab"`,
`"Backspace"`, `"Escape"`, `"Delete"`, `"Insert"`, `"Home"`, `"End"`, `"PageUp"`, `"PageDown"`,
`"UpArrow"`, `"DownArrow"`, `"LeftArrow"`, `"RightArrow"`, `"CapsLock"`, `"Apps"`, `"F1"`..`"F12"`,
`"Control"`, `"RControl"`, `"Shift"`, `"RShift"`, `"Alt"`, `"RAlt"`, `"Meta"`, `"RWin"`) or
`{"Char": "a"}` for a single printable character.

### Shell (3)

| kind | name         | dir | meta / payload                                                |
|------|--------------|-----|---------------------------------------------------------------|
| 1    | SHELL_OPEN   | v→a | `{"shell_id": str, "cols": u16, "rows": u16}`                 |
| 2    | SHELL_DATA   | ↔   | `{"shell_id": str}`; payload = raw terminal bytes             |
| 3    | SHELL_RESIZE | v→a | `{"shell_id": str, "cols": u16, "rows": u16}`                 |
| 4    | SHELL_CLOSE  | v→a | `{"shell_id": str}`                                           |
| 5    | SHELL_EXIT   | a→v | `{"shell_id": str, "code": i32 \| null}`                       |
| 6 | AGENT_OPEN | v→a | `{"shell_id": str, "cols": u16, "rows": u16, "tool": str, "resume": bool}` |
| 7 | ENVIRONMENT | ↔ | JSON metadata for host tool provisioning, no payload |

The [Agent Workspace](agent-workspace.md) uses the encrypted SESSION_INFO field `agent_tools` (array of launcher names or null). Only a timed, verified operator receives configured names. The host resolves each name from its fixed catalog and local launcher directory. It chooses the project and resume arguments. Extra metadata fields are rejected. The PTY uses the existing shell data, resize, exit and close packets.

### Files (4)

Every request carries a viewer-chosen `"req_id": u64`. The agent replies with exactly one
`FILE_RESPONSE (7)` or `FILE_ERROR (8)` carrying the same `req_id`.

| kind | request      | request meta (+payload)                                   | FILE_RESPONSE meta (+payload)                         |
|------|--------------|-----------------------------------------------------------|-------------------------------------------------------|
| 1    | LIST_DIR     | `{"path": str?}` (empty/missing → home dir; `~` expanded) | `{"path","parent": str\|null,"entries":[{"name","is_dir","is_symlink","size","modified": i64\|null}]}` |
| 2    | READ_CHUNK   | `{"path","offset": u64,"len": u32}` (`len` ≤ 262144)      | `{"path","offset","len","size","eof": bool}` + bytes   |
| 3    | WRITE_CHUNK  | `{"path","offset": u64,"truncate": bool}` + bytes (≤ 262144) | `{"path","written","size"}`                        |
| 4    | MKDIR        | `{"path"}`                                                | `{"path"}`                                            |
| 5    | DELETE       | `{"path","recursive": bool}`                              | `{"path"}`                                            |
| 6    | RENAME       | `{"from","to"}`                                           | `{"from","to"}`                                       |

`FILE_ERROR` meta: `{"req_id", "code", "message"}` where `code` ∈ `not_found`,
`permission_denied`, `chunk_too_large`, `invalid_path`, `already_exists`, `not_a_directory`,
`is_a_directory`, `not_a_file` (READ_CHUNK/WRITE_CHUNK on a FIFO, socket, or device),
`invalid_request`, `io`.

Uploads: first chunk `truncate: true, offset: 0`, subsequent chunks `truncate: false` at increasing offsets.

### Semantic (6) — Aether

| kind | name                  | dir | meta |
|------|-----------------------|-----|------|
| 1    | SEMANTIC_SNAPSHOT     | a→v | `EnvironmentSnapshot` (`revision`, `active_app`, `focused_window_id`, `windows`, `nodes`, `provenance`) |
| 2    | SEMANTIC_DELTA        | a→v | `SemanticDelta` (`from_revision`, `to_revision`, upserts/removals) |
| 3    | SEMANTIC_QUERY        | v→a | `{"req_id": u64, "query": SemanticQuery}` (`window_id?`, `role?`, `name_contains?`, `max_nodes <= 256`) |
| 4    | SEMANTIC_QUERY_RESULT | a→v | `{"req_id": u64, "revision": u64, "snapshot": EnvironmentSnapshot, "nodes": [SemanticNode]}` |

### Action (7) — Aether

| kind | name           | dir | meta |
|------|----------------|-----|------|
| 1    | ACTION_REQUEST | v→a | `ActionRequest` (`action_id`, `principal_id`, `expected_revision?`, `preconditions`, `capability`, `operation`, `idempotency_key`) |
| 2    | ACTION_RESULT  | a→v | `ActionResult` (`action_id`, `status`, `outcome_revision`, `verification`, `observed_effects`) |
| 3    | LEASE_REQUEST  | v→a | `{"req_id": u64, "owner_id": str, "mode": ControlMode, "ttl_ms": u64, "release": bool}` |
| 4    | LEASE_STATE    | a→v | `{"req_id"?: u64, "lease": ControlLease, "ok": bool, "error"?: str}` |
| 5    | HUMAN_TAKEOVER | v→a | `{"owner_id": str}` — immediately revokes any active agent input lease (`HumanOnly`) |

### Retrying an action

Use a nonempty idempotency key of up to 256 bytes. A retry may use a fresh action ID for correlation. The session journal binds the key to the principal, request session, task, revision, preconditions, capability, operation with arguments and timeout. A different request using a retained key receives `idempotency_conflict`. Results return the current attempt's action ID.

The FIFO retains 512 completed entries per session. Cached result strings share a 16 MiB budget. When a response is discarded under memory pressure the key remains until normal FIFO eviction. A retry then returns `result_expired` without repeating the operation. Reconcile the actual outcome before issuing any new command. No deduplication guarantee applies across sessions or after FIFO eviction.

Task IDs, action IDs and principal IDs are limited to 256 bytes. Task descriptions and manual approval summaries are limited to 4096 bytes. Approval IDs are limited to 512 bytes.

## Operator proof

An opt-in host restriction on the existing timed trusted-operator profile. The browser verifies the agent's handshake signature against its pinned device identity first. It signs the concatenation of ASCII `desqlo-operator-v1`, the 32 raw bytes of that identity and the 64 raw bytes of the verified handshake signature. This binds the role, device and existing transcript including fresh agent and viewer ephemeral keys, session ID and nonce. The agent uses its own handshake signature and identity when verifying with Ed25519 strict verification. No viewer-selected principal, relay claims or client clock participates in the decision.

The [local pin file](aether-guard.md#restrict-a-window-to-one-browser) contains exactly `device` and `operator`, each a standard padded base64 Ed25519 public key. Maximum size is 1024 bytes. When configured on an operator host, the agent consumes the first decrypted packet during admission, allowing up to three seconds. A first packet other than proof is discarded. Failure selects observer for this session. Subsequent proofs cannot upgrade it. Unrestricted legacy hosts ignore the proof. Only encrypted SESSION_INFO determines the browser's effective permissions. This extension has not undergone independent cryptographic review.

In [paired MFA mode](aether-guard.md#remember-a-browser-with-an-authenticator) the host advertises `operator-mfa:v1` to offer an unlock button. The host-only record additionally contains `totp`, a random 20-byte base64 seed. The browser never receives this record. To unlock, the first encrypted proof carries metadata `{"totp":"123456"}` and the usual signature. Only after verifying the signature does the host validate the code using its own clock and durable replay ledger. Successful admission creates a 30-minute session deadline. A changed record, disconnect or timeout ends control. Missing or invalid factors select observer access. Reconnects never reuse the submitted code.

## Browser provisioning

Encrypted SESSION_INFO includes `environment: true` only for a timed browser-key-verified operator on a Unix host with the setup helper configured. The agent handles ENVIRONMENT on the existing privileged Shell channel. Requests are limited to 2 KiB of metadata. The helper is started lazily with Python isolated mode and a separate process group. One request may wait while another runs. Replies are bounded to 64 KiB including framing.

- `{"op":"scan"}` returns the local tool catalog, eligibility and recent history.
- `{"op":"plan","keys":["ruff"]}` accepts 1–12 distinct permitted keys and returns a preview and random approval ID. Execution arguments stay in the helper.
- `{"op":"apply","approval":"…"}` consumes that ID and rechecks eligibility and launcher paths. Any intervening request invalidates the plan. The helper uses a monotonic 90-second review limit. An approval is scoped to this session, and proves no independent human presence.
- Any number of intermediate `{"progress":{"phase":"…"}}` messages can precede the final response. Install progress includes the tool key, one-based number and total, step and steps. Only the final reply completes the request.
- Failures return an error. No automatic retries. See [setup and recovery](engineering-tools.md#provision-from-the-browser).


## Agent inventory and interactive tasks

Encrypted SESSION_INFO carries `inventory_enabled`, `detected_tools` (names or null), `agent_tools` (authorized launchers), and `task_tools` (prompt-capable subset). The legacy `codex_tasks` flag remains supported. Control kind 10, AGENT_INVENTORY, requests a fresh metadata scan with an empty object and no payload. Replies contain only `detected_tools`. Requests are limited to one per three seconds per session. Refresh cannot grant access.

AGENT_OPEN accepts an optional plain text `prompt` up to 8192 UTF-8 bytes with `resume: false`. The host supplies fixed CLI-specific arguments. Local process arguments and model providers may see the prompt. The viewer asks for review on each launch. Interactive sessions do not update gateway queue status.
