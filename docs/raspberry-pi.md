# Desqlo on Raspberry Pi

Desqlo provides prebuilt Raspberry Pi release packages (`.deb` and `.tar.gz`) for both **64-bit (`arm64` / `aarch64`)** and **32-bit (`armhf` / `armv7`)** Raspberry Pi OS and Ubuntu ARM hosts.

## Which Package Should I Choose?

| Device / OS | Architecture | Package variant | Included capabilities |
|---|---|---|---|
| Pi 4 / Pi 5 / CM4 / Pi 3 (64-bit Ubuntu 24.04 ARM64) | `aarch64` (`arm64`) | `ubuntu-24.04-arm` (`desqlo-agent` desktop **or** `desqlo-agent-headless`, `desqlo-server`, `aether-mcp`) | Desktop + Shell + Files + Aether |
| Pi 3 / Pi 4 / Pi 5 / Zero 2 W (64-bit Raspberry Pi OS Bookworm or Trixie / Debian 12+, glibc ≥ 2.35) | `aarch64` (`arm64`) | `rpi-arm64` (`desqlo-agent-headless`, `desqlo-server`, `aether-mcp`) | Shell + Files + Gateway + MCP |
| Pi 2 / Pi 3 / Pi 4 / Zero 2 W (32-bit Raspberry Pi OS Bookworm or Trixie `armhf`) | `armv7` (`armhf`) | `rpi-armv7` (`desqlo-agent-headless`, `desqlo-server`, `aether-mcp`) | Shell + Files + Gateway + MCP |

> **Why `rpi-arm64` / `rpi-armv7` target glibc 2.35:** Raspberry Pi OS Bookworm (Debian 12) ships glibc 2.36 while Ubuntu 24.04 ships glibc 2.39. Cross-compiling the Raspberry Pi release bundles on Ubuntu 22.04 ensures `desqlo-agent-headless`, `desqlo-server`, and `aether-mcp` run natively on Debian Bookworm/Trixie and Ubuntu 22.04+ without glibc version errors. If you want **full GUI desktop capture** on Raspberry Pi 4/5 with Raspberry Pi OS Bookworm, build natively on the Pi itself (see [Building directly on Raspberry Pi](#building-directly-on-raspberry-pi) below).

---

## Quick Install on Raspberry Pi (Agent)

### Option A: `.deb` package (recommended)

```bash
# 64-bit Raspberry Pi (Bookworm/Trixie headless Shell + Files):
sudo apt install ./desqlo-agent-headless_*_arm64.deb

# OR 64-bit Ubuntu 24.04 ARM64 Desktop (full screen capture + input + launcher):
sudo apt install ./desqlo-agent_*_arm64.deb

# OR 32-bit Raspberry Pi OS (armv7 / armhf):
sudo apt install ./desqlo-agent-headless_*_armhf.deb
```

### Option B: `.tar.gz` bundle (no root required)

```bash
mkdir -m 700 desqlo-install && cd desqlo-install
tar xzf ../desqlo-0.6.0-linux-aarch64-rpi-arm64.tar.gz
sh install.sh 4
```

Check the archive against the [release checksums](https://github.com/aadu999/Desqlo/releases/tag/v0.6.0) before unpacking. Use `linux-armv7-rpi-armv7` for 32-bit systems. Option 4 installs the headless Agent only. Option 3 adds Server and Aether MCP. The archive installs `~/.local/bin/desqlo-agent-headless`, so use that path in place of `desqlo-agent` in the package instructions below. For a graphical desktop, use Ubuntu 24.04 ARM64 Desktop. Option 1 in the [one-line installer](https://desqlo.pages.dev/docs/#install) installs one Server app with a built-in host. For separate Server and Agent launchers, use option 1 of the Ubuntu desktop archive’s install script. Existing two-app installations keep their launchers on upgrade.

---

## Enroll & Run Unattended on a Headless Raspberry Pi

1. On your Desqlo server, generate an enrollment token:
   ```bash
   desqlo-server add-device rpi-lab
   ```
2. On the Raspberry Pi:
   ```bash
   desqlo-agent enroll --server https://dv.adarsh.one --token DESQLO_ENROLL_xxxxxxxx
   desqlo-agent fingerprint
   desqlo-agent install-service
   ```
3. Enable systemd user lingering so the agent starts at boot and stays online even with no HDMI monitor or interactive SSH login:
   ```bash
   sudo loginctl enable-linger "$USER"
   systemctl --user enable --now desqlo-agent.service
   systemctl --user status desqlo-agent.service
   ```

---

## Hosting `desqlo-server` on a Raspberry Pi Gateway

A Raspberry Pi 4/5 makes an ideal low-power, always-on Desqlo gateway behind a Cloudflare Tunnel:

```bash
sudo apt install ./desqlo-server_*_arm64.deb
sudo systemctl edit desqlo-server
```

Add your tunnel hostname in the override editor:

```ini
[Service]
Environment=DESQLO_RP_ID=dv.adarsh.one
Environment=DESQLO_RP_ORIGIN=https://dv.adarsh.one
Environment=DESQLO_REQUIRE_STEPUP=false
```

Initialize the owner account, enable the service, and point `cloudflared` at `http://127.0.0.1:8090`:

```bash
sudo -u desqlo desqlo-server --db /var/lib/desqlo/desqlo.db init-admin --username admin
sudo systemctl enable --now desqlo-server
```

---

## Building Directly on Raspberry Pi (Including Bookworm GUI Capture)

To compile the full desktop agent (`--features desktop`) directly on Raspberry Pi OS 64-bit (`Bookworm` / `Trixie`):

```bash
sudo apt update
sudo apt install -y build-essential pkg-config clang libclang-dev \
  libpipewire-0.3-dev libspa-0.2-dev libxkbcommon-dev libdbus-1-dev

curl https://sh.rustup.rs -sSf | sh -s -- -y
source "$HOME/.cargo/env"

git clone https://github.com/aadu999/Desqlo.git
cd Desqlo
cargo build --release -p desqlo-agent -p desqlo-server -p aether-mcp
```

For headless-only builds on a Raspberry Pi Zero 2 W or older 32-bit Pi, skip PipeWire/clang dev headers and compile:

```bash
cargo build --release -p desqlo-agent --no-default-features
```

For Pi Zero 2 W (512 MB RAM), cross-compiling from an x86_64 PC using `make-dist.sh --build --target armv7-unknown-linux-gnueabihf --headless-only` is much faster than native compilation on the board.
