# RFC-0001: Aether Architecture, Channels, State Revisions & Capability Negotiation

- **Status:** Draft (Sprint 0 Baseline)
- **Authors:** Desqlo Aether Engineering
- **Relates to:** `docs/protocol.md`, `crates/desqlo-proto/src/wire.rs`

## 1. Existing MVP Channels (Preserved)
| Channel ID | Name | Direction | Purpose |
|---:|---|---|---|
| `1` | `Screen` | Bidirectional | `DISPLAY_LIST`, `SELECT_DISPLAY`, `TILE_UPDATE`, `FRAME_ACK`, `FRAME_END`, `REQUEST_KEYFRAME`, `STREAM_STOP` |
| `2` | `Input` | Viewer → Agent | `MOUSE_MOVE`, `MOUSE_BUTTON`, `MOUSE_WHEEL`, `KEY_EVENT`, `CLIPBOARD_SET` |
| `3` | `Shell` | Bidirectional | `SHELL_OPEN`, `SHELL_DATA`, `SHELL_RESIZE`, `SHELL_CLOSE`, `SHELL_EXIT` |
| `4` | `Files` | Bidirectional | `FILE_LIST_DIR`, `FILE_READ_CHUNK`, `FILE_WRITE_CHUNK`, `FILE_MKDIR`, `FILE_DELETE`, `FILE_RENAME`, `FILE_RESPONSE`, `FILE_ERROR` |
| `5` | `Control` | Bidirectional | `PING`, `PONG`, `ERROR`, `AGENT_STATUS`, `SESSION_INFO` (extended with `CAPABILITY_NEGOTIATE`) |

## 2. Aether Extension Channels (Negotiated)
Endpoints advertise supported optional extension tokens in `Control::SESSION_INFO` / `CAPABILITY_NEGOTIATE`:
- `"aether.semantic.v1"` → enables `Channel::Semantic = 6`
- `"aether.action.v1"` → enables `Channel::Action = 7`
- `"aether.visual_cache.v1"` → enables `Channel::VisualCache = 8`

If an endpoint does not advertise a capability token, senders MUST fall back to baseline channels (`Screen`, `Input`, `Shell`, `Files`).

### 2.1 `Channel::Semantic = 6` (Track A)
- `SEMANTIC_SNAPSHOT (1)`: full versioned `EnvironmentSnapshot` (active app, windows, accessible elements, display metadata, `revision: u64`, `provenance`).
- `SEMANTIC_DELTA (2)`: incremental diff from `from_revision` → `to_revision`.
- `SEMANTIC_QUERY (3)` / `SEMANTIC_QUERY_RESULT (4)`: bounded structural query (`role`, `name_contains`, `window_id`, `max_nodes`).
- `SEMANTIC_SUBSCRIBE (5)` / `SEMANTIC_EVENT (6)`: bounded push event notifications (`window_focus`, `window_created`, `terminal_idle`, `file_changed`).

### 2.2 `Channel::Action = 7` (Track A)
- `ACTION_REQUEST (1)`: `ActionRequest { action_id, principal, session_id, task_id, expected_revision, preconditions, capability, operation, args, idempotency_key, timeout_ms }`.
- `ACTION_RESULT (2)`: `ActionResult { action_id, status, started_at, completed_at, error_code, outcome_revision, verification, observed_effects }`.
- `LEASE_REQUEST (3)` / `LEASE_STATE (4)` / `HUMAN_TAKEOVER (5)`: enforces exclusive desktop input ownership (`HumanOnly`, `AgentOnly`, `Collaborative`) and immediate agent input revocation on human takeover.

### 2.3 `Channel::VisualCache = 8` (Track B)
- `CACHE_CAPS (1)`: client declares max cache entries & max byte budget.
- `TILE_OP_BATCH (2)`: atomic batch of ordered operations (`DefineTile`, `RefTile`, `CopyTileRect`, `EvictTile`, `Invalidated`) sharing frame sequence metadata.
- `REPAIR_REQUEST (3)`: viewer requests retransmission of missing `content_id` or dirty `(display_idx, rect)` without full stream reset.

## 3. Determinism & Preconditions
- `StateRevision` is monotonically increasing (`u64`) per agent session (`revision >= 1`).
- Every `ActionRequest` carrying `expected_revision` MUST fail cleanly with `PreconditionFailed { current_revision, reason }` without injecting side effects if host revision or target window/focus differs.
- A lost transport acknowledgment NEVER implies action failure; retries MUST reuse `idempotency_key` against a bounded FIFO deduplication journal.
