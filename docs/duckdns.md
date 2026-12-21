# Reach Desqlo at a stable HTTPS address

For built-in TLS without a separate proxy, use [Direct HTTPS](direct-https.md). This page describes the alternative for an existing proxy.

Use **Reverse proxy** on the Mac or Linux computer running Server when you own an HTTPS reverse proxy and want a consistent address. A remote viewer only needs a browser. Each computer sharing a desktop still needs a running host process.

Choose the address before pairing your browser. Switching from a Quick Tunnel to another hostname changes the browser origin and requires a new browser pairing. Keep any existing tunnel you depend on running until you have planned the cutover and have local access.

## Pick a route

- **Existing DNS** — Enter your hostname and leave the token empty. Your DNS provider or router manages address changes. No request goes to DuckDNS.
- **DuckDNS** — Register a name with [DuckDNS](https://www.duckdns.org/). Use this option only if the gateway's outbound public IPv4 address is the one your proxy should use. The hostname will publicly identify that address. A VPN or another upstream proxy can cause the wrong address to be published.
- **No inbound connectivity** — If your ISP uses carrier-grade NAT or you cannot accept inbound HTTPS traffic, run Server on a reachable computer and join it with Agent, or use a named Cloudflare Tunnel. Dynamic DNS maps a name to an address. It cannot open ports, traverse NAT or establish direct peer connections. The Desqlo gateway still relays sessions.

## Configure the proxy

Run a trusted HTTPS reverse proxy on the same computer as Server. Allow inbound HTTPS on TCP 443 to the proxy only. Where applicable, configure the router to forward that port to the proxy. Support certificate issuance and renewal using your proxy's documented challenge method. Never expose the Desqlo loopback ports to the Internet.

For example, this [Caddy configuration](https://caddyserver.com/docs/quick-starts/reverse-proxy) forwards HTTP and WebSocket traffic to the dedicated local proxy port. Replace the hostname with one you control.

```caddyfile
desk.duckdns.org {
    reverse_proxy 127.0.0.1:9080
}
```

Use the same port in the proxy and in Server. Reserve it for Desqlo. A proxy left running can forward to another program that later occupies the port. Preserve the Host and Origin headers and WebSocket upgrades. Avoid logging credentials, request bodies or cookies. Desqlo does not configure the proxy, certificates, firewall or router.

## Start and verify

1. On the gateway computer, open **Server → Reverse proxy**. Enter the lowercase **Hostname** without a scheme, port or path. Set **Proxy port** to `9080` or your matching unused local port.
2. For automatic updates, enter your **DuckDNS token** locally. Use a single hostname like `desk.duckdns.org`. Treat the account token as a secret. Keep it out of command lines, screenshots and support messages.
3. Choose **Start HTTPS**. For DuckDNS, the app uses [the HTTPS update API](https://www.duckdns.org/spec.jsp) to publish your public IPv4 address immediately, then every five minutes while active. This requires `/usr/bin/curl`. The token goes to curl through standard input and is not saved by Desqlo. Enter it again on the next start.
4. Check that DNS resolves to your expected address and the proxy has a valid certificate. From a different network visit the HTTPS URL or scan **Dashboard QR**. An accepted DNS update alone proves neither certificate validity nor reachability. If you see a certificate warning, stop and check the hostname and proxy.
5. Sign in, compare the host fingerprint and connect view-only first. For control follow the [browser MFA guide](aether-guard.md#remember-a-browser-with-an-authenticator). Return using the same browser profile and hostname.

If an update fails, check your IPv4 connection and token. A failed refresh retries at the next interval. Check for stale IPv6 records separately. Use **Stop HTTPS** to stop the local route and future updates. The last DNS record remains published. Remove it in DuckDNS and disable the proxy route when retiring the service.
