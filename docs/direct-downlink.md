# Direct observer downlink (experimental)

By default every application packet travels through the gateway. On a LAN or routed private network you can give the browser a shorter path for encrypted agent replies, including screen tiles. The browser continues to send **all** requests, acknowledgements and keepalives via the authenticated gateway. A gateway is always required.

This first version supports one configured destination per gateway and browser observer sessions only. It requires a reachable endpoint. There is no automatic discovery, NAT traversal, TURN or direct control. Trusted operators and older clients stay on the relay.

![Network diagnostics on an isolated test link with injected delay and packet drops](images/network.png)

## Opt in

Use an agent host with a trusted TLS reverse proxy and a dedicated DNS name reachable from the viewer. Keep it private. The proxy and gateway are separate endpoints. A proxy running at the gateway would forfeit much of the routing benefit.

1. Set `DESQLO_DIRECT_URL=wss://studio.example.com/desqlo/downlink` on **both** the gateway and the intended agent. Replace the hostname with your own. Use a lowercase canonical DNS name, optional nondefault port and exactly the path shown. The gateway embeds this URL in the public sign-in page and allows it in the page's connection policy. Do not put secrets in it.
2. On the **agent** set `DESQLO_HOST_PROFILE=observer`, `DESQLO_DIRECT_PORT=9191` and `DESQLO_VIEWER_ORIGIN=https://fleet.example.com`. The last value is the exact browser origin of your gateway, without a trailing slash. Choose an unused unprivileged local port.
3. On that host, have the proxy forward only WebSocket upgrades for `/desqlo/downlink` to `127.0.0.1:9191`, retaining the path and original Origin. Use a valid TLS certificate. Disable upstream retries, active health checks on that port and request body or frame logging. Do not forward cookies. The agent listens on loopback only during negotiation and accepts a single connection. A health check could consume that attempt.
4. Restart the configured services, reload the browser and connect normally. Verify the device fingerprint. Select **Direct ↓** or **Relay** in the workspace header to see network diagnostics. The chart shows up to 24 authenticated round trips, sampled every five seconds. The upload queue is the browser WebSocket buffer. These readings include application scheduling and are independent of desktop FPS.
5. To disable the feature remove the variables, restart both services and reload. Devices without matching configuration keep using the relay.

The browser may require local network permission. Declining it leaves the relay available. The loopback test permits `ws://127.0.0.1:PORT/desqlo/downlink` from a localhost or 127.0.0.1 page only. Use WSS for deployments.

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
