# Desqlo Anywhere

Use this when the desktop is behind a home router, carrier-grade NAT or a firewall that blocks inbound connections. The desktop and viewer initiate outbound connections. Neither needs a forwarded port. Neither needs a VPN or a third-party tunnel app. This preview requires a public Desqlo relay that you operate. There is no hosted relay included in the stable 0.5.0 download.

| Location | What to install | What to enter |
| --- | --- | --- |
| Public Ubuntu machine | Desqlo relay from the Linux archive | One public hostname during provisioning |
| Mac or Ubuntu PC you want to reach | Desqlo Server with its built-in host | Admin password on first setup, then choose the private setup file once |
| Browser on another computer or phone | Nothing | Scan the dashboard QR, sign in and verify the device |
| Other desktops on the same dashboard | Desqlo Agent | Existing gateway URL and one-time enrollment code |

![Server sharing a desktop via the Anywhere panel](images/server-anywhere.png)

## If you already have anywhere.json

1. Use a compatible Server build. For a fresh desktop install, extract the matching preview archive and run `sh install.sh 6` as a regular user. For an existing installation, use `sh install.sh 5` to preserve launchers, data and enrollment. Running apps keep their current version until relaunched. Avoid closing a working temporary tunnel until you have planned the transition.
2. On first launch set up **Account**. Starting a public route exposes a login page. Use a unique password. With the local gateway stopped, open **Anywhere** and choose **Browse**. Select the private `anywhere.json` from your own relay. If the file was transferred with broad permissions, restrict it with `chmod 600 /path/to/anywhere.json` first. Never import an untrusted file or paste its contents into chat.
3. Choose **Share this PC** and review the confirmation. This starts view-only access for signed-in viewers. Choose **Start gateway** instead if you only want to serve the dashboard and other enrolled devices. Activation authorizes public certificate issuance under the [Let's Encrypt Subscriber Agreement](https://letsencrypt.org/repository/).
4. When the status shows **Anywhere**, click **Dashboard QR**. It contains the HTTPS address only. Test on another network, for example a phone with Wi-Fi off. Stop on a certificate warning. Sign in, select **Connect** and compare the entire fingerprint against **This computer → Fingerprint**. Keep the same hostname and browser profile. A new hostname means a new browser pairing.
5. For keyboard, files or Aether, stop screen sharing and follow [Browser MFA](one-computer.md#unlock-input-and-aether). On a Mac the app doing the capture needs Screen Recording permission. Input control also needs Accessibility.

**Next time**, open Server and click **Share this PC**. Leave the file field blank. Confirm sharing. The app remembers the authenticated relay in a private file. **Stop HTTPS** disconnects viewers. **Forget relay** removes this computer's saved profile. It does not revoke copies of that credential or delete the device identity. Keep the original safe.

## Create a relay once on Ubuntu

Use a dedicated public machine with a reachable IPv4 address and systemd. You need administrative access there. Do not run this step on the private desktop.

1. Create an A record for a hostname you control, for example `desk.example.org`, pointing to the **relay** IPv4. Use DNS-only mode. Do not publish an AAAA record for an IPv4-only listener. If using a dynamic DNS service, update it on the relay. The desktop should never publish its home IP for this mode.
2. Permit inbound TCP **443** and **9443** on the public relay. Reserve 443 for HTTPS and [TLS-ALPN-01 validation](https://letsencrypt.org/docs/challenge-types/). Port 9443 accepts authenticated connectors. Restrict this port to known egress networks where practical. The desktop needs outbound access to the connector and HTTPS. For [direct UDP](#direct-udp), also allow inbound **UDP 3478** on the relay in both the cloud firewall and the operating system. The setup script leaves router and firewall settings unchanged.
3. Extract a verified matching Ubuntu preview archive on that machine. Review [the setup script](../packaging/linux/setup-relay.sh) and [the service](../packaging/linux/desqlo-relay.service). From the extracted folder run the following as your regular user, substituting your hostname.

```sh
sh setup-relay.sh desk.example.org
```

The helper asks before creating a dedicated service account, installing the relay and enabling the systemd service. It refuses to overwrite an existing installation. It stores the private relay identity in `/etc/desqlo-relay/owner.json` and creates `~/desqlo-relay/anywhere.json` for your desktop. The service can bind TCP 443 without running as root. The desktop setup file is a bearer credential for this relay. Keep both files private.

4. Transfer only the desktop file over a trusted channel. For example, from the desktop use an existing SSH account after confirming the server identity.

```sh
umask 077
scp user@desk.example.org:desqlo-relay/anywhere.json "$HOME/anywhere.json"
chmod 600 "$HOME/anywhere.json"
```

Return to the first section. Server chooses its local ports, checks the relay certificate against the profile, authenticates the connection and obtains its own browser-facing certificate. A bad replacement cannot overwrite the existing profile before authentication. The initial import times out after 45 seconds if authentication fails. Saved profiles keep retrying during temporary network outages.

## Direct UDP

On compatible preview builds, **Share this PC** with Anywhere automatically tries a direct path for encrypted screen updates and other agent replies. Keep the public relay running. Sign-in, device authorization, connection setup and all viewer requests, including mouse, keyboard and file uploads, still travel via the gateway. A direct path grants no extra privileges.

| Workspace indicator | What it means |
| --- | --- |
| **Relay** | The encrypted session uses the gateway. This is normal during setup or when direct UDP is unavailable. |
| **Direct UDP** | The browser and agent have negotiated a WebRTC data channel. Check the round-trip reading for a recent reply. |
| **Direct ↓** | A separately configured [WebSocket observer downlink](direct-downlink.md) is active. |

For a separately managed, already enrolled Agent, set `DESQLO_ICE_SERVER` in the Agent process to the **public relay hostname** without a scheme, path or port. The browser uses the dashboard hostname. Use the same relay for both. For example, to start a view-only agent in the foreground, run the following with your hostname.

```sh
DESQLO_ICE_SERVER=desk.example.org DESQLO_HOST_PROFILE=observer desqlo-agent run
```

Use one downlink configuration at a time. To keep a separately managed Agent on the gateway, unset both `DESQLO_ICE_SERVER` and `DESQLO_DIRECT_URL` in its service environment and restart it.

**Address visibility.** The relay includes a rate-limited STUN responder on UDP 3478. It returns the public address and port it sees to each requester. The browser and agent exchange candidate addresses inside the encrypted session and send UDP connectivity checks to open a path through their routers. Even a failed attempt can reveal network addresses to a connected peer. Desqlo filters private IPv4 host candidates before sending offers. Consider this before allowing viewers, including observers. Blocking only the STUN port does not guarantee address privacy.

**If UDP fails**, leave the session open. WebRTC restrictions, IPv6-only access, restrictive NAT or blocked UDP can prevent a direct connection. The public path uses IPv4 candidates and excludes private LAN targets. Before the switch the session stays on the relay. If an active direct path drops, the viewer automatically tries a fresh relay session with new keys and repeats access checks. You may need to unlock control again. Check the state of any interrupted operation before retrying. To try UDP again, disconnect and reconnect manually.

## Operations and limits

- **How traffic moves** — The browser reaches TCP 443 on the relay. The relay pairs each new connection with an authenticated outbound connection from Server. The browser's TLS traffic passes through to the desktop, which serves the web app. Encrypted session traffic starts on that path. The relay knows connection metadata and controls routing. Keep the relay, DNS and browser code distribution trusted.
- **Network changes** — Server replenishes a pool of outbound connections and retries with backoff. A relay restart interrupts existing streams. Reopen the same address and reconnect if needed. Confirmed Aether jobs remain on the running host. Stopping Server or the host ends locally managed sessions. A network blocking outbound TCP 9443 may prevent connection.
- **Scope** — Plan for one gateway per relay and enough relay bandwidth for all sessions if direct UDP fails. Browser logins through the relay share the gateway's loopback IP rate limit, so repeated failed sign-ins may temporarily affect other users.
- **Troubleshoot** — On the relay run `sudo systemctl status desqlo-relay` and `sudo journalctl -u desqlo-relay -n 40`. For a retry check outbound connectivity, the imported profile, the DNS record, and the public firewall. If connected but waiting for HTTPS, check TCP 443, public DNS and certificate issuance. Never disable browser certificate validation.
- **Stop or restart** — Use `sudo systemctl stop desqlo-relay` or `sudo systemctl restart desqlo-relay`. For a binary upgrade, stop the service, install the verified replacement with `sudo install -m 0755 ./bin/desqlo-server /usr/local/lib/desqlo-relay/desqlo-server`, and start it with `sudo systemctl start desqlo-relay`. Retain the existing private identity.
- **Revoke a leaked file** — Stop the public service. Generate a new identity with `./bin/desqlo-server relay-init desk.example.org --dir new-relay` in a private working directory. Replace the service credential with `sudo install -m 0600 -o desqlo-relay -g desqlo-relay new-relay/owner.json /etc/desqlo-relay/owner.json`, restart the service and privately transfer the new setup file. Retire obsolete copies. The hostname can stay the same.

## Reproduce the isolated tests

Build the matching Server and Agent and install the browser test dependencies in `tests/e2e`. With Chrome available, run `python3 tests/anywhere_smoke.py target/debug --browser`. This uses temporary accounts, a synthetic certificate, a headless observer and loopback listeners. It checks parallel connections, restart recovery and a verified browser session. Public DNS, real certificate issuance, ISP behavior and physical display permissions require separate acceptance checks.

For the separate loopback WebRTC check, run `npx playwright test udp.spec.mjs` in `tests/e2e` after building the debug binaries. The test exercises encrypted replies and relay recovery after a forced disconnect. Loopback results cannot establish whether two independent routers allow hole punching.
