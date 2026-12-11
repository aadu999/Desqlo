# Desqlo Aether — Master Architecture & Research Specification

**Version:** 0.1  
**Repository:** `aadu999/desqlo`  
**Baseline:** Desqlo MVP (`01ea458`)  
**Status:** Approved for Phase 0 + Parallel 30-Day Sprint (Track C)

---

## 1. Thesis & Product Boundaries

> **Thesis:** Transmit information, not just pixels. Execute intentions, not just input events. Synchronize state, not just frames.

| Product | Purpose | Initial Form in Workspace |
|---|---|---|
| **Desqlo** | Human-facing browser workspace (remote desktop, shell, files, agent supervision) | `crates/desqlo-server`, `web/` |
| **Aether Protocol** | Versioned binary/JSON multimodal state synchronization & verified action protocol | `crates/desqlo-proto`, `docs/rfcs/` |
| **Aether Runtime** | Authoritative host runtime enforcing capabilities, revisions, leases, and capture/execution | `crates/desqlo-agent`, `crates/aether-state` |
| **Aether SDK / MCP** | Agent & third-party integration interfaces (MCP server, typed client SDKs) | `crates/aether-mcp`, later `integrations/` |
| **Aether Lab** | Reproducible visual/semantic trace & benchmark harness comparing against baselines | `crates/aether-bench`, `research/` |

## 2. Six Architectural Planes

1. **Identity & Control Plane:** Owner auth (Argon2id + WebAuthn/YubiKey step-up), Ed25519 agent identity, scoped/revocable agent capabilities, capability negotiation (`CONTROL`), session lifecycle.
2. **Visual Data Plane:** OS screen capture (`Mutter`, `Portal/PipeWire`, `X11`, `xcap`/future `ScreenCaptureKit`/`WGC`), dirty tiles, content-addressed visual tile cache, scroll/copy motion operations, deadline-aware backpressure, selective region repair.
3. **Semantic Data Plane:** Linux AT-SPI D-Bus accessibility tree (`zbus`), active application/window geometry, terminal cursor output, filesystem observations, provenance tagging (`host-native`, `accessibility`, `visual-capture`, `inferred`), incremental versioned deltas.
4. **Execution Plane:** Action hierarchy (1. native app/CLI -> 2. structured semantic -> 3. PTY/filesystem -> 4. accessibility -> 5. browser adapter -> 6. pixel mouse/keyboard), revision preconditions, idempotency journal, observed-outcome verification.
5. **Agent Orchestration Plane:** Durable task states, bounded observation/action/token budgets, worktree isolation, time-bounded input/resource leases (`HumanOnly`, `AgentOnly`, `HumanObservingAgent`, `Collaborative`), immediate human takeover.
6. **Governance & Observability Plane:** Traceable principal per action, prompt-injection firewall (untrusted screen/DOM/terminal content never elevates policy), redacted audit trail, reproducible telemetry.

## 3. Wire Compatibility & Non-Breaking Evolution

All Desqlo MVP channels (`Screen = 1`, `Input = 2`, `Shell = 3`, `Files = 4`, `Control = 5`) remain operational over existing HTTPS/WSS (`443`) + X25519/HKDF-SHA256/AES-256-GCM E2EE (`desqlo-proto` + `web/crypto.js`).

Aether introduces capability-negotiated extensions:
- `Channel::Semantic = 6` — observation snapshots, deltas, queries, subscriptions, provenance metadata.
- `Channel::Action = 7` — revision-bound action requests, preconditions, lease ownership, verification results.
- `Channel::VisualCache = 8` — visual object cache definitions, references, copy/motion ops, selective repair.

## 4. Security & Research Governance

- **No custom crypto:** Retain X25519, Ed25519, HKDF-SHA256, AES-256-GCM, Argon2id.
- **No fabricated benchmarks or fake completeness:** Every bandwidth, latency, and token-efficiency claim requires deterministic offline + live measurements and negative results alongside wins.
- **Zero RustDesk runtime dependency / zero browser CDNs:** Desqlo/Aether runtime stays self-hosted and CDN-free; external baseline tools (e.g., RustDesk) are benchmarked externally only in Phase 0/Lab harnesses.
- **Unconditional host authority:** Client/model predictions never count as confirmed execution; remote content cannot authorize actions or grant capabilities.

## 5. Phased Roadmap & 30-Day Parallel Sprint (Track C)

- **Phase 0 (Baseline & RFCs):** Baseline measurements of current Desqlo MVP + `RFC-0001`..`RFC-0003` architecture/channel/state contracts.
- **Track A (Semantic Engine + Verified Execution + MCP):**
  - `crates/aether-state`: Environment graph (`Device`, `Workspace`, `Window`, `SemanticNode`), monotonic `StateRevision`, `ActionRequest` with `Precondition`, `ActionResult`, bounded deduplication journal, `ControlLease` state machine, provenance types, and `AuditRecord`.
  - `crates/desqlo-agent`: Linux AT-SPI D-Bus observer via `zbus` (window/focus/accessible elements + graceful fallback), semantic & action handlers on `Channel::Semantic`/`Action`, precondition verification, and input lease enforcement (`HumanTakeover` revokes agent input immediately).
  - `crates/aether-mcp`: Dual-interface MCP stdio server (`rmcp`-free zero-bloat JSON-RPC 2.0 over stdin/stdout talking to local `desqlo-server` / E2EE client session or in-process test transport) exposing `list_devices`, `get_environment`, `query_accessibility`, `observe_region`, `terminal_execute`, `read_file`, `write_file`, `execute_action`, `acquire_lease`, `release_lease`.
- **Track B (Adaptive Visual Cache + Motion Reuse + Benchmark Harness):**
  - `crates/aether-bench` (or `crates/desqlo-agent` trace/cache + benchmark crate): Raw RGB/RGBA frame trace capture & deterministic replay.
  - Content-addressed `64x64` visual object cache (`BLAKE3`/`SHA-256` content hash, bounded LRU cache table synced via `DEFINE`/`REFERENCE`/`EVICT`/`REPAIR`).
  - Deterministic scroll & region-copy motion detector (`VisualOp::CopyRect` / `MotionVector` + exact residual correction) verified pixel-exact against `RawFrame`.
  - Ablation benchmark CLI measuring bytes, tile count, CPU encode time, and PSNR/exact match across `tiles-only` vs `tiles+cache` vs `tiles+cache+motion` on static, typing, scrolling, and multi-monitor synthetic/captured traces.
- **Phases 4–10 (Post-Sprint):** Browser Workspace & Approval UI updates (`web/`), durable background tasks, NVENC/VA-API/VideoToolbox regional video codecs, Windows capture/input/ConPTY (`Phase 8`), multi-agent Git worktree orchestration, TypeScript/Python SDKs, and independent security audit (`Phase 9`).
