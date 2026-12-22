# Desqlo

Desqlo is a self-hosted remote access & agentic computing platform written in Rust. One small server (`desqlo-server`) serves HTTPS directly or runs behind a tunnel or TLS reverse proxy, serving an embedded browser UI and relaying opaque end-to-end encrypted (`X25519 + Ed25519 + HKDF-SHA256 + AES-256-GCM`) frames. Agents (`desqlo-agent`) on Ubuntu/Linux, macOS, and Raspberry Pi (`arm64` & `armhf`) connect over outbound WebSockets—so both humans in a browser and AI agents via `aether-mcp` can connect to enrolled machines.

[Graphical setup](#graphical-setup-and-pairing) · [Monitor-off access](#can-i-turn-off-the-monitor) · [Verify a release](#verify-a-release)

**Testing a physical bench?** In the development checkout, [rehearse a failed test and verify its rerun](docs/bench-walkthrough.md) with two disposable observer Agents on one computer. No tunnel, provider or existing installation is required.

## Which app do I need?

| What you want to do | Where to start |
| --- | --- |
| Connect from a laptop or phone | Open the dashboard in a browser. No Desqlo app is needed on the viewer. |
| Run a dashboard and share that computer | Use Server. The [integrated desktop build](docs/one-computer.md) runs the host inside the Server installation. |
| Add another computer to the same dashboard | Install Agent only on the computer you want to share. |

For remote access behind NAT, [Desqlo Anywhere](docs/anywhere.md) connects out to your own public relay. Import one private setup file, then choose **Share this PC**. The viewer needs only a browser.

For a reachable desktop, Server includes [Direct HTTPS with automatic certificates](docs/direct-https.md). Use an existing hostname or optional DuckDNS. A reachable Server can also relay sessions for other enrolled computers.

## New in 0.6.0

- Start with [one Server window](docs/one-computer.md). The gateway shows actions for its current state. You can leave the pairing name blank. Change the port only while the server is stopped and this computer is not locally paired.
- Reach a private desktop through [your own relay](docs/anywhere.md). Public infrastructure is required. Encrypted replies can use a direct UDP path and fall back to the relay.
- [Track a failed test](docs/incident-pilot.md), compare reports, then verify a matching rerun. Optional [Aether analysts and a separate reviewer](docs/incident-ai.md) can recommend a next check. Inspect the exact packet before sharing. Model workers require separate configuration.
- Upgrading from 0.5.0? Choose **5** in the first installer menu. Keep your original gateway address, browser profile, device identity and pairing records. A temporary Quick Tunnel URL cannot survive a connector restart.

## Session continuity

Open the network badge in a connected device to see recent encrypted throughput, acknowledged frame rate, latency and reconnect statistics. The gateway remains the relay.

[Reviewed Aether tasks](docs/agent-workspace.md#reconnect-to-a-reviewed-task-in-05) can keep running on the host after the browser closes. Reopen **Aether tasks** on the same device and unlock to see output and results. Keep the Agent running.

## Guided installation

The installer selects a prebuilt [0.6.0 release](https://github.com/aadu999/Desqlo/releases/tag/v0.6.0) by OS, CPU and desktop mode, then verifies its SHA-256. On macOS or Ubuntu 22.04+ use a regular terminal. Debian 12+ and Raspberry Pi OS builds are experimental. [Review the script](site/install.sh) before executing code from main.

```sh
curl -fsSL https://raw.githubusercontent.com/aadu999/Desqlo/main/site/install.sh | sh
```

**Already have a server?** Choose 2 for Agent only or 4 for a headless agent. Choose 1 or 3 for a new local pair. [Illustrated handbook](https://desqlo.pages.dev/docs/) · [Prerequisites, stop controls and restart](docs/guided-install.md) · [Host the landing page](docs/landing-page.md)

**Desktop controls** — Choose 1 for a fresh desktop pair or 5 to upgrade the [native desktop apps](https://desqlo.pages.dev/docs/#server-panel) to a per-user installation. For local sharing choose **This computer → Share view only** in Server. Stop the personal gateway before using **Reset admin password**. A named hostname keeps browser pairing across connector exits.

## Local setup

On Linux or macOS, run this from a trusted checkout with Python 3, Rust and a C toolchain. See [build prerequisites](#prerequisites) for platform packages.

```sh
python3 scripts/quickstart.py
```

The first run builds the gateway from the locked workspace with Cargo and prompts twice for a hidden password (at least 12 characters). Open [localhost:8090](http://localhost:8090), sign in as `admin` and register a security key. The gateway requests step-up authentication after the first key is registered. Use **Ctrl+C** to stop it. Run the same command to restart with the existing account.

- Use `python3 scripts/quickstart.py --check` to preview the paths and basic prerequisites without writing files. This does not test compilation or port availability.
- Already have a trusted binary? Use `python3 scripts/quickstart.py --server /path/to/desqlo-server` to skip compilation. Add `--port 8091` if the default port is busy.
- The launcher uses a dedicated database under `~/.local/share/desqlo/quickstart/gateway.db`. It leaves other installations alone. New builds go under the same directory in `bin/`. To update from a reviewed checkout, run `cargo install --locked --path crates/desqlo-server --root "$HOME/.local/share/desqlo/quickstart" --force` with the gateway stopped. Back up the database first.
- The server listens on IPv4 loopback only. The launcher creates no service, tunnel, enrolled machine or provider account. See [server configuration](#server-quickstart) for a managed deployment.

Two [repository skills](docs/parallel-engineering.md#operator-skills) guide setup and mission diagnosis. To authorize a single retry with a different analyst, see [mission recovery](docs/model-workflows.md#mission-recovery).

## Fleet command center

[Enable adaptive routing](docs/model-workflows.md#adaptive-routing) to choose among approved AI workers by availability, owner ratings, workload and cost. Set a daily allowance for model claims on the gateway.

[Supervise missions](docs/model-workflows.md#mission-supervision) from **Tasks**. See which delays put the most downstream work at risk, review alternate workers and estimate AI worker costs over 1, 7 or 30 days.

![Mission supervision with synthetic workers and claim estimates](docs/images/supervision.png)

[Incident history](docs/command-center.md#incident-history) highlights recurring problems across gateway restarts. Use the [Recovery log](docs/command-center.md#recovery-log) to link an investigation, check a rerun against the intended commit and draft a verification mission if the failure returns. [Rate model results](docs/model-workflows.md#teach-the-mission-picker) to guide future worker recommendations.

[Plan a mission](docs/ask-desqlo.md#plan-a-mission) in **Ask Desqlo**. Describe your goal and review a suggested workflow, missing evidence and acceptance criteria. Check the recommended workers and estimate costs before you [launch](docs/model-workflows.md#launch-a-mission).

[Ask Desqlo](docs/ask-desqlo.md) what needs attention, challenge a diagnosis or turn advice into an unassigned draft. A local comparison shows which test could distinguish a host problem from a code change before spending AI credits.

![Two hosts and two commits in the Desqlo comparison view](docs/images/experiment.png)

Open **Test history → Investigate** on a failed or empty run to prepare an unassigned task. Review the summary before sharing. [Schedule AI work, review results and recover stalled claims](docs/model-workflows.md#scheduled-work-and-recovery).

[Product comparison and pilot plan](docs/product-strategy.md) · [Assessment and engineering priorities](docs/yc-assessment.md) · [Delivery roadmap and acceptance criteria](docs/product-gap-plan.md) · [Plan and review work across computers](docs/agent-workspace.md#plan-and-review-across-computers)

Switch between cards and a [compact fleet list](docs/command-center.md) on desktop or mobile. Inspect recent test results and jump from an alert to the affected host. [Set up JUnit reporting, unattended alerts and MCP rollout checks](docs/command-center.md). The optional reports are visible to the relay. Rollout checks are advisory.

![Desqlo command center in Chromium with synthetic devices and a failing integration suite](docs/images/command-center.png)

Select **+ New task** to create work even with zero devices enrolled. [Delegate tasks, review results and use the Microsoft FreeHand adapter](docs/delegation.md). The optional adapter requires a separately isolated workspace and local review.

> **Full Documentation Portal:** See **[`docs/README.md`](docs/README.md)** for the visual UI tour, architecture deep dive, **[Desqlo Aether Guide](docs/aether.md)**, **[Raspberry Pi Guide](docs/raspberry-pi.md)**, and **[Wire Protocol](docs/protocol.md)**.

It is built for a single owner managing their own machines. It is not a multi-tenant service.

> **Upgrade notice** — [Aether Guard](docs/aether-guard.md) defaults to view-only access, including on existing hosts. Shell, files and input require the local setting `DESQLO_HOST_PROFILE=trusted-operator`. Without a [host-pinned browser key](docs/aether-guard.md#restrict-a-window-to-one-browser), this gives every connected client owner-level channels. Keep autonomous agents away from trusted-operator hosts.

**Engineering team** — [Parallel development in Codex, Copilot, Antigravity and OpenCode](docs/parallel-engineering.md). See the [local fleet policy](docs/aether.md#local-fleet-policy) for the MCP device pinning requirement.

**Mobile preview** — [Build the iOS and Android inventory clients](mobile/README.md). These experimental apps use the existing owner login and do not support remote control. See the [next Aether Guard assignment](docs/aether-guard.md#next-agent-assignment).

## Features

- **[Parallel AI analysis and independent review](docs/model-workflows.md)** lets you assign text tasks by role, monitor progress and wait for up to eight results before a separate reviewer starts.

- **[Aether workflows](docs/agent-security-review.md)** show detected and authorized tools separately, with reviewed tasks, per-agent output and editable handoffs.
- **[Agent Workspace](docs/agent-workspace.md)** lets a verified operator start coding CLIs in a configured project, send messages, switch between live terminals and resume saved conversations from the browser. Works on headless hosts.
- **[Agent discovery and isolated checks](docs/workers.md)** lets you search enrolled PCs by detected CLI and route unattended offline checks to ready workers with a locally pinned image. Both are opt-in.

- **Device quarantine** disconnects live viewers and blocks the device key across enrollments on the same relay. Restore access from the dashboard after verification.
- **Temporary operator access** ends at a locally configured UTC deadline and falls back to view-only. See the [operator guide](docs/aether-guard.md#temporary-operator-access).

- **Multiple machines** on one dashboard, showing online/offline status, OS, hostname, capabilities, and each device's key fingerprint.
- **Desktop**: Aether-Fovea GPU-composited dirty-tile streaming (`64×64` tiles, multi-region verified `CopyRect` motion reuse, lossless WebP for UI/text tiles + fast JPEG during rich motion with automatic lossless settlement, foveated cursor prioritization, and 60 fps input-woken bursts), zero-readback `ImageBitmap` rendering, monitor switching (including inside fullscreen HUD), full keyboard & mouse/wheel input, and **mobile/iPhone support** (iOS Safari CSS fullscreen fallback, Trackpad vs Direct touch toggle, pinch zoom `1×–3×`, long-press right-click, on-screen keyboard trigger, sticky modifiers, and floating shortcut dock).
- **Shell**: an interactive PTY running your login shell (`$SHELL`), with resize, colours, copy/paste, Ctrl shortcuts, and a touch quick-key strip on mobile. The terminal emulator is built in, so no external scripts are loaded.
- **Files**: a breadcrumb file browser with chunked upload and download (≤ 256 KiB chunks, drag and drop supported), new folder, rename, and delete. Everything runs with the agent user's OS permissions.
- **Headless fallback**: if no desktop is available (headless host, locked or logged-out session, consent declined, or a headless build), the agent stays online with Aether and, in trusted-operator mode, **Shell + Files**.
- **Auth**: an Argon2id owner password, plus optional YubiKey / FIDO2 security keys (WebAuthn) that can be required as a step-up before opening sessions.
- **Outbound-only by default**. Agents need no open ports. The gateway needs HTTPS/WSS reachability.
- **[Direct observer downlink](docs/direct-downlink.md)**. Optionally deliver encrypted screen updates over a reachable private WSS endpoint. [Fleet routing](docs/direct-downlink.md#fleet-setup) selects an approved endpoint for each pinned observer. Requests stay on the authenticated relay. Select the route in the workspace header for recent round trips and upload queue readings.
- **Aether Semantic, Task & Action Plane (`aether-mcp` + Browser Aether Tab)**: expose active windows, Linux AT-SPI accessibility trees, Linux and Mac operator process lists and focused-window controls, real-time `SEMANTIC_SUBSCRIBE` / `SEMANTIC_DELTA` streams, targeted lossless WebP crops (`observe_region`), session-local `TaskStore` budgets (`TaskBudget`), human approval gates (`APPROVAL_REQUEST` / `APPROVAL_DECISION`), and leased execution tools to AI agents over E2EE—with instant **Take Over Control** (`HUMAN_TAKEOVER`) and **Approve / Deny** buttons in the browser UI.
- **No external dependencies at runtime**: the web UI is plain HTML/CSS/ES modules embedded in the server binary. It uses no CDNs, analytics, or third-party calls.

## Architecture

![Desqlo & Aether Architecture](docs/images/architecture.svg)

```text
  Browser (web UI, WebCrypto)                            Linux / macOS machine
 ┌──────────────────────────┐                           ┌──────────────────────────┐
 │ Login · Devices          │                           │ desqlo-agent             │
 │ Desktop · Shell · Files  │                           │  screen capture + input  │
 └────────────┬─────────────┘                           │  PTY shell · file access │
              │ HTTPS + WSS /ws/viewer/{device_id}      └────────────┬─────────────┘
              ▼                                                      │ WSS /ws/agent
      ┌───────────────────┐                                          │ (outbound only)
      │ Cloudflare Tunnel │◀─────────────────────────────────────────┘
      │ (or TLS proxy)    │
      └─────────┬─────────┘
                │ HTTP / WS → 127.0.0.1:8090
                ▼
      ┌─────────────────────────────────────────┐
      │ desqlo-server                           │
      │  auth: Argon2id + WebAuthn (SQLite)     │
      │  relay: routes opaque encrypted frames  │
      │  serves the embedded web/ assets        │
      └─────────────────────────────────────────┘

  Browser ◀════ E2EE session: the tunnel and server only see ciphertext ════▶ Agent
```

Workspace layout:

| Path | Contents |
|------|----------|
| `crates/desqlo-proto` | Wire protocol (`Channel` `1..=7`), key types, E2EE crypto helpers |
| `crates/desqlo-server` | Axum gateway: auth, SQLite, WebSocket relay, embedded web assets |
| `crates/desqlo-agent` | Linux/macOS/RPi agent: desktop capture/input, PTY shell, files, Aether semantic/action runtime |
| `crates/aether-state` | Authoritative semantic environment graph, control leases, preconditions, idempotency journal |
| `crates/aether-mcp` | MCP `stdio` server exposing enrolled Desqlo devices to AI agents over E2EE |
| `crates/aether-visual` | Content-addressed `64×64` tile cache, binary op codec, verified scroll/drag motion reuse, repair |
| `crates/aether-bench` | Synthetic `1920×1080` visual cache & motion ablation benchmark |
| `web/` | Browser UI (no build step, no external dependencies) |
| `docs/protocol.md` | Wire protocol specification |
| `docs/aether.md` | Desqlo Aether semantic engine, `aether-mcp` setup, and ablation benchmark guide |
| `docs/raspberry-pi.md` | Raspberry Pi (`arm64` / `armhf`) install, unattended setup, and server hosting guide |

## Security model

- **Owner login**: a single admin account with an **Argon2id** password hash stored in SQLite. Sessions use an `HttpOnly`, `SameSite=Strict` cookie, which is also `Secure` when `DESQLO_RP_ORIGIN` is `https://`. Sessions last 7 days.
- **Security keys (optional)**: YubiKey/FIDO2 keys enrolled through WebAuthn. They can be used to sign in. With `DESQLO_REQUIRE_STEPUP=true` and at least one key enrolled, opening a viewer connection requires a key touch. A security-key login or step-up grants a **5-minute window**, so reconnects within that window (for example, brief tunnel drops) don't prompt again. Password login alone does not grant this window.
- **Agent authentication**: each agent creates its own **Ed25519** identity key when it enrolls, using a single-use token that is valid for 24 h. On every connection, the agent signs a random 32-byte challenge from the server before it is marked online.
- **End-to-end encryption**: for each session, the browser and agent run an ephemeral **X25519** key exchange. The agent signs the exchange with its Ed25519 identity key. Two directional **AES-256-GCM** keys are derived with **HKDF-SHA256**. Every message carries a strictly increasing sequence number, and replays are rejected. Screen pixels, keystrokes, shell I/O, and file contents are never visible in plaintext to the server or the tunnel. See [`docs/protocol.md`](docs/protocol.md).
- **Fingerprint pinning**: the first time a browser connects to a device, it shows the device's key fingerprint. Compare it with the output of `desqlo-agent enroll` / `desqlo-agent fingerprint` on that machine. Once accepted, the key is pinned in the browser's `localStorage`. If the server later reports a different key for that device, the connection is **blocked** until you explicitly reset the pin.
- **No external calls**: the server, agent, and web UI only talk to each other.

What the server *can* see: device metadata (label, hostname, OS, monitors, capabilities), online status, when sessions start and end, and the sizes of encrypted frames. Because the server also delivers the web UI's JavaScript, a compromised server could serve modified code to the browser. Protect the server host accordingly.

## Graphical setup and pairing

Use the [guided installer](#guided-installation). Both apps are native Rust programs with AppKit or GTK 3 controls.

- **Server** manages the gateway, dashboard, Cloudflare, admin password and AI provider settings. Stop desktop sharing before using **Devices → Create pairing code**.
- **Agent** handles enrollment and sharing. Compare the fingerprint in the browser, disconnect, then copy **Operator key**. Stop sharing before entering the code under **Browser MFA**. Compare the groups, scan the private QR locally and verify the six digits. Choose **Start with MFA**. In the same browser use **Unlock control** with a fresh code.
- Use **Tools** for local scans and reviewed installs. **FreeHand** configures a launcher for separately reviewed tasks. Use separate accounts or VMs for isolation.

See the [illustrated guide](https://desqlo.pages.dev/docs/) for access controls and recovery.

### Persistent Linux workspaces

Use **Workspaces** to start a separate desktop without a physical monitor. The host must stay awake. This does not unlock or mirror the physical desktop. Use a desktop-enabled Linux bundle with Xvfb, xauth, D-Bus and Xfce. On Debian or Ubuntu install them with `sudo apt install xvfb xauth dbus-daemon xfce4 xfce4-terminal`.

1. Create a unique pairing code on **Server** for each workspace. In **Workspaces**, type a short name such as `design-lab`, enter the trusted gateway address and token, then choose **Pair workspace**. Compare the fingerprint on first connection.
2. Choose the resolution and optionally a locally installed launcher. **Start workspace** opens a view-only desktop. Launchers start in a terminal in the workspace’s own Projects folder. No provider credentials are copied. Interactive tools requiring sign-in or input may need separate provisioning.
3. Open the gateway console and select the enrolled device. **Running** describes the local session. Check online status separately in the console. For access after closing setup, use an independently running gateway. Closing setup stops its local server and ordinary agent.
4. Reopen setup, select the saved name and choose **Stop workspace** after saving work. Files under `~/.local/share/desqlo/workspaces/<name>/home` and enrollment survive restarts. Sessions do not start automatically after reboot and may end at logout.

All desktops run as the same Linux user. Separate homes and display sessions help organize work, but processes can still access files available to that account, including other identities. Use a dedicated OS account or VM for untrusted work. Only start trusted launchers.

![Linux workspace configuration with resolution and startup choices](docs/images/workspaces.png)

## Verify a release

The tagged release workflow signs GitHub build provenance for each Debian package, tarball and checksum list. Use a current GitHub CLI with attestation support on the downloaded file **before** extracting or installing it. Substitute the actual asset path.

```sh
gh attestation verify ./downloaded-asset.tar.gz --repo aadu999/Desqlo --signer-workflow aadu999/Desqlo/.github/workflows/release.yml
```

Check that the verified source commit and tag match your intended release. Stop if verification fails. Older assets may lack attestations. This verifies the GitHub workflow and artifact digest. It does not provide Apple notarization, an APT repository signature or an independent code audit.

For a remembered browser with per-session verification, see [Browser access and authenticator setup](docs/aether-guard.md#remember-a-browser-with-an-authenticator).

## Install on Ubuntu

**First installation from current source on Ubuntu 22.04 and newer** — [Detailed setup, pairing and recovery](docs/ubuntu.md) · [Agent skill](.agents/skills/desqlo-ubuntu/SKILL.md)

From a reviewed checkout, run `./scripts/ubuntu_install.sh` as your desktop user. It installs dependencies, builds the locked server and agent, registers the apps, asks for a local admin password and pairs this computer in view-only mode. Add `--headless` for a server without a desktop. For an agent-assisted first run use `--generate-password` to create a private login file. Restart with `python3 scripts/ubuntu_setup.py` in the same mode. A tagged package may predate current main.

Tagged releases on [GitHub Releases](https://github.com/aadu999/Desqlo/releases) include `.deb` packages and tarballs for Ubuntu 24.04 and 22.04 (x86_64), plus `SHA256SUMS`. Pick the files whose names match your Ubuntu version. For Ubuntu 22.04 use the current Xorg build or headless mode. Older release packages may lack the desktop build. On 24.04 the default build also supports Wayland.

### Ubuntu app launcher

Option 1 of the one-line installer creates **Desqlo Server** with its built-in host. Option 2 installs **Desqlo Agent** alone. Use Ubuntu on Xorg for Ubuntu 22.04 x86-64. Ubuntu 24.04 also supports Wayland and ARM64.

For an offline installation verify the release archive, extract it in an empty directory, and run `sh install.sh 6` for Server with its built-in host, `1` for both apps, `2` for Agent only or `5` for an upgrade. For a new gateway create the admin in **Account**. Use **This computer** for local sharing. To add a remote Agent, create a pairing code in **Gateway** and enter it under **Enroll** on the other computer.

## Install on Raspberry Pi

Tagged releases on [GitHub Releases](https://github.com/aadu999/Desqlo/releases) include dedicated Raspberry Pi `.deb` packages and `.tar.gz` bundles:

- **Raspberry Pi 3 / 4 / 5 / Zero 2 W (64-bit Raspberry Pi OS Bookworm/Trixie & Debian ARM64):** `desqlo-agent-headless_*_arm64.deb`, `desqlo-server_*_arm64.deb`, `aether-mcp_*_arm64.deb`, and `desqlo-*-linux-aarch64-rpi-arm64.tar.gz`
- **Ubuntu 24.04 ARM64 Desktop (full GUI capture + launcher on Pi 4/5):** `desqlo-agent_*_arm64.deb` and `desqlo-*-linux-aarch64-ubuntu-24.04-arm.tar.gz`
- **Raspberry Pi 2 / 3 / 4 / Zero 2 W (32-bit Raspberry Pi OS `armhf`):** `desqlo-agent-headless_*_armhf.deb`, `desqlo-server_*_armhf.deb`, `aether-mcp_*_armhf.deb`, and `desqlo-*-linux-armv7-rpi-armv7.tar.gz`

Quick setup on a headless Raspberry Pi:

```bash
sudo apt install ./desqlo-agent-headless_*_arm64.deb   # or _armhf.deb for 32-bit OS
desqlo-agent enroll --server https://dv.adarsh.one --token DESQLO_ENROLL_xxxxxxxx
desqlo-agent install-service
sudo loginctl enable-linger "$USER"
```

See [`docs/raspberry-pi.md`](docs/raspberry-pi.md) for Raspberry Pi OS desktop builds, hosting `desqlo-server` on a Pi, and cross-compilation instructions.

## Desqlo Aether & MCP Server (`aether-mcp`)

Desqlo Aether adds semantic desktop/accessibility observation (`Channel::Semantic`), leased precondition-checked execution (`Channel::Action`), and an MCP `stdio` server (`aether-mcp`) over the same E2EE tunnel. Provide `DESQLO_PASSWORD` through a secret manager and create a [local device policy](docs/aether.md#local-fleet-policy) before connecting.

```bash
DESQLO_SERVER_URL=https://dv.adarsh.one \
DESQLO_USERNAME=admin \
DESQLO_FLEET_POLICY="$HOME/.config/desqlo/fleet.json" \
aether-mcp
```

See [`docs/aether.md`](docs/aether.md) for the full tool reference (`get_environment`, `query_accessibility`, `acquire_lease`, `execute_action`, `terminal_execute`, `read_file`, `write_file`), human-takeover precedence rules, and how to run the `aether-bench` visual ablation harness.

## Building

### Prerequisites

- Rust **1.98+** (edition 2024).
- **Ubuntu / Debian** (server and agent):

  ```bash
  sudo apt install build-essential pkg-config clang libclang-dev \
    libpipewire-0.3-dev libspa-0.2-dev libxkbcommon-dev libdbus-1-dev
  ```

  The PipeWire/X11 libraries are only needed for an agent built with desktop support.
- **macOS**: Xcode Command Line Tools (`xcode-select --install`).
- Optional: Node.js (recent, with WebCrypto Ed25519/X25519) to run the web tests.

### Build commands

```bash
# Server (web UI is embedded into the binary)
cargo build --release -p desqlo-server

# Agent with desktop support (default feature `desktop`)
cargo build --release -p desqlo-agent

# Headless agent without GUI or PipeWire dependencies
cargo build --release -p desqlo-agent --no-default-features
```

The binaries are written to `target/release/`. Before installing the agent as a service, copy it to a stable location (for example `~/.local/bin/`). The service unit records the absolute path of the binary it was installed from.

## Server quickstart

```bash
export DESQLO_DB_PATH=/var/lib/desqlo/desqlo.db   # default: ./desqlo.db

# 1. Create (or later reset) the owner account. Prompts for the password if --password is omitted
#    (the input is not hidden).
desqlo-server init-admin --username admin

# 2. Start the gateway (defaults shown)
DESQLO_LISTEN_ADDR=127.0.0.1:8090 \
DESQLO_RP_ID=localhost \
DESQLO_RP_ORIGIN=http://localhost:8090 \
desqlo-server serve

# 3. Create a single-use enrollment token for each machine (prints DESQLO_ENROLL_...)
desqlo-server add-device workstation
```

Configuration:

| Env var | Flag | Default | Purpose |
|---------|------|---------|---------|
| `DESQLO_DB_PATH` | `--db` (before the subcommand) | `desqlo.db` | SQLite database (created if missing) |
| `DESQLO_LISTEN_ADDR` | `serve --listen` | `127.0.0.1:8090` | Listen address (plain HTTP; put TLS in front) |
| `DESQLO_RP_ID` | `serve --rp-id` | `localhost` | WebAuthn relying-party ID: the bare hostname users browse to |
| `DESQLO_RP_ORIGIN` | `serve --rp-origin` | `http://localhost:8090` | Exact browser origin; `https://` enables `Secure` cookies |
| `DESQLO_REQUIRE_STEPUP` | `serve --require-stepup` | `false` | Require a security-key touch (5-min grace) before opening sessions |

`init-admin`, `add-device`, and `serve` must all point at the same database. For local testing, open `http://localhost:8090` (not `127.0.0.1`). Browsers only allow WebAuthn and WebCrypto on HTTPS or `localhost`, and the RP ID has to match the hostname.

The server has no built-in service installer. Here is an example `systemd --user` unit:

```ini
# ~/.config/systemd/user/desqlo-server.service
[Unit]
Description=Desqlo server
After=network-online.target

[Service]
Environment=DESQLO_DB_PATH=%h/.local/share/desqlo/desqlo.db
Environment=DESQLO_RP_ID=dv.adarsh.one
Environment=DESQLO_RP_ORIGIN=https://dv.adarsh.one
Environment=DESQLO_REQUIRE_STEPUP=true
ExecStart=%h/.local/bin/desqlo-server serve
Restart=always

[Install]
WantedBy=default.target
```

## Agent quickstart

```bash
# 1. Enroll: generates the Ed25519 identity, registers with the server, prints the fingerprint
desqlo-agent enroll --server https://dv.adarsh.one --token DESQLO_ENROLL_xxxxxxxx
#   --name <hostname>  report a different hostname
#   --force            overwrite an existing enrollment (registers as a new device)

# 2. Note the fingerprint; you will compare it in the browser on first connect
desqlo-agent fingerprint

# 3. First run in the foreground, from inside the logged-in desktop session
desqlo-agent run            # or `run --headless` to disable desktop capture

# 4. Once it works, install it as a per-user service (systemd --user / launchd)
desqlo-agent install-service
```

`--server` accepts `https://`, `http://`, `wss://`, or `ws://`. The agent connects to `<server>/ws/agent` and reconnects with exponential backoff (up to 30 s). Agents only accept TLS certificates signed by a public CA, so self-signed certificates won't work. A Cloudflare Tunnel works out of the box.

The agent config is a JSON file with `0600` permissions. It holds the private key and the Wayland restore token:

- Linux: `~/.config/desqlo-agent/config.json`
- macOS: `~/Library/Application Support/desqlo-agent/config.json`
- Override with `--config <path>` or `DESQLO_AGENT_CONFIG`.

### Can I turn off the monitor?

The agent can keep streaming while the computer is awake and its operating system still exposes an active capture source. A powered-off monitor may remain connected, or it may disappear from the display list. Sleep suspends the connection. Some lock screens pause sharing, including GNOME. Desqlo does not bypass login, screen locks or capture consent.

For the **existing desktop**, test switching the monitor off while viewing it remotely. If the OS drops the display, a compatible HDMI or DisplayPort display emulator can keep a display attached. Check which display is selected. Closing a laptop lid may still suspend the computer.

For a **separate Linux desktop** without a monitor, use a dedicated unprivileged account, the desktop agent build and a separate enrollment. Avoid running another agent or Xfce session as that user. From a desktop-enabled archive on Ubuntu or Debian:

```sh
sudo apt install xvfb xauth dbus-daemon xfce4
DESQLO_AGENT_BIN="$PWD/bin/desqlo-agent" scripts/virtual-desktop.sh 1600x900
```

For an installed agent on PATH omit the environment variable. Choose 1280x720, 1600x900 (default) or 1920x1080. Keep the foreground process running. The launcher uses an authenticated Xvfb screen with TCP disabled, a fresh session bus and Xfce. It forces the observer profile. Stop with Ctrl+C. This session shows its own applications. It cannot mirror a disconnected desktop, wake a sleeping computer or display firmware screens. X11 applications under the same account can access one another's windows. Use a VM for stronger isolation. A headless agent binary or `run --headless` disables capture even when a virtual screen exists.

### Platform notes

| Platform | Capture | Input | Notes |
|----------|---------|-------|-------|
| Linux, Wayland | XDG `ScreenCast` + `RemoteDesktop` portal, PipeWire | Portal | Needs a portal backend that implements both interfaces (e.g. GNOME). Consent is required once; the restore token is saved to the config. Does not fall back to Xwayland. |
| Linux, X11 | `x11rb` `GetImage` per RandR monitor | `enigo` | Works without any prompts. |
| macOS | `xcap` (CoreGraphics) | `enigo` | Needs **Screen Recording** and **Accessibility** permissions. |

**GNOME Wayland, first run:** run `desqlo-agent run` in a terminal inside your desktop session. GNOME shows a screen-sharing / remote-control dialog. Select the monitors, allow remote interaction, and enable the option to remember or restore the permission if one is offered. You have 120 s to answer. The agent saves the restore token, so later runs (including the service) start without prompting. Stop it with Ctrl+C, then run `install-service`.

**macOS desktop permissions**

In the Finder launcher, use **Agent → Permissions**. Under *System Settings → Privacy & Security*, enable **Screen & System Audio Recording** and **Accessibility** for the Desqlo app you actually launched. Quit and reopen it after changing permissions. A terminal run uses the terminal’s identity. A standalone LaunchAgent can use the agent executable’s identity. If a locally signed build replaces an older copy, macOS may still list the previous identity. Check the installed app path before granting access again.

The desktop backend requires both permissions. Background retries check silently. If the browser shows Shell and Files but Desktop is missing, check these permissions first. If the badge says **View only**, disconnect and choose **Unlock control** with a fresh authenticator code. The code used to set up the authenticator cannot be reused.

**Task and Configure controls on the Mac**

In Agent → Session, enter the absolute project folder, trusted tool directories and comma-separated lists of agents and installs. Start with MFA. Leave lists empty to disable task launches and installs.

## Cloudflare Tunnel

The server listens on plain HTTP at `127.0.0.1:8090`, and `cloudflared` provides TLS on 443. WebSockets work through tunnels, and both the browser and the agent send keepalives every 25 s so idle connections stay open.

### Named tunnel (e.g. `dv.adarsh.one`)

```bash
cloudflared tunnel login
cloudflared tunnel create desqlo
cloudflared tunnel route dns desqlo dv.adarsh.one
```

`~/.cloudflared/config.yml`:

```yaml
tunnel: <TUNNEL-UUID>
credentials-file: /home/<user>/.cloudflared/<TUNNEL-UUID>.json
ingress:
  - hostname: dv.adarsh.one
    service: http://127.0.0.1:8090
  - service: http_status:404
```

```bash
cloudflared tunnel run desqlo        # or install it as a service: sudo cloudflared service install

DESQLO_RP_ID=dv.adarsh.one \
DESQLO_RP_ORIGIN=https://dv.adarsh.one \
desqlo-server serve

# On each machine
desqlo-agent enroll --server https://dv.adarsh.one --token DESQLO_ENROLL_...
```

### Quick tunnel with browser MFA for testing

Choose local installer option 1 and Quick Tunnel. In Server → Cloudflare, leave both fields blank and confirm Start tunnel. [Pair the browser](https://desqlo.pages.dev/docs/#mfa) at that exact URL. Stop tunnel pauses forwarding while the connector lives. End test or quitting releases the URL. Use a named tunnel for persistent access.

## YubiKey enrollment and step-up

1. Sign in with your password and open **Settings**.
2. Under **Security keys**, enter a label, click **Enroll security key**, and touch the key. You can enroll more than one, and remove them here too.
3. You can now use **Sign in with security key** on the login page.
4. To require a key touch before every remote session, start the server with `DESQLO_REQUIRE_STEPUP=true` (or `--require-stepup`). Step-up only takes effect once at least one key is enrolled. Each touch, or a security-key login, authorizes new viewer connections for 5 minutes. The Settings page shows the current step-up status.

WebAuthn requires HTTPS (or `localhost`). `DESQLO_RP_ID` must be the hostname in the browser's address bar, and `DESQLO_RP_ORIGIN` must exactly match the origin you browse to.

## Using the web UI

- **Devices**: each card shows status, OS, hostname, monitors, capabilities, and the key fingerprint. Click **Connect** on an online device. On the first connection from a browser you will be asked to verify the fingerprint.
- **Desktop** tab:
  - The monitor selector appears when there are 2+ monitors.
  - **Keyframe** forces a full redraw.
  - **Paste text** types reviewed text (up to 64 KiB) into the focused remote window. For a timed Mac or Linux desktop operator, focus Desktop and press Ctrl+C or ⌘C to copy a remote selection to this device. Ctrl+V or ⌘V replaces the host clipboard and pastes into the focused app. Use **Get Mac text** or **Get Linux text** to retrieve text already copied on the host. Use **Paste text** for a preview before sending multiline commands.
  - **Fullscreen** also requests a keyboard lock where the browser supports it, so more system shortcuts reach the remote machine.
  - Click the canvas to give it keyboard focus.
- **Agents** opens [host-configured coding tools](docs/agent-workspace.md) in separate interactive sessions. Use **Resume latest** to ask a tool to restore its own history.
- **Shell** tab: interactive terminal, with Copy/Paste buttons, Ctrl+Shift+V to paste, and a button to open a new shell.
- **Files** tab: browse (starts in the home directory), upload with the button or by drag and drop, download, create folders, rename, and delete.
- **Aether** tab: inspect live host `StateRevision`, `Provenance`, windows, and bounded AT-SPI accessibility elements, view recent agent actions, or click **✋ Take Over Control** (`HUMAN_TAKEOVER`) to revoke any active agent input lease immediately.

![Agents tab with two synthetic CLI sessions](docs/images/agent-workspace.png)

*Browser test with stand-in Codex and OpenCode launchers.*

| Devices & Pinning | Desktop & Monitor HUD |
|---|---|
| ![Desqlo command center](docs/images/command-center.png) | ![Desqlo Desktop Viewer](docs/images/ui-desktop.png) |

| Interactive PTY Shell | Aether State & Leases |
|---|---|
| ![Desqlo Interactive Shell](docs/images/ui-shell.png) | ![Desqlo Aether Supervision Panel](docs/images/ui-aether.png) |

Each device allows one viewer at a time. Opening the same device in another tab or browser takes over the session and disconnects the previous one.

## Service management

Linux (`systemd --user`, unit `desqlo-agent.service`):

```bash
systemctl --user status desqlo-agent
journalctl --user -u desqlo-agent -f
systemctl --user restart desqlo-agent
systemctl --user disable --now desqlo-agent
```

macOS (LaunchAgent `one.desqlo.agent`, log at `~/Library/Logs/desqlo-agent.log`):

```bash
launchctl list | grep one.desqlo.agent
tail -f ~/Library/Logs/desqlo-agent.log
launchctl kickstart -k gui/$(id -u)/one.desqlo.agent
launchctl unload -w ~/Library/LaunchAgents/one.desqlo.agent.plist
```

Set `RUST_LOG` (for example `RUST_LOG=debug`) to change the agent's log level. The systemd unit uses `info`.

## Development

```bash
cargo fmt --check
cargo clippy --workspace --all-targets -- -D warnings
cargo test --workspace
node --test tests/web/
```

The wire protocol is specified in [`docs/protocol.md`](docs/protocol.md). See the **[Documentation Hub](docs/README.md)**, **[Desqlo Aether Guide](docs/aether.md)**, and **[Raspberry Pi Guide](docs/raspberry-pi.md)** for visual walkthroughs and hardware setup. Design notes live in [`docs/superpowers/specs/`](docs/superpowers/specs/).

## Troubleshooting

- **Device shows only Shell + Files.** The agent found no usable desktop. Possible causes:
  - It is headless, or was run with `--headless` / built with `--no-default-features`.
  - It started before you logged in.
  - Portal consent was declined or timed out.
  - macOS permissions are missing.

  Check the agent log for `Wayland portal desktop unavailable`, `X11 desktop unavailable`, or `macOS desktop unavailable`. The Linux agent re-checks every 15 s: on X11 always; on GNOME Wayland always (via Mutter); on other Wayland desktops only if a portal restore token is saved. Otherwise, restart the agent.
  On GNOME, locking the screen ends desktop sharing (GNOME Shell inhibits remote access on the lock screen; the log shows `GNOME remote desktop paused (screen locked)`). The device retains only profile-permitted headless capabilities and Desktop returns automatically within ~15 s of unlocking.
- **Portal consent timed out (120 s)** or the restore token was revoked: stop the service, run `desqlo-agent run` in the foreground inside the desktop session, accept the dialog, then start the service again.
- **"Identity key changed … connection blocked".** The browser's pinned key no longer matches what the server reports. Re-enrolling with `--force` creates a *new* device entry, so a mismatch on an existing device is unexpected. Treat it as a possible server compromise or man-in-the-middle. Only click **Reset pinned key** if you know why the key changed. Then verify the new fingerprint against `desqlo-agent fingerprint` on the machine. Clearing site data in the browser also removes all pins.
- **403 when connecting.** Step-up is required. Touch your security key when prompted. If the tab wasn't focused, click the prompt to verify. Repeated failures usually mean `DESQLO_RP_ID` / `DESQLO_RP_ORIGIN` don't match the URL in the address bar.
- **503 when connecting.** The agent is offline. Check the agent service and its log.
- **Locked screen.** Desktop control is for unlocked, logged-in sessions. While the screen is locked you will see the lock screen or no frames, and you can't type into it. Unlock it locally, or use the Shell and Files tabs.
- **Enrollment fails with "invalid, expired, or already used token".** Tokens are single-use and expire after 24 h. Create a new one with `desqlo-server add-device`.
- **Forgot the password.** Run `desqlo-server init-admin` again against the same database. It updates the existing owner's password.

## Limitations

- There is no Windows agent.
- Desktop control does not work on login or lock screens (GDM, macOS loginwindow).
- Two-way clipboard transfers support plain text up to 64 KiB per gesture on timed Mac and Linux desktops. No background clipboard polling. Browsers may require a manual copy or paste when clipboard access is blocked.
- The desktop stream targets office, IDE and terminal work. Capture runs at roughly 15 Hz with bursts up to about 60 Hz during interaction or motion. [Adaptive pacing](docs/aether.md#adaptive-screen-pacing) limits queued screen updates when acknowledgements slow down. Actual frame rates depend on the host, content, viewer and network.
- Hiding the browser tab requests a screen pause. Returning to the Desktop panel requests a fresh image of the selected monitor. The session stays connected until disconnect, expiry or revocation. Use **Disconnect** to end access.
- There is only a single owner account, with no per-user access control.
