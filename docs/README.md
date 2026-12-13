# Desqlo & Aether Documentation

Welcome to the Desqlo & Desqlo Aether technical documentation hub. Desqlo is a self-hosted, zero-dependency, end-to-end encrypted remote computing platform built in Rust for **human operators** and **autonomous AI agents**.

![Desqlo and Aether Architecture](images/architecture.svg)

---

## Documentation Index

| Guide | Topics Covered |
|---|---|
| **[Ask Desqlo](ask-desqlo.md)** | Fleet analysis, evidence preview, cross-checks and provider setup |
| **[Agent discovery and isolated checks](workers.md)** | Search PCs by CLI, configure workers and route offline checks |
| **[AI task workflows](model-workflows.md)** | Parallel analysis, authenticated model workers, live progress and review decisions |
| **[Task delegation](delegation.md)** | Create work without a device session, scoped inboxes and optional Microsoft FreeHand handoff |
| **[Direct observer streaming](direct-downlink.md)** | Per-device routing, relay recovery, diagnostics and packet-loss checks |
| **[Streaming priorities](direct-downlink.md#implementation-priorities)** | Delivered features, next engineering assignments and acceptance checks |
| **[Fleet command center](command-center.md)** | Device search, alerts, JUnit history, phone layout and rollout review |
| **[Main README](../README.md)** | Quickstart, Dockerless binaries, Cloudflare Tunnel, YubiKey FIDO2 step-up, Security Model |
| **[Desqlo Aether Guide](aether.md)** | `aether-mcp` tool reference, Semantic Graph, `observe_region`, Control Leases & Human Takeover, `aether-visual` & `aether-bench` |
| **[Raspberry Pi Guide](raspberry-pi.md)** | Installing `.deb` and `.tar.gz` bundles on Pi 2/3/4/5/Zero 2 W (`arm64` & `armhf`), `loginctl` lingering, hosting `desqlo-server` on Pi |
| **[Wire Protocol](protocol.md)** | Binary framing, channels `1..=8`, E2EE X25519 + Ed25519 + HKDF-SHA256 + AES-256-GCM replay protection |
| **[Architecture RFC-0001](rfcs/RFC-0001-aether-architecture.md)** | Capability negotiation (`aether.semantic.v1`, `aether.action.v1`, `aether.visual_cache.v1`), state revisions, preconditions |
| **[Visual Ablation Report](../research/results/sprint0-ablation.md)** | `1920×1080×60` measured wire savings (`aether-bench`) and 50‰ op-drop selective repair |

---

## Visual Tour of the Web Workspace

### 1. Owner Sign-In & Hardware Security Keys
Password authentication uses Argon2id in SQLite with rate limiting and `HttpOnly`, `SameSite=Strict` cookies. Enrolled FIDO2/YubiKey keys appear directly on the sign-in screen and can gate session creation with a 5-minute step-up window.

![Desqlo Login Screen](images/ui-login.png)

### 2. Fleet command center and fingerprint trust
Each enrolled machine displays OS, hostname, capability badges (`desktop`, `shell`, `files`), monitors, live online status, and its Ed25519 public key fingerprint. Browsers pin each device key in `localStorage` and hard-block mismatched identity keys.

[Follow the monitoring guide](command-center.md) to publish test counts and check pinned machines before rollout review. These browser screenshots use synthetic hosts.

![Fleet command center with a failed suite](images/command-center.png)

![Test results by host](images/test-history.png)

### 3. Multi-Monitor Remote Desktop, Fullscreen HUD & Mobile Dock
Displays stream over E2EE using `64×64` GPU-composited tiles via `EncoderMode::AetherFovea` (`Channel::VisualCache = 8`), combining up to 4 disjoint verified `CopyRect` motion regions, `WebpLossless` UI/text tiles, fast JPEG during active motion, and automatic settled lossless refinement. On phones and iOS Safari, clicking **Fullscreen** activates an edge-to-edge CSS viewport stage with a virtual trackpad, pinch zoom (`1×–3×`), soft keyboard trigger, and floating shortcut dock.

| Desktop Viewer & Fullscreen HUD | iPhone / Mobile Fullscreen & Shortcut Dock |
|---|---|
| ![Desqlo Desktop Viewer and Fullscreen HUD](images/ui-desktop.png) | ![Desqlo Mobile Fullscreen and Shortcut Dock](images/ui-mobile-desktop.png) |

### 4. Built-In Interactive Shell & File Browser
The workspace embeds a zero-dependency PTY terminal emulator (`$SHELL`, copy/paste, resize, Ctrl signals) and a chunked (`<= 256 KiB`) drag-and-drop file manager running under the target host user's OS permissions—both remaining online even when the host display is locked or headless.

| Interactive Shell | File Browser |
|---|---|
| ![Desqlo Shell Terminal](images/ui-shell.png) | ![Desqlo File Browser](images/ui-files.png) |

### 5. Desqlo Aether Supervision & Human Takeover
The **Aether** tab connects over `Channel::Semantic (6)` and `Channel::Action (7)` to inspect host `StateRevision`, `Provenance` (`accessibility`, `host_native`, `degraded`), open windows, bounded AT-SPI accessibility elements, and the action audit trail. Clicking **Take Over Control** immediately emits `HUMAN_TAKEOVER`, revoking any active agent input lease.

![Desqlo Aether Supervision Panel](images/ui-aether.png)

---

## Measured Bandwidth Savings (`aether-bench`)

In `1920×1080` 60-frame workloads ([`research/results/sprint2-ablation.md`](../research/results/sprint2-ablation.md)), **`AetherFovea`** cuts steady-state wire bytes across all 5 workloads to **14.7%** overall (**5.1%** on editor scrolling, **17.1%** on dual-pane rich media + code motion, **22.9%** on window dragging, **36.2%** on terminal typing) while converging 100% bit-exact at rest and recovering **60/60** exact frames under 50‰ random op drops via selective repair.

![Aether Sprint 0 Bandwidth Comparison](images/aether-ablation.svg)

---

## Crate Architecture Reference

| Crate | Binary / Library | Role |
|---|---|---|
| `crates/desqlo-proto` | lib | Wire packet parser (`Channel 1..=8`), `UnifiedKey` map, X25519 + Ed25519 + HKDF-SHA256 + AES-256-GCM E2EE |
| `crates/desqlo-server` | `desqlo-server` | Axum gateway: SQLite auth, WebAuthn ceremony manager, opaque binary WS relay, embedded `web/` SPA |
| `crates/desqlo-agent` | `desqlo-agent` | Target host daemon: Mutter/Portal/X11/macOS desktop, PTY shell, chunked files, AT-SPI & Aether runtime |
| `crates/aether-state` | lib | Pure no-I/O `EnvironmentGraph`, `Provenance` firewall, `ControlLease`, preconditions, FIFO `IdempotencyJournal` |
| `crates/aether-mcp` | `aether-mcp` | JSON-RPC 2.0 MCP `stdio` gateway connecting Claude/OpenCode/Codex/Antigravity to E2EE Desqlo agents |
| `crates/aether-visual` | lib | Content-addressed `64×64` tile LRU cache, binary op codec, scroll/drag motion detector, repair loop |
| `crates/aether-bench` | `aether-bench` | Deterministic synthetic trace generator & JSON/Markdown ablation benchmark runner |
