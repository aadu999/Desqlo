# Aether Track A: Unified State, Linux AT-SPI Semantic Engine & MCP Server Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (recommended) or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** Implement the Phase 1/3 Track A foundation (`aether-state`, protocol channels 6 & 7, host-side semantic + verified action + input-lease runtime in `desqlo-agent`, and stdio `aether-mcp` server) so AI agents observe structured desktop/shell/file state and execute revision-bound verified actions without polling screenshots.

**Architecture:** `crates/aether-state` is a pure, deterministic domain crate (zero OS/network/LLM dependencies) defining `EnvironmentGraph`, monotonic `StateRevision`, `Provenance`, `Precondition`, `ActionRequest`/`ActionResult`, `IdempotencyJournal`, and `InputLease`. `crates/desqlo-proto` adds `Channel::Semantic = 6` and `Channel::Action = 7` cleanly preserving channels `1..=5`. `crates/desqlo-agent` observes Linux AT-SPI via `zbus` (gracefully degrading when unavailable), enforces input leases and preconditions, and executes verified actions. `crates/aether-mcp` exposes self-documenting JSON-RPC 2.0 MCP tools over stdio connected cleanly to `desqlo-server` + E2EE viewer session.

**Tech Stack:** Rust 1.98 (edition 2024), `serde`/`serde_json`, `tokio`, `zbus` (Linux AT-SPI D-Bus), `desqlo-proto`, `thiserror`, `sha2`.

**Spec:** `docs/superpowers/specs/2026-12-11-desqlo-aether-design.md`, `docs/rfcs/RFC-0001-aether-architecture.md`

## Global Constraints
- Preserve all Desqlo MVP channels `1..=5` and existing `tests/e2e/run.sh` behavior cleanly.
- Zero RustDesk / external CDN / analytics dependencies.
- Pure domain logic in `crates/aether-state` (deterministic tie-breaking, bounded collections, zero `std::fs`/`std::net`/wall-clock side effects in core state transitions).
- Remote semantic content (accessibility names, window titles, terminal output) MUST be tagged untrusted (`Provenance::Accessibility` / `Terminal`) and can NEVER elevate policy or grant capabilities.
- `PreconditionFailed` MUST abort execution before injecting input or running destructive commands.
- Touch ONLY Track A files (`crates/aether-state/`, `crates/aether-mcp/`, `crates/desqlo-proto/src/wire.rs`, `crates/desqlo-agent/src/{semantic,action,lease}.rs`, `Cargo.toml`) to stay merge-clean alongside Track B.

## Review Focus
1. **Stale revision click/action:** Viewer or agent sends `ActionRequest` with `expected_revision = 5` when host is at `6` -> rejected with `PreconditionFailed`, zero input injected (`test_action_rejects_stale_revision`).
2. **Duplicate idempotency key:** Same `idempotency_key` replayed -> returns cached `ActionResult` without executing twice (`test_idempotency_journal_deduplicates`).
3. **Human takeover revokes agent lease:** While `AgentOnly` lease is active, human `HUMAN_TAKEOVER` or human input immediately switches lease to `HumanOnly` and rejects subsequent agent `Input`/desktop actions (`test_human_takeover_revokes_agent_lease`).
4. **AT-SPI unavailable / headless host:** Missing `org.a11y.Bus` or locked desktop degrades cleanly to `window_count: 0`, `provenance: Degraded` without crashing (`test_semantic_graceful_fallback_without_bus`).
5. **MCP unbounded query / missing session:** `query_accessibility` enforces `max_nodes <= 256` and returns structured `isError` with recovery hint when no device session is connected (`test_mcp_tools_enforce_bounds_and_errors`).

---

### Task 1: `crates/aether-state` Pure State Graph, Preconditions, Leases & Audit
- **Files:** `Cargo.toml` (workspace members), `crates/aether-state/Cargo.toml`, `crates/aether-state/src/{lib,graph,action,lease,journal}.rs`
- **Tests:** unit tests in `crates/aether-state` covering `StateRevision` monotonicity, `EnvironmentSnapshot` delta calculation (`from_revision -> to_revision`), `Precondition` evaluation (`RevisionExact`, `FocusedWindowId`, `TargetElementEnabled`), bounded FIFO `IdempotencyJournal`, and `InputLease` transition state machine (`HumanOnly`, `AgentOnly`, `HumanTakeover`).

### Task 2: `crates/desqlo-proto` Extension Channels (`Semantic = 6`, `Action = 7`)
- **Files:** `crates/desqlo-proto/src/wire.rs`, `crates/desqlo-proto/src/lib.rs`, `docs/protocol.md`
- **Tests:** roundtrip encode/decode tests for `Channel::Semantic` & `Channel::Action` + `packet_kind` constants cleanly coexisting with existing `Channel::1..=5`.

### Task 3: `desqlo-agent` Semantic Observer (Linux AT-SPI via `zbus`), Lease & Action Verification
- **Files:** `crates/desqlo-agent/src/{lib,session,semantic,action,lease}.rs`, `crates/desqlo-agent/Cargo.toml`
- **Tests:** integration test using an in-memory mock semantic source + real `ShellManager`/`FilesHandler` verifying `SemanticQuery`, `PreconditionFailed`, `IdempotencyJournal`, and immediate `HumanTakeover` lease revocation. Real `zbus` AT-SPI reader wired under `#[cfg(all(feature = "desktop", target_os = "linux"))]`.

### Task 4: `crates/aether-mcp` Stdio MCP Server
- **Files:** `crates/aether-mcp/Cargo.toml`, `crates/aether-mcp/src/{main,lib,client,tools}.rs`, `crates/aether-mcp/tests/mcp_protocol_tests.rs`
- **Tests:** spawn/drive JSON-RPC 2.0 `initialize`, `tools/list`, `tools/call` (`list_devices`, `get_environment`, `query_accessibility`, `observe_region`, `terminal_execute`, `list_files`, `read_file`, `write_file`, `execute_action`, `acquire_lease`, `release_lease`) against a live in-process `desqlo-server` + headless `desqlo-agent` E2EE session!
