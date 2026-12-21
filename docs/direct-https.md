# Direct HTTPS with Desqlo Server

This feature is in the development build. The stable 0.5.0 release predates it. A Mac or Linux desktop can run the dashboard and share itself in one Server window. The remote device needs only a browser. No VPN client, external reverse proxy or tunnel account is required.

## Choose the route

| Network | Setup |
| --- | --- |
| You have a public IPv4 and control of TCP 443 | Run Direct HTTPS on the computer you want to reach. |
| Your public IPv4 changes | Use the same setup with automatic DuckDNS updates or a DNS updater on your router. |
| Your ISP uses carrier-grade NAT or blocks inbound traffic | Use [Anywhere](anywhere.md) with your own relay or run Desqlo Server on a reachable computer you control. Use Agent on the private computer to join that gateway over outbound HTTPS. |
| You have a working tunnel or proxy | Keep its hostname and pairing. Use the existing route unless you intend to change origins. See [reverse proxy configuration](duckdns.md). |

In the first two cases the browser connects directly to the computer running Server, and the desktop host uses loopback. For other enrolled computers, Server relays the encrypted session. For UDP hole punching with a relay fallback see [Anywhere](anywhere.md#direct-udp). Dynamic DNS alone cannot make a private address reachable.

## Before turning on public access

1. Set a unique admin password in **Account** and keep your Mac or Linux session available. Starting Direct HTTPS exposes the login page publicly. Browser MFA gates privileged control separately. Keep the default view-only mode for initial verification.
2. Choose a public DNS name you control. Point its A record to the public IPv4 of the Server network or register a [DuckDNS name](https://www.duckdns.org/). Remove incompatible AAAA records. Use a stable LAN address for the Server computer.
3. Forward external **TCP 443** to the computer's **TCP 8443**. Allow that HTTPS port in the host firewall only where needed. Keep the local HTTP port private. A CDN or other service terminating TLS ahead of Server prevents the built-in [TLS-ALPN-01 challenge](https://letsencrypt.org/docs/challenge-types/).
4. Review the [Let's Encrypt Subscriber Agreement](https://letsencrypt.org/repository/). Activating Direct HTTPS authorizes certificate requests and renewal. Use a public hostname you are comfortable disclosing.

## Start and verify

![Direct HTTPS controls in Desqlo Server](images/server-direct.png)

1. With the gateway stopped, open **Direct HTTPS**. Enter the bare lowercase hostname, such as `desk.example.org`, and the local HTTPS port. Replace the example with your real name.
2. Leave the token empty for existing DNS. For a name like `desk.duckdns.org`, you may enter a DuckDNS token locally. Desqlo uses the [DuckDNS API](https://www.duckdns.org/spec.jsp) through system curl. It publishes your outbound IPv4 immediately and refreshes every five minutes. The token stays in memory and must be reentered after stopping. Never paste it into chat or a shell command.
3. Choose **Share this PC** to start view-only sharing, or **Start gateway** for the dashboard alone. Confirm only after reviewing what will be exposed. Keep Server running.
4. Watch the status line. If certificate issuance retries, check DNS, TCP forwarding and that no other service is terminating TLS. A loaded certificate confirms local readiness. Verify external reachability on a phone using mobile data. Scan **Dashboard QR** or visit the hostname over HTTPS without a port suffix. Stop on any certificate warning.
5. Sign in, compare the complete device fingerprint, then follow [browser pairing](one-computer.md#unlock-input-and-aether) for input and tasks. Keep your hostname and browser profile stable. Switching from a Quick Tunnel to a different origin requires a new pairing.

**Stop HTTPS** disconnects the gateway, stops local sharing managed by this window and ends updates. Remove the router rule and DNS record separately if retiring the service. Protect the certificate cache and its parent as private application data.

## Linux command line

Use an initialized database, an unprivileged account and an existing DNS record. The following command opts into the same agreement and starts only the gateway. Change the example paths and name first. Supply the same hostname to both identity options.

```sh
umask 077
mkdir -p "$HOME/.local/share/desqlo/acme"
desqlo-server --db "$HOME/.local/share/desqlo/gateway.db" serve \
  --listen 127.0.0.1:8090 --rp-id desk.example.org \
  --rp-origin https://desk.example.org \
  --direct-https 0.0.0.0:8443 --acme-cache "$HOME/.local/share/desqlo/acme"
```

The cache must have an absolute path and owner-only access. Keep it across restarts. The CLI does not update DNS. Use Ctrl+C for graceful shutdown.
