# Desqlo — Secured Multi-Desktop Remote Access Design

**Date:** 2026-12-11  
**Repository:** `/home/adarsh/Work/Desqlo` (`git@github.com:aadu999/Desqlo.git`)  
**Status:** Ready for Approval

---

## 1. Intent & Why

**Desqlo** is a 100% self-hosted, zero-third-party remote access platform written in Rust. It provides a single HTTPS/WSS (`443`) web gateway suitable for Cloudflare Tunnel (`dv.adarsh.one` or `trycloudflare.com`), allowing a single owner to access multiple Linux and macOS desktops (with multi-monitor switching and full keyboard/mouse input), interactive PTY shells, and a chunked file browser from any modern web browser—without any RustDesk dependency or external network calls.

---

## 2. Goals, Non-Goals, and Anti-Goals

### Goals
- **Zero third-party / RustDesk dependency:** All server, desktop agent, and browser assets are self-contained inside `Desqlo`.
- **Single-port (`443`) Cloudflare Tunnel support:** Both desktop agents and browser viewers communicate over WebSockets (`wss://`), requiring zero open router ports.
- **Multi-desktop management:** Register multiple Linux and macOS machines (`desqlo-agent`) to `desqlo-server` and switch between them from a unified web dashboard.
- **Multi-monitor & full keyboard/mouse:** Enumerate all monitors on each desktop, switch active display live, and faithfully transmit full keyboard (`Enter`/`Return`, arrows, function keys, modifiers, shortcuts) and mouse/wheel input.
- **Integrated Web Shell & File Browser:** Interactive PTY terminal (`$SHELL`) and chunked file manager (list, upload, download, mkdir, rename, delete) inside the same authenticated session.
- **Defense-in-depth security:**
  - Single-owner admin login via **Argon2id password** and/or **optional YubiKey WebAuthn (FIDO2)** (`webauthn-rs`).
  - Device authentication via per-device **Ed25519 keypairs** (challenge-response on `/ws/agent`).
  - **End-to-End Encryption (E2EE):** Ephemeral **X25519** key exchange signed by the agent's Ed25519 identity key, deriving directional **AES-256-GCM** keys via **HKDF-SHA256** between browser WebCrypto and `desqlo-agent`, so neither Cloudflare nor `desqlo-server` can read screen pixels, keystrokes, shell I/O, or files.
  - **Out-of-band fingerprint verification + browser pinning:** `desqlo-agent enroll` prints the device's Ed25519 SHA-256 fingerprint; a brand-new browser displays it for confirmation on first connect, pins it in `localStorage`, and hard-blocks on unexpected key mismatch until explicitly reset.

### Non-Goals
- 60 FPS video/gaming streaming (dirty-tile WebP/JPEG targets crisp desktop, terminal, browser, and IDE work).
- Windows agent implementation in v1 (traits remain clean for future addition).
- GUI control of OS login/lock screens (GDM / macOS LoginWindow); v1 controls unlocked logged-in GUI sessions and degrades cleanly to **Shell + Files** when headless or locked.
- Multi-tenant user accounts or per-user ACLs.

### Anti-Goals
- Outbound calls to any external CDN, analytics, or third-party service.
- Unauthenticated WebSocket upgrades on `/ws/agent` or `/ws/viewer`.
- Silent acceptance of changed device Ed25519 keys.

---

## 3. Approaches Considered

1. **Wrap RustDesk client/server with a custom Rust WebAuthn gateway:** Reuses RustDesk's codecs and Wayland/macOS capture, but keeps RustDesk dependency and split TCP/UDP + WS port requirements. Rejected per requirement for zero RustDesk dependency.
2. **RustDesk OSS + V2 API shim:** Coupled to RustDesk's compiled Flutter frontend and binaries. Rejected for the same reason.
3. **Chosen — Pure Rust Workspace (`desqlo-proto`, `desqlo-server`, `desqlo-agent`, `web/`):** Full control over protocol, E2EE, optional YubiKey WebAuthn + password auth, outbound-only `wss://` (`443`), PTY shell, file browser, and Linux + macOS agent backends.

---

## 4. Architecture & Components

```text
Desqlo/
├── Cargo.toml                  # Workspace: desqlo-proto, desqlo-server, desqlo-agent
├── crates/
│   ├── desqlo-proto/           # Wire protocol, UnifiedKey enum, E2EE crypto helpers
│   ├── desqlo-server/          # Axum gateway, Argon2 + WebAuthn auth, SQLite, relay
│   └── desqlo-agent/           # Installable Linux/macOS daemon (GUI, PTY, Files)
├── web/                        # Zero-CDN HTML/CSS/JS SPA (embedded via rust-embed)
└── docs/superpowers/specs/     # Design specs
```

### 4.1 `desqlo-proto` (Protocol & E2EE)
- **Framing:** Compact versioned binary framing (`postcard`) for high-frequency streams (`TileFrame`, `MouseEvent`, `KeyEvent`, `ShellData`, `FileChunk`).
- **E2EE Session Handshake:**
  1. Browser generates ephemeral X25519 keypair (`viewer_eph_pk`) + 16-byte `session_nonce` and sends them to the agent.
  2. Agent generates ephemeral X25519 keypair (`agent_eph_pk`), signs `("desqlo-e2ee-v1" || session_id || viewer_eph_pk || agent_eph_pk || session_nonce)` with its long-term **Ed25519** private key, and replies with `(agent_eph_pk, signature)`.
  3. Browser verifies `signature` against the device's **Ed25519 public key** (displayed as a short fingerprint on first connect in a new browser, then pinned in `localStorage` with hard-block on mismatch).
  4. Both compute `X25519` shared secret and derive directional **AES-256-GCM** keys (`c2a_key`, `a2c_key`) via **HKDF-SHA256**.
  5. All subsequent messages travel inside `EncryptedEnvelope { seq: u64, ciphertext: Vec<u8> }` using deterministic directional 96-bit nonces and strict monotonic `seq` replay rejection.

### 4.2 `desqlo-server` (Gateway, Auth & Relay)
- **Stack:** `axum`, `tokio`, `sqlx` (SQLite), `rust-embed` (bundles `web/` into the binary), listening on `127.0.0.1:8090` (configurable) behind `cloudflared`.
- **Single-Owner Auth (Password + Optional YubiKey):**
  - `desqlo-server init-admin` sets the owner username + **Argon2id** password hash in SQLite.
  - Once signed in (via password or an already-enrolled key), the owner can enroll one or more **YubiKeys** in Settings (`webauthn-rs`, `UserVerificationPolicy::Preferred` so both touch-only and PIN-enabled keys work).
  - Config flags: `DESQLO_RP_ID`, `DESQLO_RP_ORIGIN`, `DESQLO_REQUIRE_STEPUP` (optional; when `true` and ≥1 YubiKey is enrolled, connecting to a desktop prompts a YubiKey touch with a 5-minute sliding grace window so brief Cloudflare WebSocket reconnects don't re-prompt).
  - Signed `HttpOnly`, `SameSite=Strict`, `Secure` (on HTTPS) session cookies gate all `/api/*` and `/ws/viewer/*` routes.
- **Agent Registration & Relay:**
  - `desqlo-server add-device <label>` creates a single-use enrollment token (`DESQLO_ENROLL_...`).
  - `desqlo-agent` connects outbound to `/ws/agent` and completes a 32-byte Ed25519 challenge-response before becoming online.
  - `desqlo-server` maintains active agent connections and routes opaque `EncryptedEnvelope` frames between `/ws/viewer/:device_id` and the agent's multiplexed `session_id`.

### 4.3 `desqlo-agent` (Linux & macOS Daemon)
- **CLI & Service Installation:**
  - `desqlo-agent enroll --server <wss-url> --token <tok>` — generates Ed25519 keypair in `~/.config/desqlo-agent/`, enrolls with server, and prints the device's **Ed25519 SHA-256 fingerprint** for out-of-band verification.
  - `desqlo-agent run` — foreground daemon (used on first GNOME Wayland launch to accept the portal consent dialog and save `restore_token`).
  - `desqlo-agent install-service` — installs & enables a `systemd --user` unit on Linux or a `launchd` LaunchAgent plist on macOS.
- **Graceful GUI vs. Headless Mode:**
  - On startup, probes display/input backends. If GUI capture/input is available, advertises `capabilities = ["desktop", "shell", "files"]`; if running headless or on a locked screen, continues running with `capabilities = ["shell", "files"]` instead of failing.
- **Platform Backends:**
  - **Linux Wayland (`XDG_SESSION_TYPE=wayland`):** `ashpd` (`ScreenCast` + `RemoteDesktop`) + PipeWire frame capture, persisting `restore_token` locally. *(Host note: requires `libpipewire-0.3-dev` on Ubuntu build host.)*
  - **Linux X11 (`XDG_SESSION_TYPE=x11`):** `xcap` (`Monitor::all()`) + `enigo`.
  - **macOS (`#[cfg(target_os = "macos")]`):** `xcap` (CoreGraphics `Monitor::all()`) + `enigo` (implemented cleanly to compile & test on the user's MacBook, prompting for macOS Screen Recording & Accessibility permissions).
- **Concurrency Policy:** Single active **Desktop** viewer per agent (new viewer takeover cleanly notifies and replaces any stale desktop session), while **Shell** and **Files** streams remain cleanly scoped to the active E2EE session.
- **Streaming, Shell & Files:**
  - **Desktop:** `64x64` dirty-tile hashing over active monitor, WebP/JPEG tile encoding, adaptive FPS backpressure, `SelectDisplay(idx)` monitor switching, and 25s keepalives for Cloudflare Tunnel stability.
  - **Shell:** `portable-pty` login shell (`$SHELL`), `TIOCSWINSZ` resize, binary stdin/stdout chunks.
  - **Files:** Path-normalized directory listing + chunked (`<= 256 KB`) upload/download/mkdir/rename/delete under OS user permissions.

### 4.4 `web/` (Zero-CDN Browser SPA)
- Pure HTML/CSS/ES modules + `WebCrypto` (`X25519`, `Ed25519`, `HKDF`, `AES-GCM`).
- **Views:**
  1. **Login:** Password login + optional "Touch YubiKey" button.
  2. **Devices Dashboard:** Online/offline status, OS, hostname, monitor count, capabilities (`Desktop` / `Shell` / `Files`), Ed25519 fingerprint badge, and Settings panel to enroll/manage YubiKeys.
  3. **Session Workspace (3 tabs over one E2EE WebSocket):**
     - **Desktop:** `<canvas>` dirty-tile renderer, `Monitor 1..N` switcher, Fullscreen, Clipboard sync, and full `e.code`/`e.key` keyboard mapping.
     - **Shell:** Interactive local terminal emulator (zero external CDN scripts; supports colors, cursor movement, resize, copy/paste, Ctrl shortcuts).
     - **Files:** Breadcrumb directory browser, chunked upload/download, mkdir, rename, delete.

---

## 5. Design Calls Settled (For Your Review)

- **Headless / lock-screen fallback:** Desktop GUI targets unlocked logged-in sessions; headless or locked agents stay online offering **Shell + Files** rather than failing.
- **Single-owner auth:** One admin owner with Argon2id password + optional YubiKey(s) (`UserVerificationPolicy::Preferred`, working with or without FIDO2 PIN), plus 5-minute step-up grace window for seamless WebSocket auto-reconnects.
- **Device key trust:** First-connect browser displays the agent's Ed25519 fingerprint (printed by `desqlo-agent enroll`), pins it in `localStorage`, and hard-blocks on key mismatch unless explicitly reset.
- **Concurrent viewers:** Single active Desktop viewer per agent (newest takeover disconnects previous stale tab).
- **macOS scope:** Linux built and verified directly on this Ubuntu host; macOS `#[cfg(target_os = "macos")]` backend written alongside it for native build/test on your MacBook.

## 6. Left to the Builder

- Exact crate versions compatible with `rustc 1.98.1` and current Ubuntu/macOS toolchains.
- Whether to vendor MIT `xterm.js` locally into `web/vendor/` or use a compact custom VT100 renderer (either way, zero external CDNs).
- Exact tile dimensions (`64x64` vs `128x128`) and WebP/JPEG quality tuning.
- SQLite migration layout and exact CSRF/cookie mechanics.
