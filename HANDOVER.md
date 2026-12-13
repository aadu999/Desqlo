# Desqlo Principal Handover

**Next agent** — [Aether Guard assignment and upgrade notes](docs/aether-guard.md#next-agent-assignment). The new observer default supersedes earlier unrestricted startup examples. Sprint 3 notes below describe the previous baseline.

**Last Updated:** 2026-12-12 (session 6 — Desqlo Aether Sprint 3: `ExecutionPolicy`, Semantic Element Actions, 1080p `AetherFovea` Benchmark, Mobile Docs & `v0.2.0` Release Prep)
**Active Repo:** `/home/adarsh/Work/Desqlo` (`feat/aether-sprint3` -> PR #9 to `main`, remote `git@github.com:aadu999/Desqlo.git`)
**GitHub CLI:** `~/.local/bin/gh` (`v2.107.0`, logged in as `aadu999`)
**Published Release:** `v0.1.0` (`50bb718`, 25 assets) -> preparing **`v0.2.0`** (`0.2.0` bumped in `Cargo.toml`)

## Session 6 outcome (latest)
- **Aether Sprint 3 (OpenCode Governance Track + Antigravity Benchmark/Docs Track):**
  - **Execution Governance & Semantic Actions (`feat/sprint3-governance`, `7eac20b`):**
    - `crates/aether-state/src/policy.rs`: Added `ExecutionPolicy` + `PolicyVerdict` (`Allow`, `RequireApproval`, `Deny`) enforcing `allowed_capabilities`, `allowed_roots` canonicalization, `blocked_command_prefixes`, and automatic destructive approval gates.
    - `crates/aether-state/src/action.rs` + `crates/desqlo-agent/src/aether.rs`: Added `ActionOperation::InvokeSemanticElement { node_id, action }`, host execution for `FocusWindow` and `InvokeSemanticElement` (bounds/enabled verification -> click center), and policy pre-checks before budget consumption.
    - `crates/aether-mcp` (`client.rs`, `tools.rs`, `mcp_protocol_tests.rs`): Added MCP tools `focus_window`, `click_element`, `list_approvals`, and `decide_approval`.
    - `web/aether.js`: Added live **Active Tasks & Budgets** panel updated from `TASK_UPDATE` and `SEMANTIC_QUERY_RESULT`.
  - **Aether-Fovea Bugfix, 1080p Benchmark & Mobile Docs (`feat/sprint3-bench-ui`, `f81574a`):**
    - Fixed `CopyRect` `pending_refine` taint propagation in `crates/aether-visual/src/encoder.rs` (moving JPEG-compressed source tiles across `CopyRect` now propagates refinement tracking to destination tiles, guaranteeing 100% bit-exact convergence at rest) and optimized `plan_motion_multi` in `motion.rs` to skip redundant passes when `CopyRect #1` already explains `>= 70%` of dirty tiles (`2.2×–2.5×` faster encoding).
    - Added `Workload::RichMediaMotion` and `--fovea` arm in `crates/aether-bench`, generating `research/results/sprint2-ablation.{md,json}` (`1920×1080 × 60` frames): **`AetherFovea`** cuts steady-state wire bytes across all 5 workloads to **14.7%** overall (**`1320.6 KiB` = `17.1%` vs `4305.6 KiB` single-motion = `55.7%` on `rich_media_motion`**) and converges 100% bit-exact.
    - Captured live `390×844` iPhone fullscreen + floating shortcut dock screenshot (`docs/images/ui-mobile-desktop.png`), updated `docs/images/aether-ablation.svg`, `docs/README.md`, and `docs/aether.md`.
- **Verification on combined `feat/aether-sprint3` (`v0.2.0`, `--locked`):**
  - `cargo fmt --all --check`, `cargo clippy --workspace --all-targets -- -D warnings`, `cargo check -p desqlo-agent --no-default-features --all-targets`, and `RUSTDOCFLAGS="-D warnings" cargo doc --workspace --no-deps` passed (`0`).
  - **127/127 Rust tests** passed (`aether-bench` 6, `aether-mcp` 1, `aether-state` 18, `aether-visual` 29, `desqlo-agent` 41, `desqlo-proto` 14, `desqlo-server` 18).
  - **42/42 Web Node tests** passed (`node --test tests/web/*.test.mjs`).
  - **Playwright Chrome E2E** (`DESQLO_E2E_CHANNEL=chrome tests/e2e/run.sh`) passed (`1 passed (29.2s)`, all 23 steps incl. `390x844` mobile iOS fallback & shortcut dock).

## Session 5 outcome
- **Aether Sprint 2 (Antigravity Aether-Fovea/Mobile Track + OpenCode Agentic Track):**
  - **Aether-Fovea Adaptive Streaming & GPU Compositor (`feat/aether-sprint2-fovea`, `21331f2`):**
    - `crates/aether-visual` (`codec.rs`, `motion.rs`, `encoder.rs`, `lib.rs`): Added `TileCodec::Jpeg = 2` (q80), multi-region disjoint motion planner `plan_motion_multi` + `clip_disjoint` (up to 4 simultaneous `CopyRect`s), and `EncoderMode::AetherFovea` (foveated Manhattan-distance priority around cursor focus, exact lossless WebP for `<=256`-color UI/text tiles, fast JPEG during motion for rich photographic tiles, and 2-frame settled lossless WebP `DefineTile` refinement via `refine_settled`).
    - `crates/desqlo-agent` (`visual.rs`, `session.rs`): Negotiated `"jpeg"` alongside `"webp_lossless"` in `CACHE_CAPS` to enable `EncoderMode::AetherFovea`, added input-woken `16ms` (~60 fps) active burst pacing (`ACTIVE_FRAME_INTERVAL`) with `MAX_FRAMES_IN_FLIGHT = 3`, pointer focus propagation, and idle lossless refinement emission.
    - `web/` (`desktop.js`, `terminal.js`, `index.html`, `styles.css`): Replaced `OffscreenCanvas`/`getImageData`/`putImageData` CPU readback with direct GPU `ImageBitmap` `TileLRU` (closing `.bmp` on eviction) + 9-arg GPU `drawImage` `CopyRect`. Crafted iPhone/mobile experience with `viewport-fit=cover`, `100dvh`, CSS fullscreen fallback (`body.mobile-fullscreen`) for iOS Safari, Trackpad/Direct touch toggle, virtual pointer cursor, pinch zoom (`1×–3×`) & pan, 2-finger scroll, long-press right-click, 16px hidden soft-keyboard `<input>` trigger, floating shortcut dock (`⌨ Type`, sticky `Ctrl`/`Alt`/`⌘`/`Shift`, quick chords, `⋯ HUD` toggle), and mobile terminal quick-keys on Shell tab.
  - **Agentic Tasks, Budgets, Subscriptions & Approvals (`feat/aether-sprint2-agentic`, `9e0daa5`):**
    - `crates/aether-state/src/task.rs`: Added `TaskState`, `TaskBudget`, `TaskRecord`, `ApprovalRequest`, and bounded FIFO `TaskStore`.
    - `crates/desqlo-proto/src/wire.rs` + `web/protocol.js`: Added `APPROVAL_REQUEST = 6`, `APPROVAL_DECISION = 7`, `TASK_UPDATE = 8` under `Channel::Action`.
    - `crates/desqlo-agent/src/aether.rs`: Wired `SEMANTIC_SUBSCRIBE` live `SEMANTIC_DELTA` / `SEMANTIC_EVENT` emissions, per-task budget enforcement, and `WaitingApproval` gating.
    - `crates/aether-mcp` + `web/aether.js`: Added MCP tools (`create_task`, `get_task_status`, `subscribe_events`, `poll_events`) and live browser semantic subscriptions + Approve/Deny UI cards.
- **Verification on combined `feat/aether-sprint2`:**
  - `cargo fmt --all --check`, `cargo clippy --workspace --all-targets -- -D warnings`, `cargo check -p desqlo-agent --no-default-features --all-targets`, and `RUSTDOCFLAGS="-D warnings" cargo doc --workspace --no-deps` passed (`0`).
  - **114/114 Rust tests** passed (`aether-bench` 5, `aether-mcp` 1, `aether-state` 9, `aether-visual` 29, `desqlo-agent` 38, `desqlo-proto` 14, `desqlo-server` 18).
  - **42/42 Web Node tests** passed (`node --test tests/web/*.test.mjs`).
  - **Playwright Chrome E2E** (`DESQLO_E2E_CHANNEL=chrome tests/e2e/run.sh`) passed (`1 passed (29.4s)` incl. `mobile/iPhone UI: CSS fullscreen fallback & shortcut dock at 390x844`, 0 foreign requests, 0 unexpected console errors).

## Session 4 outcome
- **Merged PRs & `v0.1.0` Release:**
  - Merged PR #4 (`d278e41`, Sprint 0 Track A+B + apt-get CI hardening), PR #5 (`50bb718`, Rustdoc/rationale comments + `docs/aether.md` + `docs/raspberry-pi.md` + Raspberry Pi & `aether-mcp` release builds), and PR #6 (`fb211a6`, Aether Sprint 1).
  - Tagged & published **`v0.1.0`** (`Release` run `48874565536`: all 8 jobs passed — `ubuntu-24.04`, `ubuntu-22.04`, `ubuntu-24.04-arm`, `rpi-arm64`, `rpi-armv7`, `macos-aarch64`, `macos-x86_64`, `GitHub Release`).
- **Aether Sprint 1 (OpenCode Track 1 + Antigravity Track 2, merged `33adc98` -> `fb211a6`):**
  - **OpenCode (`feat/sprint1-visual-live`, `4c56a0a`):** Wired `Channel::VisualCache = 8` (`aether.visual_cache.v1`) across `desqlo-proto` (`wire.rs`/`lib.rs`), `desqlo-agent` (`visual.rs`, `session.rs` negotiation + `TILE_OP_BATCH` + `VISUAL_REPAIR_REQUEST` + `Channel::Screen` fallback), `web/protocol.js`, `web/desktop.js` (`TileLRU` cache + `decodeVisualFrame` + `VisualCacheClient` + repair), and `tests/web/visual_cache.test.mjs`.
  - **Antigravity (`feat/sprint1-docs-ui`, `65a433c`):** Added `ActionOperation::ObserveRegion` + lossless WebP crop (`aether-state`, `desqlo-agent/src/aether.rs`) + `observe_region` MCP tool (`aether-mcp/src/tools.rs`), **Aether** supervision UI tab (`web/aether.js`, `web/app.js`, `web/styles.css`, `HUMAN_TAKEOVER` button, window/element/audit inspector), `docs/README.md` documentation portal, `docs/images/{architecture,aether-ablation}.svg`, and 6 Playwright-captured UI PNGs (`docs/images/ui-*.png`), updating `README.md` & `docs/aether.md`.
- **Verification on combined `feat/aether-sprint1` (`33adc98`):**
  - `cargo fmt --all --check`, `cargo clippy --workspace --all-targets -- -D warnings`, `cargo check -p desqlo-agent --no-default-features --all-targets`, and `RUSTDOCFLAGS="-D warnings" cargo doc --workspace --no-deps` passed (`0`).
  - **104/104 Rust tests** passed (`aether-bench` 5, `aether-mcp` 1, `aether-state` 4, `aether-visual` 27, `desqlo-agent` 35, `desqlo-proto` 14, `desqlo_server` 18).
  - **40/40 Web Node tests** passed (`node --test tests/web/*.test.mjs`).
  - **Playwright Chrome E2E** (`tests/e2e/run.sh`) passed (`1 passed (28.6s)`, 0 foreign requests, covers Aether tab + fullscreen HUD).
  - PR #6 GitHub CI (`Rust & Playwright (Linux)` 2m49s, `Agent Build Check (macOS)` 1m7s) passed before merge.

## Session 3 outcome
- **Live Server & Cloudflare Tunnel Stack:**
  - `desqlo-server` running on `127.0.0.1:8090` (`/tmp/opencode/live/desqlo.db`, `DESQLO_RP_ID=localhost DESQLO_RP_ORIGIN=http://localhost:8090`).
  - `desqlo-agent` running on `PCBLR4204` (`ff0c1be4-561b-41c5-a677-f691bc025f33`), `online: true`, 2x `1920x1080` displays (`DP-6`, `DP-5`), `wayland-mutter` backend, fingerprint `41:4c:12:c4:63:b3:7c:52:29:e9:7e:a1:6d:a3:3b:60:0f:f5:35:1e:60:47:87:c4:6e:e9:84:b0:17:c1:53:78`.
  - User's `cloudflared tunnel --url http://127.0.0.1:8090` forwards directly to the live server.
  - Verified live password login (`POST /api/auth/login/password` -> 200): username `admin`, password in `/tmp/opencode/live/admin-pw` (`qoWRbh9OZFtKoj64tG20kesX`).
- **TokenEconomizer Installed & Active:**
  - Cloned `~/.local/share/TokenEconomizer`.
  - Antigravity plugin validated + installed (`~/.gemini/config/plugins/tokeneconomizer`, enabled v0.1.0).
  - OpenCode plugin symlinked (`~/.config/opencode/plugins/tokeneconomizer.ts`) and `opencode-cli service restart` completed.
  - `microskills=envfacts` enabled for both hosts (`antigravity`, `opencode`) on `/home/adarsh/Work/Desqlo`.
- **Combined Sprint 0 Verification (`feat/aether-sprint0`):**
  - `cargo fmt --all --check`, `cargo clippy --workspace --all-targets -- -D warnings`, and `cargo test --workspace --no-fail-fast` passed: **96 Rust tests passed (0 failed)** across all 7 crates (`desqlo-proto` 13, `desqlo-server` 18, `desqlo-agent` 28, `aether-state` 4, `aether-mcp` 1, `aether-visual` 27, `aether-bench` 5) + **20/20 Web Node tests** passed (`node --test tests/web/*.test.mjs`).
  - Also verified `cargo check -p desqlo-agent --no-default-features --all-targets` on `feat/aether-semantic-mcp`.
- **Ablation Highlights (`research/results/sprint0-ablation.md`, 1920x1080, 60 frames, lossless WebP):**
  - `idle_desktop`: `102.6%` of baseline bytes (no motion; small tile-hash overhead when static).
  - `terminal_typing`: `36.2%` of baseline bytes with cache+motion (`35.0 KiB` vs `96.5 KiB`).
  - `code_editor_scroll`: `5.1%` of baseline bytes with cache+motion (`184.6 KiB` vs `3614.6 KiB`; 75.1% with cache alone).
  - `window_drag`: `22.9%` of baseline bytes with cache+motion (`394.0 KiB` vs `1719.2 KiB`).
  - Overall synthetic steady-state: **11.3% of baseline bytes** (`616.0 KiB` vs `5432.8 KiB`), 60/60 bit-exact frames reconstructed even under 50‰ random op drops via selective repair.

## Session 2 outcome
- Everything through Task 6 is committed and green: `cargo fmt`, `clippy -D warnings`, 27 Rust tests (incl. in-process server↔agent↔viewer E2EE test), 20 web Node tests, Playwright browser E2E (`tests/e2e/run.sh`, real server + headless agent + Chrome, 0 external requests).
- **Live desktop verified** on this host (GNOME 50 Wayland, 2 monitors) via `tests/e2e/live_desktop_check.mjs` against server `127.0.0.1:8090` + agent (`/tmp/opencode/live/`; admin password in `/tmp/opencode/live/admin-pw`, never commit credentials).
- **GNOME portal bug:** `xdg-desktop-portal-gnome 50.0-0ubuntu1` SEGVs after RemoteDesktop consent (reproduced with a pure Python client, `/tmp/opencode/portal_test.py`; crash in `/var/crash`). Workaround committed (`fbafe66`): on GNOME the agent uses Mutter's `org.gnome.Mutter.RemoteDesktop`/`ScreenCast` D-Bus API directly (no consent dialog, unattended); portal remains fallback (`DESQLO_WAYLAND_BACKEND=portal`).
- **External review:** `REVIEW_PACKET.md` (untracked, from another reviewer agent). Two claims verified false (enigo `ROption`/`RCommand` exist on macOS; `DirEntry::metadata` is lstat). Remaining findings being fixed by two subagents: server hardening (step-up on passkey mgmt, relay try_send/eviction, session-id hygiene, Argon2 in spawn_blocking, ceremony cap, login rate limit, sliding step-up) and agent hardening (macOS main-thread input, teardown Drop guard, FIFO rejection, display_idx validation, logical-size fallback, home-ancestor delete guard).
- **Cloudflare quick tunnel verified** (Task 7 step 2): enroll over `https://*.trycloudflare.com`, agent over `wss://`, browser login → fingerprint pin → E2EE (≈3.3 s) → shell + files, 0 external requests. Stack torn down afterwards.
- **Server & CI hardening committed** (`a663b74`, `7e72a88`, 17/17 server tests) and **Agent hardening committed** (`3b889f6`, 25/25 agent tests). All HIGH/MEDIUM/LOW findings in `REVIEW_PACKET.md` are resolved and verified.
- ⚠️ **Concurrent writer:** coordinated cleanly across `feat/desqlo-mvp`; verify `git status`/`git diff` before staging or pushing.
- **Pushed:** `feat/desqlo-mvp` is on `origin` (PR link: https://github.com/aadu999/Desqlo/pull/new/feat/desqlo-mvp). Live desktop re-verified on the hardened server + agent.
- **Known follow-ups (not verified):** macOS agent has never been compiled here (no Apple target) — build/test on the MacBook, incl. the main-thread input executor; rename has no home guard; per-IP login limit is effectively global behind cloudflared; relay viewer queue is message-count (not byte) based; web UI shows `not_a_file` as plain text.
- **Packaging (`37f468f`):** `packaging/linux/` has the hicolor icon set, `desqlo-agent-launcher` (first-run enroll in a terminal; status/restart via notify-send), `.desktop` entries (Agent, Web Console), AppStream metainfo, `install-desktop.sh` (user/`--system`, `--uninstall`), `make-dist.sh` (shared by CI + local), server systemd unit + deb maintainer scripts. `cargo-deb` metadata in both crates. `.github/workflows/release.yml`: `v*` tag → Ubuntu 24.04 full build + 22.04 headless/server (libspa 0.10 fails on 22.04's PipeWire 0.3.48) + macOS tarballs → GitHub Release with SHA256SUMS. Local outputs land in `target/dist/`. Deb maintainer is a placeholder (`aadu999@users.noreply.github.com`).
- **Agent health check (`436fa41`):** ended Mutter/portal capture sessions are detected every 5 s even without a viewer → advertise Shell+Files and re-probe.
- **Not yet done:** cut first release tag (`git tag v0.1.0 origin/main && git push origin v0.1.0` — needs user OK, triggers `.github/workflows/release.yml`), live input injection test (moves the real mouse — needs user OK).
- **Merged & Next Task for OpenCode:** PR #1 (`feat/desqlo-mvp` → `main`) merged (`2c6fa9a`). Next queued task written at [2026-12-11-fullscreen-monitor-switcher.md](docs/superpowers/plans/2026-12-11-fullscreen-monitor-switcher.md): add a floating fullscreen monitor-switcher HUD inside `DesktopPanel` (`web/desktop.js`, `web/styles.css`, `tests/e2e/desqlo.spec.mjs`).

## Progress Status
- [x] **Task 1 (`desqlo-proto`)** — `0aab722`, `36ea971`, `a70f525`, `d7b2af1` (12/12 unit tests).
- [x] **Task 2 (server auth/storage)** — `bca9707` + hardened in `a663b74` (14/14 auth & hardening tests).
- [x] **Task 3 (server relay + embedded SPA)** — `8085979`, `a70f525` + hardened in `a663b74` (3/3 relay tests).
- [x] **Task 4 + 5 (`desqlo-agent`)** — `2e470ff`, `95021ef`, `fbafe66` + hardened in `3b889f6`, `436fa41` (26/26 unit + core + capture/input + e2e_relay tests; builds cleanly with and without `--no-default-features`).
- [x] **Task 6 (`web/` SPA)** — `0a07c5d`, `a663b74`, `6798b5b` (20/20 `node --test` crypto/terminal tests + Playwright full-stack E2E).
- [x] **Task 7** — `README.md`, `.github/workflows/ci.yml`, `.github/workflows/release.yml`, `packaging/linux/`, Playwright E2E, Cloudflare quick tunnel, PR #1 merged (`2c6fa9a`).
- [x] **Task 8** — Fullscreen easy monitor switcher (done: floating HUD with M1..Mn pills, ◀/▶, keyframe, exit; auto-hide 2.5 s; >4 monitors → select; no keyboard shortcut so remote Ctrl+Alt combos are untouched; E2E step "desktop HUD") ([2026-12-11-fullscreen-monitor-switcher.md](docs/superpowers/plans/2026-12-11-fullscreen-monitor-switcher.md)).

## Agent architecture (crates/desqlo-agent/src)
- `config.rs` (0600 JSON at `~/.config/desqlo-agent/config.json`), `enroll.rs` (ureq POST `/api/agent/enroll`), `files.rs` (`FilesHandler`, ≤256 KiB chunks, structured `FILE_ERROR` codes), `shell.rs` (`ShellManager`, portable-pty, SIGHUP→SIGKILL on process group + reap), `tile_encoder.rs` (64×64 diff; ≤256 colors → lossless WebP else JPEG q80), `keymap.rs` (UnifiedKey → X11 keysym / enigo), `input.rs` (`InputBackend` trait, queue-based workers, `ReleaseAll`), `capture.rs` (`CaptureBackend`, `DesktopEnv`, `probe_desktop_backends[_with]`, `capabilities`), `session.rs` (`AgentRuntime`: WS auth, reconnect backoff, 25 s Ping, one active E2EE session, dispatcher task per session, screen streamer with ≤2 un-acked frames, desktop re-probe every 15 s via `systemctl --user show-environment`; 5 s capture health check), `service.rs` (systemd user unit / launchd plist), `desktop/` (`portal.rs` Wayland RemoteDesktop+ScreenCast+PipeWire with persisted restore token; `x11.rs` x11rb GetImage + enigo; `macos.rs` xcap + enigo; `enigo_input.rs`).
- Design decision: **xcap is NOT used on Linux** (it pulls wayland/gbm/drm system libs). Linux uses the XDG portal (Wayland) or x11rb (X11).

## Key Context for Resuming Agents
- **Build env (IMPORTANT):** no sudo on this host. `-dev` packages for pipewire/spa/xkbcommon/dbus were extracted to `~/.local/share/desqlo-sysroot`. Before any cargo build of `desqlo-agent` run `source ~/.local/share/desqlo-sysroot/env.sh` (sets `PKG_CONFIG_PATH`, `LIBCLANG_PATH`). Without it, use `--no-default-features` (headless agent).
- **Interop vectors:** `/tmp/opencode/desqlo-vectors.txt` (generated from Rust; used by `tests/web/crypto_interop.test.mjs`). Regenerate via `/tmp/opencode/vec` cargo project if missing.
- **Host:** Ubuntu 26.04, GNOME 50 Wayland, Chrome 158 (WebCrypto X25519/Ed25519 OK), node 22, cloudflared at `/usr/local/bin/cloudflared`, Playwright browsers in `~/.cache/ms-playwright`.
- **Auth & Tooling:** `git push` uses SSH. `coderabbit` signed out; `gh` not installed.
- **In-flight subagents (session 2):** web SPA (`web/*`), agent test suites (`crates/desqlo-agent/tests/{agent_core_tests,capture_input_tests}.rs`), in-process E2E (`crates/desqlo-agent/tests/e2e_relay_tests.rs`), README. If resuming after they died, check `git status` for their uncommitted files and finish/verify them.
- **Next steps:** merge subagent outputs → `cargo fmt --check && cargo clippy --workspace --all-targets -- -D warnings && cargo test --workspace` + `node --test tests/web/` → live run (server on 127.0.0.1:8090 + agent; Wayland portal consent dialog needs a human click) → Playwright E2E (0 external requests, login, pin, shell, files, desktop) → cloudflared quick tunnel → commit/push.
