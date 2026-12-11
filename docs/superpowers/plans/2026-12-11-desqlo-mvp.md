# Desqlo MVP Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (recommended) or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** Build the Desqlo pure-Rust remote access workspace (`desqlo-proto`, `desqlo-server`, `desqlo-agent`, and embedded `web/` SPA) providing multi-desktop, multi-monitor GUI control, PTY shell, and chunked file browser over HTTPS/WSS (`443`) with Argon2id + optional YubiKey WebAuthn auth and browser-to-agent E2EE.

**Architecture:** `desqlo-server` runs an `axum` HTTPS/WSS gateway backed by SQLite (`sqlx`) and embeds `web/` via `rust-embed`, authenticating the owner via Argon2id password or `webauthn-rs` YubiKey and authenticating agents via Ed25519 challenge-response. Each `desqlo-agent` connects outbound to `/ws/agent`, performs an Ed25519-authenticated X25519 + HKDF-SHA256 + AES-256-GCM handshake directly with the browser (`WebCrypto`), and multiplexes dirty-tile desktop frames, keyboard/mouse input, `portable-pty` shell I/O, and chunked file operations through opaque encrypted envelopes.

**Tech Stack:** Rust (`rustc 1.98.1`), `axum 0.8`, `tokio 1`, `tokio-tungstenite 0.26`, `sqlx 0.8` (SQLite), `webauthn-rs 0.6`, `argon2 0.6`, `ed25519-dalek 3`, `x25519-dalek 3`, `aes-gcm 0.11`, `hkdf 0.13`, `sha2`, `rust-embed 8`, `portable-pty 0.9`, `xcap 0.10`, `enigo 0.6`, `image`, `webp`, vanilla ES modules + `WebCrypto`.

**Spec:** `docs/superpowers/specs/2026-12-11-desqlo-design.md`

---

## Global Constraints

- **Zero third-party / RustDesk dependency:** No `rustdesk` binaries, libraries, CDNs, analytics, or external network calls anywhere in `crates/` or `web/`.
- **Single-port (`443`) WSS transport:** Both `desqlo-agent` (`/ws/agent`) and browser viewers (`/ws/viewer/:device_id`) communicate over WebSockets on port `443` with `<= 256 KB` file chunks and 25-second keepalive pings for Cloudflare Tunnel compatibility.
- **Auth & YubiKey policy:** Single-owner Argon2id password + optional YubiKey WebAuthn (`UserVerificationPolicy::Preferred`); optional per-session step-up (`DESQLO_REQUIRE_STEPUP`) with 5-minute reconnect grace window when at least one YubiKey is enrolled; `DESQLO_RP_ID` and `DESQLO_RP_ORIGIN` runtime-configurable.
- **E2EE & Key Trust:** Browser and agent derive directional AES-256-GCM keys via X25519 + Ed25519-signed handshake + HKDF-SHA256; `desqlo-agent enroll` prints the Ed25519 SHA-256 fingerprint; new browsers show and pin it in `localStorage` and hard-block on mismatch until explicitly reset.
- **Agent lifecycle & concurrency:** Unlocked user-session GUI (`systemd --user` on Linux, `launchd` LaunchAgent on macOS) with graceful headless/locked fallback (`capabilities = ["shell", "files"]`); single active Desktop viewer per agent (newest takeover replaces stale tab).
- **Cross-platform:** Linux (`ubuntu:GNOME` Wayland + X11) built and verified directly here; macOS (`#[cfg(target_os = "macos")]`) included cleanly for MacBook compilation.

## Review Focus

1. **Replay, out-of-order, or cross-direction ciphertext injection:** `EncryptedEnvelope` must enforce strictly increasing `seq` per direction and separate `c2a`/`a2c` keys so replayed or reflected frames fail decryption (`Test: test_replay_and_direction_isolation`).
2. **Oversized file chunks (> 256 KB) or invalid/non-canonical paths in `desqlo-agent`:** File handler must reject chunks > 262,144 bytes and return structured errors for missing/unwritable paths without panicking (`Test: test_file_chunk_limit_and_error_paths`).
3. **Headless or locked-display startup on Linux:** When `CaptureBackend` cannot open a display or portal session, `desqlo-agent` must stay running with `capabilities = ["shell", "files"]` (`Test: test_headless_fallback_capabilities`).
4. **Concurrent Desktop viewer takeover & PTY cleanup:** When a second viewer connects to `/ws/viewer/:id`, the server closes the first viewer cleanly and the agent tears down old desktop state without leaking PTY child processes (`Test: test_viewer_takeover_and_pty_cleanup`).
5. **Unauthenticated or missing-step-up `/ws/viewer/:id` upgrade & password fallback when no YubiKey is enrolled:** Missing session cookie returns `401`, missing step-up (when YubiKey enrolled and `DESQLO_REQUIRE_STEPUP=true`) returns `403`, and password-only login works when zero YubiKeys are enrolled (`Test: test_auth_gating_and_optional_yubikey`).

---

## File Structure

- `Cargo.toml` — Workspace manifest and shared dependency pins.
- `crates/desqlo-proto/Cargo.toml`, `src/lib.rs`, `src/keys.rs`, `src/wire.rs`, `src/crypto.rs` — `UnifiedKey`, binary frame codec (`[channel:u8, kind:u8, json_len:u32 BE, json, raw_bytes]`), Ed25519 fingerprint helper, X25519+HKDF+AES-256-GCM `SessionCipher`.
- `crates/desqlo-server/Cargo.toml`, `src/main.rs`, `src/cli.rs`, `src/db.rs`, `src/auth.rs`, `src/relay.rs`, `tests/server_integration.rs` — CLI (`init-admin`, `add-device`, `serve`), SQLite persistence, Argon2id + `webauthn-rs` auth & step-up, agent Ed25519 auth + viewer relay, `rust-embed` static SPA.
- `crates/desqlo-agent/Cargo.toml`, `src/main.rs`, `src/config.rs`, `src/enroll.rs`, `src/session.rs`, `src/shell.rs`, `src/files.rs`, `src/tile_encoder.rs`, `src/capture.rs`, `src/input.rs`, `src/service.rs`, `tests/agent_integration.rs` — Agent CLI (`enroll`, `run`, `install-service`), E2EE session multiplexer, `portable-pty` shell, chunked file ops, `64x64` WebP/JPEG dirty-tile encoder, Linux/macOS capture & input backends, service installer.
- `web/index.html`, `web/styles.css`, `web/protocol.js`, `web/crypto.js`, `web/desktop.js`, `web/terminal.js`, `web/files.js`, `web/app.js` — Zero-CDN browser SPA.

---

### Task 1: Cargo Workspace & `desqlo-proto` (Wire Framing + E2EE Crypto)

**Files:**
- Create: `Cargo.toml`
- Create: `crates/desqlo-proto/Cargo.toml`
- Create: `crates/desqlo-proto/src/lib.rs`
- Create: `crates/desqlo-proto/src/keys.rs`
- Create: `crates/desqlo-proto/src/wire.rs`
- Create: `crates/desqlo-proto/src/crypto.rs`

**Interfaces:**
- Produces:
  - `UnifiedKey` enum (`serde` + string variants: `Return`, `NumpadEnter`, `Space`, `Tab`, `Backspace`, `Escape`, `Delete`, `Insert`, `Home`, `End`, `PageUp`, `PageDown`, `UpArrow`, `DownArrow`, `LeftArrow`, `RightArrow`, `CapsLock`, `Apps`, `F1..F12`, `Control`, `RControl`, `Shift`, `RShift`, `Alt`, `RAlt`, `Meta`, `RWin`, `Char(char)`)
  - `Channel` (`Screen = 1`, `Input = 2`, `Shell = 3`, `Files = 4`, `Control = 5`)
  - `FramePacket { channel: Channel, kind: u8, meta_json: Vec<u8>, payload: Vec<u8> }` with `encode_packet(&self) -> Vec<u8>` and `decode_packet(bytes: &[u8]) -> Result<FramePacket, ProtoError>`
  - `MAX_FILE_CHUNK_BYTES: usize = 262_144`
  - `SessionCipher::new_initiator(...)` / `SessionCipher::new_responder(...)` -> `encrypt(&mut self, plaintext: &[u8]) -> Result<EncryptedEnvelope, ProtoError>` / `decrypt(&mut self, env: &EncryptedEnvelope) -> Result<Vec<u8>, ProtoError>`
  - `ed25519_fingerprint(pk: &[u8; 32]) -> String` and `sign_handshake` / `verify_handshake`

- [ ] **Step 1: Initialize workspace manifests and write failing unit tests in `crates/desqlo-proto/src/crypto.rs` and `wire.rs`**

Tests to include:
- `test_packet_roundtrip_preserves_binary_payload`: encodes a `TileUpdate` packet with JSON metadata and binary payload bytes, decodes it, asserts exact match.
- `test_replay_and_direction_isolation`: completes X25519 + Ed25519 handshake between initiator (`ClientToAgent`) and responder (`AgentToClient`), encrypts two messages, verifies decryption in order, asserts replaying `seq=0` returns `Err(ProtoError::Replay)`, and asserts initiator cannot decrypt its own ciphertext (`Err(ProtoError::Crypto)`).
- `test_tampered_ed25519_signature_rejected`: flips 1 byte in handshake signature and asserts `verify_handshake` returns `Err`.

- [ ] **Step 2: Run `cargo test -p desqlo-proto` to confirm compile/test failure**

Run: `cargo test -p desqlo-proto`
Expected: FAIL (unimplemented stubs / missing functions).

- [ ] **Step 3: Implement `keys.rs`, `wire.rs`, `crypto.rs`, and `lib.rs`**

Wire format: `[channel: u8][kind: u8][meta_len: u32 BE][meta_json][payload]`.
E2EE: `HKDF-SHA256` with `salt = session_nonce` deriving two 32-byte keys (`"desqlo-c2a"`, `"desqlo-a2c"`). Deterministic 96-bit AES-256-GCM nonce: `[direction_byte, 0, 0, 0, seq_u64_be(8 bytes)]`. Handshake transcript: `b"desqlo-e2ee-v1" || session_id_bytes || viewer_eph_pk || agent_eph_pk || session_nonce`.

- [ ] **Step 4: Run `cargo test -p desqlo-proto` to verify all pass**

Run: `cargo test -p desqlo-proto`
Expected: PASS (3+ tests green).

- [ ] **Step 5: Commit**

```bash
git add Cargo.toml crates/desqlo-proto
git commit -m "feat(proto): add binary framing, unified keys, and X25519/AES-GCM E2EE"
```

---

### Task 2: `desqlo-server` Storage, Auth & Optional YubiKey WebAuthn

**Files:**
- Create: `crates/desqlo-server/Cargo.toml`
- Create: `crates/desqlo-server/src/db.rs`
- Create: `crates/desqlo-server/src/auth.rs`
- Create: `crates/desqlo-server/src/cli.rs`
- Create: `crates/desqlo-server/tests/auth_tests.rs`

**Interfaces:**
- Consumes: `desqlo_proto::ed25519_fingerprint`
- Produces:
  - `Database::open(path: &Path) -> Result<Database>` with tables: `admin_users`, `passkeys`, `sessions`, `devices`, `enroll_tokens`
  - `ServerConfig { listen_addr, db_path, rp_id, rp_origin, require_stepup: bool }`
  - `build_auth_router(state: AppState) -> Router` with:
    - `POST /api/auth/login/password`
    - `POST /api/auth/webauthn/login/start` & `/finish`
    - `POST /api/auth/webauthn/register/start` & `/finish` (authenticated)
    - `POST /api/auth/stepup/start` & `/finish` (authenticated)
    - `GET /api/auth/me`, `POST /api/auth/logout`, `GET /api/passkeys`, `DELETE /api/passkeys/:id`
    - `POST /api/agent/enroll`, `GET /api/devices` (authenticated)
  - `require_session` extractor + `verify_stepup_grant(state, session_id) -> bool`

- [ ] **Step 1: Write failing tests in `crates/desqlo-server/tests/auth_tests.rs`**

Tests to include:
- `test_auth_gating_and_optional_yubikey`:
  - `GET /api/devices` without cookie returns `401 Unauthorized`.
  - With Argon2id admin initialized and zero YubiKeys enrolled, `POST /api/auth/login/password` returns `200` + `HttpOnly; SameSite=Strict` session cookie, and `GET /api/devices` returns `200`.
  - When `require_stepup = true` and a passkey row exists in SQLite, `verify_stepup_grant` returns `false` until step-up timestamp is set (valid for 300s).
- `test_device_enrollment_token_single_use`:
  - Creating an enrollment token via `db.create_enroll_token("laptop")`, calling `POST /api/agent/enroll` registers the device + Ed25519 public key and returns `device_id`. Reusing the same token returns `401/400`.

- [ ] **Step 2: Run `cargo test -p desqlo-server --test auth_tests` to verify failure**

Expected: FAIL.

- [ ] **Step 3: Implement `db.rs`, `auth.rs`, `cli.rs` (`init-admin`, `add-device`, `serve`)**

Use `sqlx::SqlitePool` (`create_if_missing(true)`), `argon2` (`Argon2::default()`), `webauthn_rs::WebauthnBuilder` (`UserVerificationPolicy::Preferred`), and in-memory `DashMap<String, PendingCeremony>` for transient WebAuthn challenge state bound to the session/request token.

- [ ] **Step 4: Run `cargo test -p desqlo-server --test auth_tests` to verify pass**

Expected: PASS.

- [ ] **Step 5: Commit**

```bash
git add crates/desqlo-server
git commit -m "feat(server): add SQLite store, Argon2id + optional YubiKey WebAuthn, and device enrollment"
```

---

### Task 3: `desqlo-server` Agent/Viewer WebSocket Relay & Embedded Web Assets

**Files:**
- Create: `crates/desqlo-server/src/relay.rs`
- Create: `crates/desqlo-server/src/main.rs`
- Create: `web/index.html` (minimal placeholder embedded by `rust-embed`, replaced in Task 6)
- Create: `crates/desqlo-server/tests/relay_tests.rs`

**Interfaces:**
- Consumes: `desqlo_proto::RelayWireMsg` (`AgentAuthChallenge`, `AgentAuthResponse`, `AgentStatusUpdate`, `OpenSession`, `RelayEnvelope`, `SessionClosed`, `TakeoverNotice`), `auth::require_session`, `auth::verify_stepup_grant`
- Produces:
  - `GET /ws/agent` (Ed25519 challenge-response auth; marks device online; routes session frames)
  - `GET /ws/viewer/:device_id` (requires valid session cookie + step-up grant if YubiKey enrolled & `require_stepup=true`; enforces single active viewer takeover per `device_id`)
  - `build_app_router(state: AppState) -> Router` (combines auth routes, WS routes, and `rust-embed` static fallback serving `web/`)

- [ ] **Step 1: Write failing integration test in `crates/desqlo-server/tests/relay_tests.rs`**

Tests to include:
- `test_agent_auth_and_opaque_relay_and_takeover`:
  - Spawns `axum` test server on ephemeral `127.0.0.1:0`.
  - Connects mock agent to `/ws/agent` with wrong Ed25519 signature -> server closes socket.
  - Connects mock agent with valid Ed25519 signature -> `GET /api/devices` shows `online: true`.
  - Connects unauthenticated viewer to `/ws/viewer/:id` -> returns `401`.
  - Connects authenticated Viewer A -> sends binary `EncryptedEnvelope` -> mock agent receives it untouched and echoes an envelope back -> Viewer A receives it.
  - Connects authenticated Viewer B to same `device_id` -> Viewer A receives `TakeoverNotice` and is closed (`test_viewer_takeover_and_pty_cleanup` server side).

- [ ] **Step 2: Run `cargo test -p desqlo-server --test relay_tests` to verify failure**

Expected: FAIL.

- [ ] **Step 3: Implement `relay.rs`, `main.rs`, and minimal `web/index.html`**

Store live agents in `DashMap<String, AgentConnection>` with per-device `active_viewer: Option<(Uuid, mpsc::Sender<RelayToViewer>)>` so a new viewer replaces the previous sender cleanly and closes the stale socket.

- [ ] **Step 4: Run `cargo test -p desqlo-server` to verify all server tests pass**

Expected: PASS.

- [ ] **Step 5: Commit**

```bash
git add crates/desqlo-server web/index.html
git commit -m "feat(server): add Ed25519 agent WS auth, viewer E2EE relay, and takeover handling"
```

---

### Task 4: `desqlo-agent` Core, Enrollment, PTY Shell & Chunked File Browser

**Files:**
- Create: `crates/desqlo-agent/Cargo.toml`
- Create: `crates/desqlo-agent/src/config.rs`
- Create: `crates/desqlo-agent/src/enroll.rs`
- Create: `crates/desqlo-agent/src/shell.rs`
- Create: `crates/desqlo-agent/src/files.rs`
- Create: `crates/desqlo-agent/src/session.rs`
- Create: `crates/desqlo-agent/tests/agent_core_tests.rs`

**Interfaces:**
- Consumes: `desqlo_proto::{SessionCipher, FramePacket, Channel, MAX_FILE_CHUNK_BYTES, ...}`
- Produces:
  - `AgentConfig` (`server_url`, `device_id`, `ed25519_sk_b64`, `ed25519_pk_b64`, `wayland_restore_token: Option<String>`) saved at `0600`
  - `enroll_agent(server_http_url, token, label) -> Result<AgentConfig>` (prints Ed25519 SHA-256 fingerprint)
  - `ShellManager::open(id, cols, rows, tx)`, `write(id, data)`, `resize(id, cols, rows)`, `close(id)`, `close_all()`
  - `FilesHandler::handle(msg) -> FramePacket` (`ListDir`, `ReadChunk`, `WriteChunk`, `Mkdir`, `Delete`, `Rename`)
  - `AgentSession` (manages E2EE handshake, `SessionCipher`, dispatches `Screen`/`Input`/`Shell`/`Files` channels, sends 25s keepalives)

- [ ] **Step 1: Write failing tests in `crates/desqlo-agent/tests/agent_core_tests.rs`**

Tests to include:
- `test_file_chunk_limit_and_error_paths`:
  - Writes a file in two 128 KB chunks via `FilesHandler`, reads it back via `ReadChunk`, asserts byte equality + SHA-256 match, creates/renames/deletes directory.
  - Sends a `WriteChunk` > `MAX_FILE_CHUNK_BYTES` (262,145 bytes) and asserts structured `FileError` (not panic).
  - Lists a nonexistent path and asserts structured `FileError`.
- `test_pty_shell_roundtrip_and_cleanup` (part of `test_viewer_takeover_and_pty_cleanup`):
  - Opens a `portable-pty` shell, writes `echo DESQLO_PTY_OK\n`, reads output containing `DESQLO_PTY_OK`, resizes PTY, then calls `close_all()` and asserts the child process exits.

- [ ] **Step 2: Run `cargo test -p desqlo-agent --test agent_core_tests` to verify failure**

Expected: FAIL.

- [ ] **Step 3: Implement `config.rs`, `enroll.rs`, `shell.rs`, `files.rs`, `session.rs`**

Ensure `FilesHandler` enforces `data.len() <= MAX_FILE_CHUNK_BYTES` and canonicalizes/validates paths safely. Ensure `ShellManager::close_all()` kills and reaps PTY children on session close/takeover.

- [ ] **Step 4: Run `cargo test -p desqlo-agent --test agent_core_tests` to verify pass**

Expected: PASS.

- [ ] **Step 5: Commit**

```bash
git add crates/desqlo-agent
git commit -m "feat(agent): add Ed25519 enrollment, E2EE session, PTY shell, and chunked files"
```

---

### Task 5: `desqlo-agent` Multi-Monitor Capture, Dirty-Tile Encoder, Input & Service Installer

**Files:**
- Create: `crates/desqlo-agent/src/tile_encoder.rs`
- Create: `crates/desqlo-agent/src/capture.rs`
- Create: `crates/desqlo-agent/src/input.rs`
- Create: `crates/desqlo-agent/src/service.rs`
- Create: `crates/desqlo-agent/src/main.rs`
- Create: `crates/desqlo-agent/tests/capture_input_tests.rs`

**Interfaces:**
- Consumes: `desqlo_proto::{UnifiedKey, DisplayInfo, TileEncoding}`, `AgentSession`
- Produces:
  - `TileEncoder::new(tile_size: u32)` -> `encode_diff(&mut self, display_idx: u32, w: u32, h: u32, rgba: &[u8]) -> Vec<EncodedTile>`, `reset(&mut self)`
  - `trait CaptureBackend: Send`: `displays(&self) -> Vec<DisplayInfo>`, `capture(&mut self, display_idx: u32) -> Result<RawFrame>`
  - `trait InputBackend: Send`: `move_mouse(display_idx, x, y)`, `mouse_button(button, down)`, `mouse_wheel(dx, dy)`, `key_event(key: UnifiedKey, down: bool, modifiers)`
  - `probe_desktop_backends(config: &mut AgentConfig) -> Option<(Box<dyn CaptureBackend>, Box<dyn InputBackend>)>` (returns `None` cleanly on headless/locked sessions so agent advertises `["shell", "files"]`)
  - `install_user_service(bin_path: &Path) -> Result<PathBuf>` (`systemd --user` unit on Linux, `launchd` plist on macOS)

- [ ] **Step 1: Write failing tests in `crates/desqlo-agent/tests/capture_input_tests.rs`**

Tests to include:
- `test_dirty_tile_encoder_minimal_diff`:
  - Feeds a 256×256 solid RGBA frame -> emits all 16 `64x64` tiles (full frame).
  - Feeds identical frame -> emits 0 tiles.
  - Mutates a 10×10 pixel block inside tile `(1, 2)` -> emits exactly 1 tile at `(64, 128)`.
  - Calls `reset()` (simulating `SelectDisplay`) -> next frame emits all tiles again.
- `test_headless_fallback_capabilities`:
  - Probes desktop backends with `DISPLAY=""` and `WAYLAND_DISPLAY=""` (mock/env-isolated) -> returns `None` and agent capability builder produces `["shell", "files"]`.
- `test_unified_key_mapping`:
  - Verifies `UnifiedKey::Return`, `UpArrow`, `Space`, `NumpadEnter`, `RControl`, `Char('a')` map without panic to backend key enums.

- [ ] **Step 2: Run `cargo test -p desqlo-agent --test capture_input_tests` to verify failure**

Expected: FAIL.

- [ ] **Step 3: Implement `tile_encoder.rs`, `capture.rs`, `input.rs`, `service.rs`, `main.rs`**

Check `libpipewire-0.3-dev` / `ashpd` vs `xcap` on Linux Wayland: use `ashpd` (`RemoteDesktop` + `ScreenCast` with `restore_token` saved in `AgentConfig`) + `enigo` (`libei_tokio` on Wayland, `x11rb` on X11) and `xcap` + `enigo` under `#[cfg(target_os = "macos")]` and X11. *(If `libpipewire-0.3-dev` is missing on Ubuntu, install it via `apt` or verify `xcap`'s Wayland capture compiles cleanly without extra C headers.)*

- [ ] **Step 4: Run `cargo test --workspace` to verify all Rust unit & integration tests pass**

Expected: PASS.

- [ ] **Step 5: Commit**

```bash
git add crates/desqlo-agent
git commit -m "feat(agent): add multi-monitor dirty-tile capture, full keyboard/mouse, and service installer"
```

---

### Task 6: Zero-CDN Web Client (`web/` — Auth, E2EE WebCrypto, Desktop, Shell, Files)

**Files:**
- Create: `web/styles.css`
- Create: `web/protocol.js`
- Create: `web/crypto.js`
- Create: `web/desktop.js`
- Create: `web/terminal.js`
- Create: `web/files.js`
- Create: `web/app.js`
- Modify: `web/index.html`

**Interfaces:**
- Consumes: `desqlo-server` HTTP + `/ws/viewer/:device_id` binary envelope API matching `desqlo-proto`
- Produces: Complete zero-CDN SPA with:
  - Password + optional YubiKey WebAuthn login/enrollment/step-up (`navigator.credentials.create/get`)
  - Devices dashboard with Ed25519 fingerprint display, `localStorage` pinning, and hard-block mismatch banner + explicit reset action
  - **Desktop tab:** `<canvas>` dirty-tile `createImageBitmap` renderer, `Monitor 1..N` switcher, Fullscreen, Clipboard, full keyboard (`Enter`->`Return`, arrows, modifiers, `NumpadEnter`, shortcuts) + scaled mouse/wheel
  - **Shell tab:** Local VT100/ANSI terminal renderer (`CSI` cursor/color handling, resize, copy/paste, Ctrl keys)
  - **Files tab:** Breadcrumb directory listing, chunked (`<= 256 KB`) upload/download, mkdir, rename, delete

- [ ] **Step 1: Implement `web/protocol.js` and `web/crypto.js` (matching `desqlo-proto` byte-for-byte)**

Verify X25519 + Ed25519 + HKDF-SHA256 + AES-256-GCM compatibility in browser `crypto.subtle` (or a tiny zero-dependency pure-JS Ed25519/X25519 fallback only if needed—modern Chromium/Firefox/Safari support Ed25519 & X25519 in WebCrypto!).

- [ ] **Step 2: Implement `web/desktop.js`, `web/terminal.js`, `web/files.js`, `web/app.js`, `web/styles.css`, `web/index.html`**

Rebuild `desqlo-server` (`cargo build -p desqlo-server`) so `rust-embed` picks up updated `web/`.

- [ ] **Step 3: Write and run Playwright end-to-end verification**

Start `desqlo-server` on `127.0.0.1:8090` (`DESQLO_RP_ID=localhost`, `DESQLO_RP_ORIGIN=http://localhost:8090`) and `desqlo-agent` in foreground, open `http://localhost:8090/` in Playwright:
- Assert **0 external requests** outside `http://localhost:8090`.
- Sign in with admin password, verify device appears online with Ed25519 fingerprint.
- Connect to device, accept fingerprint pin, verify E2EE handshake completes.
- Open **Shell** tab, run `echo DESQLO_E2EE_OK`, assert output appears.
- Open **Files** tab, list directory, upload a test file, download it back, assert identical contents.
- Open **Desktop** tab (if GUI session active), verify canvas renders and `Enter` key maps to `UnifiedKey::Return`.

- [ ] **Step 4: Commit**

```bash
git add web crates/desqlo-server
git commit -m "feat(web): add zero-CDN E2EE SPA with YubiKey auth, desktop, shell, and files"
```

---

### Task 7: Full Workspace Verification, Documentation & Cloudflare Tunnel Wiring

**Files:**
- Modify: `README.md`

**Interfaces:**
- Produces: Complete build, install, Cloudflare Tunnel (`dv.adarsh.one` & `trycloudflare.com`), Linux `systemd --user`, and MacBook build/install instructions in `README.md`.

- [ ] **Step 1: Run full Rust check, test, and clippy suite**

Run: `cargo fmt --check && cargo clippy --workspace --all-targets -- -D warnings && cargo test --workspace`
Expected: 0 warnings, all tests pass.

- [ ] **Step 2: Test live behind `cloudflared` quick tunnel**

Point `cloudflared tunnel --url http://127.0.0.1:8090`, configure `DESQLO_RP_ID` + `DESQLO_RP_ORIGIN` to the tunnel URL, connect `desqlo-agent` over `wss://<tunnel>/ws/agent`, and verify browser login + E2EE Shell/Files/Desktop over `https://<tunnel>/`.

- [ ] **Step 3: Update `README.md`, commit, and push to `origin/main`**

```bash
git add README.md
git commit -m "docs: add Desqlo build, YubiKey, and Cloudflare Tunnel setup guide"
git push
```
