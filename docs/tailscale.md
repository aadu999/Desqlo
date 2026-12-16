# Private connections with Tailscale

Desqlo can use [Tailscale Serve](https://tailscale.com/docs/reference/tailscale-cli/serve) as an optional private HTTPS gateway. The viewer and remote agents must have access to the same tailnet. The gateway still relays Desqlo traffic. A Tailscale peer listing does not prove that a computer runs Desqlo or belongs to the intended owner.

Install Tailscale on the gateway and enable its command-line interface. Sign in, enable MagicDNS and HTTPS certificates, and restrict access to the gateway on TCP 443 using your tailnet policy. Configure Serve permissions in Tailscale before using Desqlo. The app never requests administrator privileges to configure Tailscale.

## Mac and Linux desktops

1. Set up Server and Agent normally. If this computer already runs a Quick Tunnel that you need to keep, leave it running and test on another computer. Ending a Quick Tunnel releases its URL.
2. In Server, stop local serving and close any other Desqlo connector in this window. Open **Tailscale → Check network**. Compare the private hostname with your Tailscale devices. Use an unconfigured Serve host. Desqlo refuses an existing sharing configuration and never invokes a reset.
3. Choose **Start sharing** and confirm the private network audience. Server binds to loopback and starts its own foreground Serve connector. Choose **Open dashboard** or scan **Dashboard QR** from a device on your tailnet. The QR contains only the URL.
4. Sign in. Use the same HTTPS hostname and browser profile each time. A new origin, including a first switch from Cloudflare to Tailscale, needs its own browser pairing. Verify fingerprints and use the normal MFA flow. The connector grants no additional Desqlo permissions.
5. On another computer open **Agent → Enroll → Tailscale peers** before entering any code. Compare an address with Server, copy it into Gateway address and enter a one-time enrollment code from the verified gateway. Discovery reads the local Tailscale client and lists up to 32 online peers without contacting them.
6. **Stop sharing**, **Stop server** or closing Server ends this foreground route and the server. It disconnects viewers. Start sharing again to reuse the same hostname while the Tailscale machine name and tailnet remain unchanged. A closed browser alone has no effect on the connector.

## Headless Linux

Install the Tailscale CLI and jq. Run the helper as the owner of an existing, initialized gateway database with the old gateway stopped. The helper looks for a sibling desqlo-server binary, then checks PATH. Run these commands from the source checkout, or substitute the installed helper path.

```sh
scripts/desqlo-tailnet.sh status
scripts/desqlo-tailnet.sh peers
scripts/desqlo-tailnet.sh start "$HOME/.local/share/desqlo/quickstart/gateway.db" 8090
```

Use the actual database path and existing agent port. Keep the terminal open. Wait for Tailscale to report the private address before connecting. Ctrl+C stops both foreground processes. Existing agents keep their enrollment and need to be running separately. This helper does not change agent permissions.

## Troubleshooting

- **CLI unavailable** — confirm that the same desktop user can run `tailscale status --json`. Restart the desktop app after updating PATH.
- **No private hostname** — check that the node is online, signed in and has a MagicDNS name ending in .ts.net.
- **Sharing refused** — review `tailscale serve status` locally. Keep your existing configuration, or use another gateway computer. Desqlo does not modify background routes or use Funnel.
- **No connection from another device** — confirm the device is on the intended tailnet and its policy allows TCP 443. Check certificate provisioning and compare the exact hostname. Use normal Desqlo login and operator verification after reconnecting.
