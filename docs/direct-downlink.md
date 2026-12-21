# Direct observer downlink (experimental)

This page covers the manually configured WebSocket path. For automatic UDP negotiation see [Anywhere](anywhere.md#direct-udp). Without a direct path every application packet travels through the gateway. On a LAN or routed private network you can give the browser a shorter path for encrypted agent replies, including screen tiles. The browser continues to send **all** requests, acknowledgements and keepalives via the authenticated gateway. A gateway is always required.

The viewer automatically selects a configured endpoint by device fingerprint for browser observer sessions. It requires a reachable endpoint. There is no LAN scan, NAT traversal, TURN or direct control. Trusted operators and older clients stay on the relay.

![Network diagnostics on an isolated test link with injected delay and packet drops](images/network.png)

## Single-device setup

Use an agent host with a trusted TLS reverse proxy and a dedicated DNS name reachable from the viewer. Keep it private. The proxy and gateway are separate endpoints. A proxy running at the gateway would forfeit much of the routing benefit.

1. Set `DESQLO_DIRECT_URL=wss://studio.example.com/desqlo/downlink` on **both** the gateway and the intended agent. Replace the hostname with your own. Use a lowercase canonical DNS name, optional nondefault port and exactly the path shown. The gateway embeds this URL in the public sign-in page and allows it in the page's connection policy. Do not put secrets in it.
2. On the **agent** set `DESQLO_HOST_PROFILE=observer`, `DESQLO_DIRECT_PORT=9191` and `DESQLO_VIEWER_ORIGIN=https://fleet.example.com`. The last value is the exact browser origin of your gateway, without a trailing slash. Choose an unused unprivileged local port.
3. On that host, have the proxy forward only WebSocket upgrades for `/desqlo/downlink` to `127.0.0.1:9191`, retaining the path and original Origin. Use a valid TLS certificate. Disable upstream retries, active health checks on that port and request body or frame logging. Do not forward cookies. The agent listens on loopback only during negotiation and accepts a single connection. A health check could consume that attempt.
4. Restart the configured services, reload the browser and connect normally. Verify the device fingerprint. Select **Direct ↓** or **Relay** in the workspace header to see network diagnostics. The chart shows up to 24 authenticated round trips, sampled every five seconds. The upload queue is the browser WebSocket buffer. These readings include application scheduling and are independent of desktop FPS.
5. To disable the feature remove the variables, restart both services and reload. Devices without matching configuration keep using the relay.

The browser may require local network permission. Declining it leaves the relay available. The loopback test permits `ws://127.0.0.1:PORT/desqlo/downlink` from a localhost or 127.0.0.1 page only. Use WSS for deployments.

## Fleet setup

Use this mode when a gateway serves multiple observer machines. Keep each agent’s individual URL, loopback port and viewer origin from the single-device setup. On the **gateway**, remove `DESQLO_DIRECT_URL` and set `DESQLO_DIRECT_ROUTES` to a JSON array. Replace both example fingerprints with the complete lowercase output of `desqlo-agent fingerprint` verified locally on each destination.

```sh
export DESQLO_DIRECT_ROUTES='[
  {"fingerprint":"11:11:11:11:11:11:11:11:11:11:11:11:11:11:11:11:11:11:11:11:11:11:11:11:11:11:11:11:11:11:11:11","url":"wss://studio.example.com/desqlo/downlink"},
  {"fingerprint":"22:22:22:22:22:22:22:22:22:22:22:22:22:22:22:22:22:22:22:22:22:22:22:22:22:22:22:22:22:22:22:22","url":"wss://build.example.com/desqlo/downlink"}
]'
```

Restart the gateway and reload the web client. You can switch devices without editing the gateway configuration. Each observer automatically uses its matching endpoint when available. On key rotation, verify the replacement identity independently, update its mapping and reload. A changed pin still blocks connection. Two enrollments with the same identity share the same mapping.

- The gateway reads the configuration once per process. Use up to 32 distinct key and URL pairs, at most 16 KiB of JSON and 4,096 bytes for space-separated destinations. A malformed entry, duplicate fingerprint, duplicate destination or conflicting gateway settings disables the entire route list. Check the gateway log for a warning.
- The public page's connection policy lists approved URLs. The key-to-URL mapping is supplied through authenticated inventory only for online observers outside quarantine. Never include credentials in endpoints.
- The viewer checks the mapping against the locally pinned fingerprint and the exact URL in the encrypted observer offer. A missing or mismatched destination stays on the relay. The browser never tries unrelated fleet endpoints. A compromised gateway can still deliver a modified client.

## Failure and trust boundaries

The direct socket accepts a session-specific ticket and a readiness acknowledgement. It never accepts desktop, shell or file commands. The regular device handshake, cipher, ordering and viewer authorization still apply. A failed attempt before the switch leaves the relay intact. Loss after the switch triggers normal reconnect checks with a fresh session and disables further direct attempts in that workspace. Reconnection may require user verification. Disconnect and reconnect manually to retry direct mode.

The agent cancels the downlink when its relay session closes. If the control connection silently stalls, a missing encrypted heartbeat shuts the active downlink after 15 seconds. Background timer throttling can also cause fallback. Data already delivered or buffered cannot be recalled. Device quarantine and logout still rely on the gateway. The existing risk of a compromised server delivering modified JavaScript remains. Direct mode discloses viewer network metadata to the destination proxy and exposes the configured destination to anyone who loads the sign-in page.

## Repeat the local check

Build the agent and server and install the browser test dependencies as described in `tests/e2e/run.sh`. From `tests/e2e` run `npx playwright test downlink.spec.mjs` with an installed Playwright browser. It starts a disposable headless observer, real gateway, Chromium viewer and loopback TCP proxy. The proxy delays each response chunk by 80 ms, then deliberately severs the connection. The test measures an encrypted probe, time to a fresh relay response and time from gateway logout to observed socket closure. It does not measure physical WAN throughput, random packet loss, native screen encoding or TLS proxy overhead.

### Pixel delivery and packet loss on Linux

From the repository root, build the desktop agent and gateway with `cargo build --locked -p desqlo-agent -p desqlo-server`. Use the following optional checks with an installed Playwright Chromium, Xvfb, xauth and xsetroot. Set `DESQLO_E2E_BROWSER_PATH` to a local Chromium executable if needed.

```sh
scripts/test-direct-display.sh
scripts/test-downlink-loss.sh --display
```

The display check starts a private 1280×720 X11 display. It changes a solid color after establishing direct mode and checks for the expected RGB value in the browser canvas. It changes the color again after forced relay fallback and checks the new pixels. Times include test polling and scheduling delays.

The loss check requires unprivileged Linux user and network namespaces and iptables with the statistic extension. Run as a regular user. The script creates an isolated network namespace with loopback only, drops every tenth outbound TCP packet from test proxy port 19191 and checks the packet counter. It exits if isolation or the rule is unavailable. Omit `--display` to test with encrypted probes alone. The configured rate is deterministic across the proxy's TCP packets, including control packets. It is not a measured Internet loss rate.

### Example measurements

Two runs of the loss check with the private desktop enabled on a shared Linux development machine (AMD EPYC 7763, four-CPU quota, debug builds, Chromium). The observer, gateway, proxy and viewer ran on the same machine. Both runs verified both RGB values and counted two dropped TCP packets each. The second run also waited for the chart to populate.

| Elapsed time | Run 1 | Run 2 |
| --- | ---: | ---: |
| Encrypted round trip at switch | 680 ms | 427 ms |
| Direct screen change to observed RGB match | 1,947 ms | 2,268 ms |
| Cut to fresh encrypted relay probe | 1,629 ms | 2,363 ms |
| Subsequent relay screen change to observed RGB match | 2,404 ms | 3,191 ms |
| Gateway logout request to observed socket closure | 319 ms | 621 ms |

Only the direct path received injected delay and loss. Concurrent compilation, debug encoding and polling affected both runs. These measurements demonstrate delivery and recovery. A throughput comparison requires a controlled, matched workload on both routes.

## Implementation priorities

The default relay, adaptive byte budget, background pause, direct observer downlink, fingerprint-based fleet routing and per-session network diagnostics are implemented. Direct mode remains experimental. The fleet test in `tests/e2e/downlink.spec.mjs` enrolls three observers, verifies two distinct direct connections and checks that the third stays on the relay after offering another device’s endpoint.

The following assignments are open. The [Guard release gates](aether-guard.md#next-agent-assignment) still apply.

| Priority | Work | Acceptance check |
| --- | --- | --- |
| P0 | Host authorization and session identity | Verify client identity and expiry on the destination. Prove that a changed principal, a revoked login or a replaced device key cannot continue a direct stream. |
| P0 | Automatic connectivity across NAT | Validate the Anywhere ICE preview and its address disclosure policy. Test separate NATs, blocked UDP, network changes and forced relay fallback. Require the same revocation and ordering guarantees on every path. |
| P1 | Hardware encoding and automatic codec selection | Measure H.264 and AV1 against the tile stream on matched desktop and motion traces. Compare end-to-end delay, bytes, CPU and text fidelity. Verify lossless recovery and fallback without hardware. |
| P1 | Mobile efficiency | Measure data, thermal impact and power use on real iOS and Android devices. Check background pause, reconnect and key verification after Wi-Fi and cellular transitions. |
| P2 | Fleet network quality | Define opt-in aggregate metrics and retention. Test stale hosts and verify reports exclude screen content, credentials, destinations and device network addresses. |
