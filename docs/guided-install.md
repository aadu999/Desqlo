# Guided Desqlo setup

Run as your regular user on the computer you want to add. The [installer](../site/install.sh) retrieves prebuilt packages from [v0.4.0-rc.1](https://github.com/aadu999/Desqlo/releases/tag/v0.4.0-rc.1). Review it before executing code from main. See the [illustrated handbook](https://desqlo.pages.dev/docs/) for screenshots.

```sh
curl -fsSL https://raw.githubusercontent.com/aadu999/Desqlo/main/site/install.sh | sh
```

Press Enter at the first prompt to cancel. The script determines the platform, architecture and display mode. It verifies the checksum list against a pinned SHA-256, then validates the selected archive before unpacking. Unsupported combinations stop without a source build. Only Linux runtime package installation uses sudo.

| Host | Requirements |
| --- | --- |
| macOS | Intel or Apple silicon. Python 3.10+ with Tk 8.6, optionally installed via Homebrew. Use option 5 to upgrade only the Server launcher. Keep Python installed. |
| Ubuntu 22.04+ | curl, Python 3.10+, APT and sudo. Use Xorg on 22.04 or choose headless. See [Ubuntu notes](ubuntu.md). |
| Debian 12+ or Raspberry Pi OS | Experimental. Use Xorg on Debian x86-64. Select headless on ARM64 or ARMv7 Pi OS. |
| Phone, tablet, Windows | Open an existing gateway in a browser. These devices do not use this host installer. |

## Choose one mode

1. **Local pair** installs Server, Agent and Command Center. Enter a device name and set a new hidden admin password of at least 12 characters when prompted. The installer pairs this computer using a single-use code without displaying it. The gateway listens on loopback. On macOS grant screen recording locally to share the desktop. On Wayland respond to the portal when prompted.
2. **Join an existing gateway** installs only the agent and its tools, then opens Agent. Generate a fresh pairing code on the original gateway. Enter the trusted HTTPS address and code in Agent, confirm the address and start view-only. No second gateway is started.
3. **Headless pair** uses the local pairing flow without desktop capture. Use this for SSH sessions or a machine without a monitor.
4. **Headless agent only** joins an existing HTTPS gateway and starts an observer without desktop capture.

5. **Upgrade Server controls only** installs the [native panel](../native/server-panel/README.md) on a per-user desktop installation. Existing device identities and the Agent stay in place.

Desktop modes 1 and 5 offer local access, Quick Tunnel or named Cloudflare Tunnel. When needed, approve installation of a verified user-local cloudflared. Confirm **Start tunnel** in Server, then open Agent separately and start view-only. Use **Advanced setup** for issuing a pairing code. For a headless pair leave the installer terminal open. [Illustrated steps](https://desqlo.pages.dev/docs/#server-panel)

## Stop, restart and password reset

**Stop tunnel** blocks forwarding and closes active streams. Quick mode keeps its connector alive to reserve the temporary URL. **Restart tunnel** resumes sharing at the same URL. Ending the test, closing Server or losing the connector releases a Quick URL. Use a named tunnel for persistence across reboots. Provide the hostname and tunnel UUID with local credentials in `~/.cloudflared/<UUID>.json` and configure DNS beforehand.

To recover the admin account, stop the personal gateway, choose **Reset admin password** on that computer and confirm the new password twice. This signs out all sessions and preserves enrollment, passkeys and MFA pairing. Restart sharing and unlock again. The panel controls only processes it launches. Leave an existing Quick Tunnel under its original supervisor if retaining that URL is essential.

To restart a desktop pair, start Server and Agent separately in the installed apps. Headless users can run the installed server against the existing database and start the agent with `run --headless`. See [maintenance](https://desqlo.pages.dev/docs/#stop). For an explicit developer build, use the [manual source guide](ubuntu.md#first-installation-from-current-main).

The top controls cover the updated personal launchers and supervisors. For older or directly launched binaries use Ctrl+C in their original terminal. For a managed Ubuntu installation use the app icon’s service actions, `systemctl --user stop desqlo-agent.service` or `sudo systemctl stop desqlo-server.service`. For the macOS login service choose **Stop login agent** in Agent. Service stops leave the next login or boot policy intact.
