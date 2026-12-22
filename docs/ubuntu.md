# Native desktop installation

Use [the one-line installer](guided-install.md) for the prebuilt Server and Agent. Choose 5 for upgrades. The following checkout-based workflow is for development.

# Desqlo on Ubuntu

Use this guide for a personal gateway and an agent on **the same Ubuntu computer running 22.04 or newer**. The gateway binds to loopback. The desktop agent shares the signed-in desktop with authenticated viewers in observer mode. It does not grant keyboard, mouse, clipboard, files, shell or CLI execution. Use headless mode to avoid desktop capture.

If you already have a gateway on a Mac or another computer and only want to connect Ubuntu to it, skip to [Join an existing gateway](#join-an-existing-gateway). Creating a second server will give you a separate device list.

For the shortest setup, use the [interactive one-line installer](guided-install.md). The manual steps below also support custom ports, generated passwords and reviewed local source.

## Choose a desktop session

| Ubuntu | Desktop build | Headless |
| --- | --- | --- |
| 22.04 | Xorg. At login select your account, use the gear menu to choose **Ubuntu on Xorg**, then sign in. XWayland inside a Wayland session cannot expose the whole desktop. | Supported |
| 24.04 | X11 and Wayland backends. Wayland requires compositor and portal support. | Supported |
| Other versions newer than 22.04 | Source installer accepts these systems. Verify dependencies and capture locally. | Build from source |

On 22.04 the installer selects `--no-default-features --features desqlo-agent/desktop` for the desktop agent. No newer PipeWire packages are required. If Rust is absent it uses the [official Rust bootstrap binary](https://rust-lang.github.io/rustup/installation/other.html) and checks its published SHA-256 before running it as your user. For an existing outdated distro Cargo, install stable Rust before starting. The prebuilt packages of older releases can still be headless-only.

## First installation from current main

Use a normal user account. You need an internet connection, permission to install Ubuntu packages, and enough disk space to compile Rust. Only the APT steps use sudo. Do not run the installer itself with sudo. Review the checkout before building. Rust builds can execute project and dependency code.

1. Open Terminal in Ubuntu. Install Git if missing and clone the repository. For an existing checkout, use its directory and review local changes before updating.

   ```sh
   sudo apt-get update
   sudo apt-get install git
   git clone --branch main https://github.com/aadu999/Desqlo.git
   cd Desqlo
   git rev-parse HEAD
   python3 scripts/ubuntu_setup.py --check
   ```

2. Choose **one** first-run command.

   | Goal | Command |
   | --- | --- |
   | Desktop, choose your own admin password | `./scripts/ubuntu_install.sh` |
   | Desktop, generate a private first-login password | `./scripts/ubuntu_install.sh --generate-password` |
   | No desktop or SSH-only host | `./scripts/ubuntu_install.sh --headless --generate-password` |
   | Different local port and device name | `./scripts/ubuntu_install.sh --port 8091 --label "Studio Ubuntu"` |

   The installer checks for conflicting local state, installs the native dependencies and selects stable Rust through rustup when available. It builds the locked server and agent, installs per-user applications and starts both processes. The first build can take a while. Keep the terminal open. APT may require the owner's password. If Cargo is installed without rustup, ensure the toolchain supports this checkout.

3. For interactive setup, choose an admin password of at least 12 characters at the hidden prompts. With `--generate-password`, only the owner should open `~/.local/share/desqlo/quickstart/first-login.txt` in a private local editor. Save it in a password manager and remove the file once saved. The file contains plaintext, is created with owner-only permissions and is never regenerated on restart. Never paste its contents into a chat or shared terminal.

4. Wait for **Observer started**. The installer generates a one-use local pairing token, pipes it into the agent and records its public fingerprint. It never prints the token. The startup message indicates that the agent sent its authentication response. Verify acceptance by checking that the device appears **Online** in the dashboard.

5. Open [http://localhost:8090](http://localhost:8090) or the printed localhost URL. Sign in as **admin**, register a security key in Settings and keep using the same hostname. Click **Connect** and compare the full fingerprint with the terminal before confirming. Stop on a mismatch. Check the **View only** badge. A headless observer opens Aether without desktop video.

6. Open **Aether → Coding tools**. The installer enables encrypted tool-name discovery. **Refresh agents** scans known launchers. A detected tool can be signed out or unavailable for execution. To show names on dashboard cards too, use the graphical Agent launcher and explicitly select **Dashboard and Aether** after stopping the supervised instance. That choice shares names with the gateway and inventory readers.

## Remember a browser

For optional remote control, stop the supervisor after the first connection. Open the Server and Agent launchers separately, start the same personal gateway, and follow [Browser access](aether-guard.md#remember-a-browser-with-an-authenticator). The combined supervisor always starts an observer.

## Restart, stop and update

Use **Stop agent** or **Stop server** in either launcher and confirm stopping the paired processes. Alternatively press Ctrl+C in the installer terminal or run `python3 scripts/ubuntu_setup.py --stop` from the checkout. This setup does not install a login service. Restart without recompiling, using the original port and mode.

```sh
cd Desqlo
python3 scripts/ubuntu_setup.py
# For an earlier headless setup on port 8091
python3 scripts/ubuntu_setup.py --headless --port 8091
```

Use the matching command only. The original device identity, admin account and dashboard history are reused. The supervisor stops the other process if either exits. Keep the session open. Press **Super** and search for **Desqlo** to find Server, Agent and Command Center. The first two provide separate graphical controls. Avoid starting duplicate instances while the supervisor is running.

For upgrades, stop the processes first. Back up the entire private quickstart and agent configuration directories to protected storage, including any SQLite sidecar files. Never commit the backup. Check `git status`, update a clean checkout with `git pull --ff-only origin main`, review the revision and rerun the same install command. A tagged release can predate the workflows on main. For matching prebuilt Linux binaries from a [verified archive](../README.md#verify-a-release), install the runtime packages first and use `python3 scripts/ubuntu_setup.py --install --bin-dir /absolute/path/to/bin`. Both executables must be named `desqlo-server` and `desqlo-agent`. Never mix binaries from unrelated releases.

| Location | Purpose |
| --- | --- |
| `~/.local/bin/` | Per-user binaries and setup commands |
| `~/.local/share/applications/` | Desktop entries, or the corresponding XDG data directory |
| `~/.local/share/desqlo/quickstart/gateway.db` | Local gateway database |
| `~/.local/share/desqlo/quickstart/ubuntu-pair` | Original port and public fingerprint |
| `~/.config/desqlo-agent/config.json` | Private device identity, under XDG_CONFIG_HOME if set |

To remove only the per-user applications, stop the supervisor and run `./packaging/linux/install-desktop.sh --uninstall`. Preserve the data and identity until you have decided how to retire the device.

## Join an existing gateway

Do not run the combined installer for this route. Install the [Ubuntu agent package or verified archive](../README.md#install-on-ubuntu) matching the host. For current source with the build dependencies installed, use `cargo build --release --locked -p desqlo-agent` then `./packaging/linux/install-desktop.sh`.

1. On the trusted server, stop local screen sharing. In the development build, open **Server → Gateway → Add another computer**. Leave **Name (optional)** blank to generate a label or enter a name for Ubuntu. Choose **Create pairing code**. Use a private channel. The code is single-use and lasts five minutes. See [Dashboard controls](one-computer.md#dashboard-controls) for the loopback port and startup options.
2. On Ubuntu open **Desqlo Agent → Enroll**. Enter the exact HTTPS gateway origin and code, then choose **Pair this computer**. Never use the Ubuntu machine's localhost for a gateway running on another computer.
3. Choose a discovery scope and **View only**. In the dashboard compare the device fingerprint before trusting it. A changing Quick Tunnel hostname can break a remote enrollment. Prefer a stable domain for long-lived deployments.

## Troubleshooting

| Symptom | What to check |
| --- | --- |
| Existing or incomplete pairing | Do not delete the configuration or use force enrollment. Use the original setup method. Check the recorded port and verify the existing device fingerprint locally. |
| Address in use | Stop the duplicate instance. For a new pair choose another unprivileged port. A managed system gateway and a personal gateway use separate databases. |
| Rust or APT conflict | The wrapper refuses package removals. Check the Ubuntu universe repository, Rust toolchain and native dependencies in the [installer](../scripts/ubuntu_install.sh). Avoid mixing distro Cargo with rustup shims. |
| Interrupted build or no space | Free space and rerun from the same checkout. A completed initialization reuses its existing database. If pairing was interrupted after identity creation, verify the device manually before recovery. |
| No desktop, black screen or clipboard | Start inside the signed-in graphical session and allow the desktop portal prompt where needed. The desktop build uses PipeWire or X11. The installer includes xclip, wl-clipboard and procps. Clipboard control requires an authorized operator. Wayland support varies by compositor. |
| Agent tools missing | Run `~/.local/bin/desqlo-agent inspect` as the agent account. Check PATH, executable permissions and `agy` for Antigravity. GUI-only installations may lack a CLI. |
| Start task disabled | This is expected for observers. Follow [operator pinning](aether-guard.md#restrict-a-window-to-one-browser) and [trusted launcher setup](agent-workspace.md) in a dedicated environment. Operator access includes shell and file access. |
| Ubuntu 22.04 | Check `echo "$XDG_SESSION_TYPE"` for x11. For Wayland, use a newer supported Ubuntu desktop or run headless. |

## Ask a coding agent to do it

The repository ships the [desqlo-ubuntu skill](../.agents/skills/desqlo-ubuntu/SKILL.md) for Codex, Copilot, Antigravity and OpenCode. Open the reviewed checkout and reload your client. You can use the following request.

> Use desqlo-ubuntu to install the current checkout, configure a private local gateway, generate a private login file, pair this desktop as an observer and verify the sign-in page. Keep it running and report the fingerprint and restart command. Never print credentials.

The owner handles any sudo authentication, retrieval of the private password and browser trust. The local pairing step requires no manual transfer of credentials.
