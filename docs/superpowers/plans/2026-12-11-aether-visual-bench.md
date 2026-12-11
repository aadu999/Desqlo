# Aether Track B: Adaptive Visual State Cache, Motion Reuse & Benchmark Harness Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (recommended) or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** Build and rigorously benchmark Aether's content-addressed `64x64` visual cache, scroll/copy motion detector, selective repair simulator, and deterministic frame-trace ablation harness (`crates/aether-visual` + `crates/aether-bench`) to empirically measure bandwidth, encode latency, and exact pixel reconstruction against Desqlo's baseline tile encoder.

**Architecture:** `crates/aether-visual` is a pure deterministic visual engine (operating on `width x height` RGBA buffers / `64x64` tiles) that implements: (1) baseline dirty-tile diffing, (2) bounded LRU content-addressed tile cache (`Define` / `Ref` / `Evict` with 256-bit BLAKE3 or SHA-256 content IDs), (3) deterministic vertical/horizontal scroll and rectangular region copy detection (`CopyRect` / `ScrollShift`) with verified residual correction so reconstruction is **bit-exact** or bounded perceptual, and (4) selective region repair under synthetic packet drop. `crates/aether-bench` provides synthetic and captured frame-sequence generators (`idle`, `terminal_typing`, `editor_scroll`, `window_drag`, `mixed_media`) and a benchmark CLI outputting JSON + Markdown ablation tables.

**Tech Stack:** Rust 1.98 (edition 2024), `sha2` (already in workspace!), `image` (`webp` / `jpeg`, already in workspace!), `serde`/`serde_json`, `clap`, `thiserror`. Zero new C dependencies.

**Spec:** `docs/superpowers/specs/2026-12-11-desqlo-aether-design.md`, `docs/rfcs/RFC-0001-aether-architecture.md`

## Global Constraints
- Touch ONLY `crates/aether-visual/`, `crates/aether-bench/`, `Cargo.toml` (or `crates/desqlo-agent/tests/` read-only baseline import) — do NOT edit `crates/desqlo-proto/src/wire.rs`, `crates/aether-state/`, `crates/aether-mcp/`, or `web/` so Track B merges cleanly alongside Track A.
- Zero fabricated numbers: every reported metric in `research/` or stdout MUST be produced deterministically from actual encoded byte counts, frame counts, and verified pixel RMSE/exact diffs.
- Reconstructed client framebuffer MUST assert pixel-exact match against the source `RawFrame` when running in `Exact` / `Lossless` mode!

## Review Focus
1. **Cache desync / stale reference:** Referencing an evicted or unknown `content_id` must emit `MissingObject` repair request and recover cleanly on retransmit without corrupting unrelated tiles.
2. **False-positive motion match:** Scroll/copy detection must verify exact pixel match (or exact residual mask) before emitting `CopyRect`; shifted areas newly uncovered must be encoded independently.
3. **LRU cache bound invariant:** Client visual cache never exceeds configured `max_entries` or `max_bytes` even under adversarial random tile churn.
4. **Reproducible trace replay:** Running `aether-bench` twice with identical seed/trace produces byte-identical summary JSON (no `HashMap` iteration nondeterminism).

---

### Task 1: `crates/aether-visual` Content-Addressed Tile Cache & Protocol Ops
- **Files:** `crates/aether-visual/Cargo.toml`, `crates/aether-visual/src/{lib,cache,codec}.rs`
- **Deliverable:** `VisualTileCache` (bounded `max_entries` & `max_bytes`, SHA-256 `ContentId`, deterministic eviction), `VisualOp::{DefineTile, RefTile, CopyRect, Evict}` encoder/decoder, `ClientFramebuffer` applying ops and reporting `RepairRequest` for missing dependencies.
- **Tests:** unit tests for cache eviction bounds, cache hit byte reduction on repeated tiles/scroll-back, and selective repair recovery on simulated dropped ops.

### Task 2: Deterministic Scroll & Region-Copy Motion Detector
- **Files:** `crates/aether-visual/src/motion.rs`
- **Deliverable:** Fast deterministic row/block hash scroll detector (`detect_vertical_scroll`, `detect_horizontal_shift`) producing `CopyRect` operations + uncovered dirty strip list, verified pixel-exact on `ClientFramebuffer`.
- **Tests:** exact pixel reconstruction tests for terminal scroll-up, editor scroll-down, partial static header + scrolling body (sticky navbar), and sub-threshold random noise (must fall back safely without false motion ops).

### Task 3: `crates/aether-bench` Reproducible Workloads & Ablation Report
- **Files:** `crates/aether-bench/Cargo.toml`, `crates/aether-bench/src/{lib,workloads,runner,main}.rs`, `research/results/sprint0-ablation.md`
- **Deliverable:** CLI (`cargo run -p aether-bench --release -- --json-out ...`) comparing:
  1. `baseline_dirty_tiles` (current 64x64 WebP/JPEG diff)
  2. `tiles_plus_cache` (content-addressed tile cache)
  3. `tiles_cache_plus_motion` (scroll/copy detection + cache + dirty residual)
  across `idle_desktop`, `terminal_typing`, `code_editor_scroll`, and `window_drag` traces (`1920x1080`, 60 frames each), asserting bit-exact reconstruction in lossless mode and recording genuine measured results in `research/results/sprint0-ablation.md`.
