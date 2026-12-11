# Desqlo Principal Handover

**Last Updated:** 2026-12-11 (session 2)
**Active Repo:** `/home/adarsh/Work/Desqlo` (worktree `/home/adarsh/Work/Desqlo/.worktrees/mvp`, branch `feat/desqlo-mvp`, remote `git@github.com:aadu999/Desqlo.git`)
**Spec:** [2026-12-11-desqlo-design.md](docs/superpowers/specs/2026-12-11-desqlo-design.md)
**Plan:** [2026-12-11-desqlo-mvp.md](docs/superpowers/plans/2026-12-11-desqlo-mvp.md)
**Wire protocol (source of truth for agent ↔ web):** [docs/protocol.md](docs/protocol.md)
**SDD Ledger:** `.superpowers/sdd/2026-12-11-desqlo-mvp/progress.md`

## Session 2 outcome (latest)
- Everything through Task 6 is committed and green: `cargo fmt`, `clippy -D warnings`, 27 Rust tests (incl. in-process server↔agent↔viewer E2EE test), 20 web Node tests, Playwright browser E2E (`tests/e2e/run.sh`, real server + headless agent + Chrome, 0 external requests).
- **Live desktop verified** on this host (GNOME 50 Wayland, 2 monitors) via `tests/e2e/live_desktop_check.mjs` against server `127.0.0.1:8090` + agent (`/tmp/opencode/live/`, admin pw `desqlo-test-pw`).
- **GNOME portal bug:** `xdg-desktop-portal-gnome 50.0-0ubuntu1` SEGVs after RemoteDesktop consent (reproduced with a pure Python client, `/tmp/opencode/portal_test.py`; crash in `/var/crash`). Workaround committed (`fbafe66`): on GNOME the agent uses Mutter's `org.gnome.Mutter.RemoteDesktop`/`ScreenCast` D-Bus API directly (no consent dialog, unattended); portal remains fallback (`DESQLO_WAYLAND_BACKEND=portal`).
- **External review:** `REVIEW_PACKET.md` (untracked, from another reviewer agent). Two claims verified false (enigo `ROption`/`RCommand` exist on macOS; `DirEntry::metadata` is lstat). Remaining findings being fixed by two subagents: server hardening (step-up on passkey mgmt, relay try_send/eviction, session-id hygiene, Argon2 in spawn_blocking, ceremony cap, login rate limit, sliding step-up) and agent hardening (macOS main-thread input, teardown Drop guard, FIFO rejection, display_idx validation, logical-size fallback, home-ancestor delete guard).
- **Cloudflare quick tunnel verified** (Task 7 step 2): enroll over `https://*.trycloudflare.com`, agent over `wss://`, browser login → fingerprint pin → E2EE (≈3.3 s) → shell + files, 0 external requests. Stack torn down afterwards.
- **Server hardening committed** (`a663b74`, 17/17 server tests) + CI workflow (`7e72a88`, authored by a concurrent writer).
- ⚠️ **Concurrent writer:** another agent session (likely the source of `REVIEW_PACKET.md` and `.github/`) edits this same worktree. Always `git status`/`git diff` before committing and only stage files you've reviewed.
- Not yet done: merge agent hardening subagent results, live input injection test (moves the real mouse — needs user OK), push/PR.

## Progress Status
- [x] **Task 1 (`desqlo-proto`)** — `0aab722`, `36ea971`. Later additions: binary `RelayEnvelope` frames `[0xE1][sid_len][sid][seq u64 BE][ct]` + packet kinds `STREAM_STOP=6`, `FRAME_END=7` (Screen), `SESSION_INFO=5` (Control) (`a70f525`); `SessionCipher::split()` into `SendCipher`/`RecvCipher` (`d7b2af1`).
- [x] **Task 2 (server auth/storage)** — `bca9707`.
- [x] **Task 3 (server relay + embedded SPA)** — `8085979`; server now emits/accepts binary envelopes (`a70f525`).
- [~] **Task 4 + 5 (`desqlo-agent`)** — code committed in `2e470ff`; builds and is clippy-clean with and without the `desktop` feature. Integration tests in progress (see below). Desktop capture not yet verified live on this host.
- [~] **Task 6 (`web/` SPA)** — being written by a subagent (files present but uncommitted); Node interop tests in `tests/web/`.
- [ ] **Task 7** — README (subagent drafting), full verification, Playwright E2E, Cloudflare tunnel test, PR.

## Agent architecture (crates/desqlo-agent/src)
- `config.rs` (0600 JSON at `~/.config/desqlo-agent/config.json`), `enroll.rs` (ureq POST `/api/agent/enroll`), `files.rs` (`FilesHandler`, ≤256 KiB chunks, structured `FILE_ERROR` codes), `shell.rs` (`ShellManager`, portable-pty, SIGHUP→SIGKILL on process group + reap), `tile_encoder.rs` (64×64 diff; ≤256 colors → lossless WebP else JPEG q80), `keymap.rs` (UnifiedKey → X11 keysym / enigo), `input.rs` (`InputBackend` trait, queue-based workers, `ReleaseAll`), `capture.rs` (`CaptureBackend`, `DesktopEnv`, `probe_desktop_backends[_with]`, `capabilities`), `session.rs` (`AgentRuntime`: WS auth, reconnect backoff, 25 s Ping, one active E2EE session, dispatcher task per session, screen streamer with ≤2 un-acked frames, desktop re-probe every 60 s via `systemctl --user show-environment`), `service.rs` (systemd user unit / launchd plist), `desktop/` (`portal.rs` Wayland RemoteDesktop+ScreenCast+PipeWire with persisted restore token; `x11.rs` x11rb GetImage + enigo; `macos.rs` xcap + enigo; `enigo_input.rs`).
- Design decision: **xcap is NOT used on Linux** (it pulls wayland/gbm/drm system libs). Linux uses the XDG portal (Wayland) or x11rb (X11).

## Key Context for Resuming Agents
- **Build env (IMPORTANT):** no sudo on this host. `-dev` packages for pipewire/spa/xkbcommon/dbus were extracted to `~/.local/share/desqlo-sysroot`. Before any cargo build of `desqlo-agent` run `source ~/.local/share/desqlo-sysroot/env.sh` (sets `PKG_CONFIG_PATH`, `LIBCLANG_PATH`). Without it, use `--no-default-features` (headless agent).
- **Interop vectors:** `/tmp/opencode/desqlo-vectors.txt` (generated from Rust; used by `tests/web/crypto_interop.test.mjs`). Regenerate via `/tmp/opencode/vec` cargo project if missing.
- **Host:** Ubuntu 26.04, GNOME 50 Wayland, Chrome 158 (WebCrypto X25519/Ed25519 OK), node 22, cloudflared at `/usr/local/bin/cloudflared`, Playwright browsers in `~/.cache/ms-playwright`.
- **Auth & Tooling:** `git push` uses SSH. `coderabbit` signed out; `gh` not installed.
- **In-flight subagents (session 2):** web SPA (`web/*`), agent test suites (`crates/desqlo-agent/tests/{agent_core_tests,capture_input_tests}.rs`), in-process E2E (`crates/desqlo-agent/tests/e2e_relay_tests.rs`), README. If resuming after they died, check `git status` for their uncommitted files and finish/verify them.
- **Next steps:** merge subagent outputs → `cargo fmt --check && cargo clippy --workspace --all-targets -- -D warnings && cargo test --workspace` + `node --test tests/web/` → live run (server on 127.0.0.1:8090 + agent; Wayland portal consent dialog needs a human click) → Playwright E2E (0 external requests, login, pin, shell, files, desktop) → cloudflared quick tunnel → commit/push.
