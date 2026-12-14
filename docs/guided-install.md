# Guided Desqlo setup

Open a terminal on the computer you want to connect. Run as the signed-in user. This command downloads and executes code from the current main branch. Review [the bootstrap](../site/install.sh), [guided setup](../scripts/guided_install.sh) and [dependency installer](../scripts/ubuntu_install.sh) before running it. For a fixed revision, use a reviewed local checkout and run `sh scripts/guided_install.sh` instead.

```sh
curl -fsSL https://raw.githubusercontent.com/aadu999/Desqlo/main/site/install.sh | sh
```

The first prompt defaults to cancel. After confirmation, the installer downloads a fresh checkout under `~/.local/share/desqlo/source.*` and prints its path and commit. Keep this path for restarts. The source build can take several minutes and needs several GB of free space. It uses Cargo.lock and may execute dependency build scripts. Only package installation on Linux uses sudo.

| Host | Requirements |
| --- | --- |
| macOS | Apple Command Line Tools, plus Homebrew or an existing stable Rust toolchain and Python 3.10+ with Tk 8.6. Run `xcode-select --install` if needed. Existing Desqlo apps in ~/Applications must be moved aside before reinstalling. Keep Python installed. |
| Ubuntu 22.04+ | curl, Python 3, APT and sudo. Use Xorg on 22.04 or choose headless. See [Ubuntu notes](ubuntu.md). |
| Debian 12+ or Raspberry Pi OS 64-bit | Experimental source build. Use a 64-bit x86 or ARM system with sufficient RAM. Prefer headless on a Pi. |
| Phone, tablet, Windows | Open an existing gateway in a browser. These devices do not use this host installer. |

## Choose one mode

1. **Local pair** installs Server, Agent and Command Center. Enter a device name and set a new hidden admin password of at least 12 characters when prompted. The installer pairs this computer using a single-use code without displaying it. The gateway listens on loopback. On macOS grant screen recording locally to share the desktop. On Wayland respond to the portal when prompted.
2. **Join an existing gateway** installs the launchers and opens Agent. Generate a fresh pairing code on the original gateway. Enter the trusted HTTPS address and code in Agent, confirm the address and start view-only. No second gateway is started.
3. **Headless pair** uses the local pairing flow without desktop capture. Use this for SSH sessions or a machine without a monitor.

For a local pair keep the terminal open. Sign in as admin at [localhost](http://localhost:8090), register a security key and compare the device fingerprint with the terminal. Check the device is online. Remote access from a second device requires a separately configured HTTPS route and matching gateway origin. The installer creates no public tunnel, remote operator grant or login service.

## Stop and restart

Open the installed Agent or Server app. Both have **Stop server** and **Stop agent** at the top. Processes started individually from the launchers stop independently. When the status reads **Paired**, either button asks before stopping both. Ctrl+C in the supervisor terminal also stops both. Stopping preserves the account, database and pairing.

From the printed source directory use `python3 scripts/ubuntu_setup.py --stop` for the supervised pair on either platform. Restart with `python3 scripts/ubuntu_setup.py` or add `--headless` for the headless build. Use the same Python 3.10+ interpreter and original port. You can also start the server and agent individually in the apps. To retry a failed dependency install from this directory use `sh scripts/guided_install.sh`.

The top controls cover the updated personal launchers and supervisors. For older or directly launched binaries use Ctrl+C in their original terminal. For a managed Ubuntu installation use the app icon’s service actions, `systemctl --user stop desqlo-agent.service` or `sudo systemctl stop desqlo-server.service`. For the macOS login service choose **Stop login agent** in Agent. Service stops leave the next login or boot policy intact.
