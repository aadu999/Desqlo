# Private connections with Tailscale

Desqlo can use [Tailscale Serve](https://tailscale.com/docs/reference/tailscale-cli/serve) as an optional private HTTPS gateway. The viewer and remote agents must have access to the same tailnet. The gateway still relays Desqlo traffic. A Tailscale peer listing does not prove that a computer runs Desqlo or belongs to the intended owner.

Install Tailscale on the gateway and enable its command-line interface. Sign in, enable MagicDNS and HTTPS certificates, and restrict access to the gateway on TCP 443 using your tailnet policy. Configure Serve permissions in Tailscale before using Desqlo. The app never requests administrator privileges to configure Tailscale.

## Choose which computers need software

- **Your laptop or phone** needs the Tailscale client and a browser. Open the private dashboard to connect. You can skip Desqlo Agent on this device unless you want to share it too.
- **The gateway** runs Desqlo Server and the Tailscale client. For the shortest path to one desktop, run the gateway and the sharing process on that desktop.
- **Additional computers** need the Tailscale client to reach a private gateway and Desqlo Agent to share their own desktops or run tasks. Their sessions still pass through the gateway.

## Mac and Linux desktops

1. Set up Server on the computer you want to reach. If this computer already runs a Quick Tunnel that you need to keep, leave it running and test on another computer. Ending a Quick Tunnel releases its URL.
2. In Server, stop local serving and close any other Desqlo connector in this window. Open **Tailscale → Check network**. Compare the private hostname with your Tailscale devices. Use an unconfigured Serve host. Desqlo refuses an existing sharing configuration and never invokes a reset.
3. In builds with **This computer**, choose **Share this PC** to start a view-only host and show its dashboard QR. Choose **Start gateway** if you only need the dashboard. On 0.5.0 use **Start sharing** and run the Agent separately. Confirm the private network audience. Server binds to loopback and starts its own foreground Serve connector. Choose **Open dashboard** or scan **Dashboard QR** from a device on your tailnet. The QR contains only the URL.
4. Sign in. Use the same HTTPS hostname and browser profile each time. A new origin, including a first switch from Cloudflare to Tailscale, needs its own browser pairing. Verify fingerprints and use the normal MFA flow. The connector grants no additional Desqlo permissions.
5. On another computer open **Agent → Enroll → Tailscale peers** before entering any code. Compare an address with Server, copy it into Gateway address and enter a one-time enrollment code from the verified gateway. Discovery reads the local Tailscale client and lists up to 32 online peers without contacting them.
6. **Stop sharing**, **Stop server** or closing Server ends this foreground route and the server. It disconnects viewers. Start sharing again to reuse the same hostname while the Tailscale machine name and tailnet remain unchanged. A closed browser alone has no effect on the connector.

## Is the connection peer-to-peer?

In **Server → Tailscale**, choose **Check network**, copy one online peer name into **Online peer**, then choose **Check path**. Select the computer or phone you use for viewing. The helper also accepts a complete listed HTTPS address. It checks the current local peer list and sends two Tailscale pings to that peer's overlay address. No other peer is probed. Results omit the public IP and port.

- **Direct peer-to-peer** means the last reply used a direct Tailscale connection.
- **DERP relay** or **Peer relay** means Tailscale used a fallback. Try again after a few seconds. A connection can switch to a direct path.
- **Unknown path** means no usable reply was received or the CLI output was unrecognized. Check both clients and retry.

This diagnostic checks a single network hop. It cannot verify browser login, TCP 443 access, host identity or a permanent route. Desqlo uses the installed Tailscale overlay for [direct and relayed connections](https://tailscale.com/kb/1257/connection-types). It does not implement a separate VPN. Check [the Tailscale ping command](https://tailscale.com/docs/reference/tailscale-cli#ping) for details.

## Headless Linux

Install the Tailscale CLI, jq and coreutils (for timeout). Run the helper as the owner of an existing, initialized gateway database with the old gateway stopped. The helper looks for a sibling desqlo-server binary, then checks PATH. Run these commands from the source checkout, or substitute the installed helper path.

```sh
scripts/desqlo-tailnet.sh status
scripts/desqlo-tailnet.sh peers
# Substitute one online peer from the preceding list.
scripts/desqlo-tailnet.sh probe laptop.lab.ts.net
scripts/desqlo-tailnet.sh start "$HOME/.local/share/desqlo/quickstart/gateway.db" 8090
```

Use the actual database path and existing agent port. Keep the terminal open. Wait for Tailscale to report the private address before connecting. Ctrl+C stops both foreground processes. Existing agents keep their enrollment and need to be running separately. This helper does not change agent permissions.

## Troubleshooting

- **CLI unavailable** — confirm that the same desktop user can run `tailscale status --json`. Restart the desktop app after updating PATH.
- **No private hostname** — check that the node is online, signed in and has a MagicDNS name ending in .ts.net.
- **Sharing refused** — review `tailscale serve status` locally. Keep your existing configuration, or use another gateway computer. Desqlo does not modify background routes or use Funnel.
- **No connection from another device** — confirm the device is on the intended tailnet and its policy allows TCP 443. Check certificate provisioning and compare the exact hostname. Use normal Desqlo login and operator verification after reconnecting.
