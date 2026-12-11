# Desqlo MVP — Principal Adversarial Review Packet

**Baseline Reviewed:** `0a07c5d` (plus `desqlo-proto`, `desqlo-server`, `desqlo-agent`, `web/`)
**Hardening Commits:** `a663b74` (`fix(server): harden auth and relay`), `7e72a88` (`ci: add GitHub Actions workflow`), `3b889f6` (`fix(agent): harden agent`)
**Reviewer:** `@staff-adversarial-reviewer`

## Verified Clean
- Zero external CDN links, analytics/telemetry calls, or RustDesk dependencies (`rg -n -i 'rustdesk|unpkg|jsdelivr|googleapis|firebase' crates/ web/` -> 0 matches).
- E2EE transcript, HKDF domain separation (`desqlo-c2a` / `desqlo-a2c`), directional nonces, `0xE1` binary envelope framing, and `UnifiedKey` JSON serialization match between Rust, JS, and `docs/protocol.md` (verified by `desqlo-proto` unit tests and `tests/web/crypto_interop.test.mjs`).

## Findings Status

### HIGH
1. **HIGH-1 (RESOLVED in `a663b74`) — Step-up bypass via passkey management endpoints:**
   - `SteppedUpSession` extractor now guards `webauthn_register_start`, `webauthn_register_finish`, and `delete_passkey` (initial registration still works when `passkey_count == 0`). `web/app.js` calls `await ensureStepUp()` before passkey enroll/remove in Settings.
2. **HIGH-2 (PARTIAL FALSE CLAIM + RESOLVED in `3b889f6`) — macOS input/capture:**
   - Verified in `enigo-0.6.1/src/keycodes.rs`: `Key::ROption` and `Key::RCommand` exist under `#[cfg(target_os = "macos")]`.
   - Fixed: macOS `desqlo-agent run` now runs `main_thread::run` executor for main-thread HIToolbox safety, `DisplayGeometry` sanitizes non-finite/non-positive scale (`> 0.0`, else `1.0`), and `MacCapture` caches `Monitor` handles.
3. **HIGH-3 (RESOLVED in `a663b74`) — Relay non-blocking dispatch & slow viewer eviction:**
   - Replaced bounded channel `.await` in relay dispatch with `try_send`; slow/stalled viewers are evicted immediately with WebSocket `1013` and the agent receives `SessionClosed` without blocking.
4. **HIGH-4 (RESOLVED in `3b889f6`) — Agent session send & teardown:**
   - Teardown uses a `Drop` guard so aborting the dispatcher still stops the streamer, releases held keys/buttons, and detaches non-blocking shell termination. Outbound sends never hang after close/disconnect.

### MEDIUM
1. **MEDIUM-1 (RESOLVED in `a663b74`) — Relay session ID bounds & lifecycle:**
   - `validate_session_id` enforces length `1..=255`; duplicate `OpenSession` closes prior session before opening the new one; reused session IDs are policy-closed (`1008`); foreign/closed `RelayEnvelope` messages are dropped cleanly without re-adoption.
2. **MEDIUM-2 (RESOLVED in `a663b74`) — Auth CPU offload, ceremony cap, rate limiting, SQLite & Ed25519 hardening:**
   - Argon2id `verify_password` offloaded via `tokio::task::spawn_blocking` (with dummy hash timing equalization for unknown users), per-IP login rate limiter (`429 TOO_MANY_REQUESTS`), bounded `pending_ceremonies` (`RuntimeLimits.max_pending_ceremonies = 256`), single-owner transaction in `upsert_admin`, literal `SqliteConnectOptions::filename`, and `VerifyingKey` validation in `enroll_agent`.
3. **MEDIUM-3 (PARTIAL FALSE CLAIM + RESOLVED in `3b889f6`) — Agent file browser hardening:**
   - `DirEntry::metadata` uses `lstat` on Unix (reports symlinks properly; verified by `test_list_dir_reports_symlinks`).
   - FIFOs/sockets/devices are rejected non-blockingly with `not_a_file` (`docs/protocol.md` updated) and delete refuses `$HOME`, its ancestors, and `/` (`test_special_files_are_rejected_without_blocking`, `test_delete_refuses_home_ancestors_and_aliases`).
4. **MEDIUM-4 (RESOLVED in `3b889f6`) — Screen capture resilience:**
   - Invalid `display_idx` is clamped to primary/0 (`test_invalid_display_selection_is_clamped`); closed capture sessions immediately trigger `DesktopLost`; transient capture errors keep backend while persistent errors trigger background re-probe.

### LOW
1. **LOW-1 (RESOLVED in `3b889f6`) — Portal/PipeWire logical size fallback:** Falls back to frame pixels (`to_logical`) when stream logical size is absent or zero.
2. **LOW-2 (RESOLVED in `3b889f6`) — macOS monitor enumeration:** `MacCapture` caches `Monitor` handles across frames.
3. **LOW-3 (RESOLVED in `a663b74`) — Sliding step-up window & HTTPS cookie flag:** `origin_is_https` parses scheme case-insensitively (`Url::parse`); valid viewer WS connections slide `stepup_verified_at` forward via `refresh_stepup_grant` without reviving expired grants.
