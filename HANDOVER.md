# Desqlo Principal Handover

**Last Updated:** 2026-12-11 (session 2)
**Active Repo:** `/home/adarsh/Work/Desqlo` (worktree `/home/adarsh/Work/Desqlo/.worktrees/mvp`, branch `feat/desqlo-mvp`, remote `git@github.com:aadu999/Desqlo.git`)
**Spec:** [2026-12-11-desqlo-design.md](docs/superpowers/specs/2026-12-11-desqlo-design.md)
**Plan:** [2026-12-11-desqlo-mvp.md](docs/superpowers/plans/2026-12-11-desqlo-mvp.md)
**Wire protocol (source of truth for agent ↔ web):** [docs/protocol.md](docs/protocol.md)
**SDD Ledger:** `.superpowers/sdd/2026-12-11-desqlo-mvp/progress.md`

## Session 2 outcome (latest)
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
