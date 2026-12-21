// One viewer WebSocket + one E2EE session, with keepalives and auto-reconnect.

import { UdpDownlink } from "./udp.js";
import { ViewerHandshake, operatorProof } from "./crypto.js";
import { Channel, Kind, decodeBinaryEnvelope, decodePacket, encodeBinaryEnvelope, encodePacket } from "./protocol.js";

const PING_INTERVAL_MS = 5000;
const HANDSHAKE_TIMEOUT_MS = 15000;
const BACKOFF_MS = [1000, 2000, 4000, 8000, 15000, 30000];

// Require the authenticated inventory row to match the locally pinned key.
// The gateway CSP and the encrypted agent offer independently restrict the URL.
export function approvedDownlink(device, pinnedFingerprint) {
  if (!pinnedFingerprint || device.fingerprint !== pinnedFingerprint ||
      !device.online || device.quarantined || !device.capabilities?.includes("observer") ||
      typeof device.direct_url !== "string") return null;
  try {
    const url = new URL(device.direct_url);
    if (url.href !== device.direct_url || url.username || url.password ||
        url.pathname !== "/desqlo/downlink" || url.search || url.hash ||
        !(url.protocol === "wss:" || (url.protocol === "ws:" && url.hostname === "127.0.0.1"))) return null;
    return url.href;
  } catch {
    return null;
  }
}

function truncateCloseReason(reason) {
  const bytes = new TextEncoder().encode(String(reason ?? ""));
  if (bytes.length <= 123) return String(reason ?? "");
  let end = 123;
  while (end > 0 && (bytes[end] & 0xc0) === 0x80) end -= 1;
  return new TextDecoder().decode(bytes.subarray(0, end));
}

/** Errors thrown from `beforeConnect` that should pause reconnection until the user acts. */
export class NeedsUserAction extends Error {
  constructor(message, action) {
    super(message);
    this.name = "NeedsUserAction";
    this.action = action;
  }
}

export class FatalSessionError extends Error {
  constructor(message) {
    super(message);
    this.name = "FatalSessionError";
  }
}

/**
 * Events (CustomEvent.detail):
 *  - "status"  {state, message}  state ∈ connecting|handshaking|ready|waiting|takeover|needs-action|fatal|closed
 *  - "ready"   {}                a fresh E2EE session is established
 *  - "lost"    {}                the current E2EE session ended (before any reconnect)
 *  - "packet"  {channel, kind, meta, metaJson, payload}
 *  - "info"    SESSION_INFO meta
 *  - "latency" {ms}
 */
export class RemoteSession extends EventTarget {
  constructor({ deviceId, pinnedPublicKey, beforeConnect, directUrl = null, totp = null }) {
    super();
    this.deviceId = deviceId;
    this.pinnedPublicKey = pinnedPublicKey;
    this.beforeConnect = beforeConnect;
    this.totp = totp;
    this.ws = null;
    this.cipher = null;
    this.sessionId = null;
    this.state = "closed";
    this.stopped = false;
    this.attempt = 0;
    this.retryTimer = null;
    this.pingTimer = null;
    this.handshakeTimer = null;
    this.generation = 0;
    this.directUrl = directUrl;
    this.directDisabled = false;
    this.direct = null;
    this.switched = false;
    this.samples = [];
    this.probes = new Map();
    this.online = () => {
      if (this.state === "waiting" && !this.stopped) this.reconnectNow();
    };
    this.recoveries = 0;
    this.resetTraffic();
  }

  resetTraffic(now = performance.now()) {
    this.windowStart = now;
    this.inBytes = this.outBytes = this.frameAcks = 0;
    this.rates = null;
  }

  measureTraffic(now = performance.now()) {
    const seconds = (now - this.windowStart) / 1000;
    if (seconds < 1) return;
    this.rates = {
      down: this.inBytes / seconds, up: this.outBytes / seconds,
      fps: this.frameAcks / seconds,
    };
    this.windowStart = now;
    this.inBytes = this.outBytes = this.frameAcks = 0;
  }

  start() {
    globalThis.addEventListener?.("online", this.online);
    this.stopped = false;
    this.connect();
  }

  /** User-initiated disconnect; no reconnect afterwards. */
  stop() {
    globalThis.removeEventListener?.("online", this.online);
    this.stopped = true;
    this.totp = null;
    clearTimeout(this.retryTimer);
    this.teardown("viewer disconnected");
    this.setStatus("closed", "Disconnected");
  }

  reconnectNow() {
    this.stopped = false;
    clearTimeout(this.retryTimer);
    this.teardown("reconnect");
    this.attempt = 0;
    this.connect();
  }

  get ready() {
    return this.state === "ready" && !!this.cipher;
  }

  emit(type, detail = {}) {
    this.dispatchEvent(new CustomEvent(type, { detail }));
  }

  setStatus(state, message = "") {
    this.state = state;
    this.emit("status", { state, message });
  }

  async connect() {
    const gen = ++this.generation;
    this.setStatus("connecting", this.attempt ? "Reconnecting…" : "Connecting…");
    try {
      await this.beforeConnect?.();
    } catch (err) {
      if (gen !== this.generation || this.stopped) return;
      if (err instanceof NeedsUserAction) {
        this.setStatus("needs-action", err.message);
        return;
      }
      if (err instanceof FatalSessionError) {
        this.setStatus("fatal", err.message);
        return;
      }
      this.scheduleReconnect(err.message);
      return;
    }
    if (gen !== this.generation || this.stopped) return;
    this.openSocket(gen);
  }

  openSocket(gen) {
    const scheme = location.protocol === "https:" ? "wss" : "ws";
    const ws = new WebSocket(`${scheme}://${location.host}/ws/viewer/${encodeURIComponent(this.deviceId)}`);
    ws.binaryType = "arraybuffer";
    this.ws = ws;
    this.handshakeTimer = setTimeout(() => {
      if (this.ws === ws && ws.readyState === WebSocket.CONNECTING) ws.close();
    }, HANDSHAKE_TIMEOUT_MS);
    let sessionLive = false;

    ws.addEventListener("open", async () => {
      if (gen !== this.generation) return ws.close();
      clearTimeout(this.handshakeTimer);
      this.setStatus("handshaking", "Negotiating end-to-end encryption…");
      try {
        this.sessionId = crypto.randomUUID();
        this.handshake = await ViewerHandshake.create(this.sessionId);
      } catch (err) {
        this.setStatus("fatal", `WebCrypto X25519 unavailable: ${err.message}`);
        this.stopped = true;
        return ws.close();
      }
      if (gen !== this.generation || ws.readyState !== WebSocket.OPEN) return;
      ws.send(
        JSON.stringify({
          type: "OpenSession",
          session_id: this.sessionId,
          viewer_eph_pk: Array.from(this.handshake.publicKey),
          session_nonce: Array.from(this.handshake.nonce),
        }),
      );
      this.handshakeTimer = setTimeout(() => {
        if (!this.ready && ws === this.ws) ws.close(4002, "handshake timeout");
      }, HANDSHAKE_TIMEOUT_MS);
      this.pingTimer = setInterval(() => this.sendKeepalives(), PING_INTERVAL_MS);
    });

    ws.addEventListener("message", (event) => {
      if (ws !== this.ws) return;
      if (typeof event.data === "string") {
        this.onRelayMessage(event.data, ws, () => {
          sessionLive = true;
        });
      } else if (this.verifying) {
        // Older agents may send SESSION_INFO while WebCrypto is still running.
        if (this.earlyFrame || event.data.byteLength > 512 * 1024) return ws.close(4003, "unexpected early traffic");
        this.earlyFrame = new Uint8Array(event.data);
      } else {
        this.onEnvelope(new Uint8Array(event.data));
      }
    });

    ws.addEventListener("close", (event) => {
      if (ws !== this.ws) return;
      const wasLive = sessionLive || !!this.cipher;
      this.cleanupSocket();
      if (wasLive) this.emit("lost");
      if (this.stopped || this.state === "takeover" || this.state === "fatal") return;
      if (event.reason === "device quarantined") {
        this.stopped = true;
        this.emit("quarantined");
        return;
      }
      if (event.code === 1008 && event.reason === "session ended") {
        this.stopped = true;
        this.emit("revoked");
        return;
      }
      if (wasLive) {
        this.disconnectedAt ??= performance.now();
        this.attempt = 0;
      }
      this.scheduleReconnect(event.reason || (wasLive ? "Connection lost" : "Unable to connect"));
    });
  }

  async onRelayMessage(text, ws, markLive) {
    let msg;
    try {
      msg = JSON.parse(text);
    } catch {
      return;
    }
    switch (msg.type) {
      case "HandshakeAck":
        if (msg.session_id !== this.sessionId || this.cipher || this.verifying) return;
        this.verifying = true;
        try {
          const cipher = await this.handshake.complete(this.pinnedPublicKey, msg.agent_eph_pk, msg.signature);
          if (ws !== this.ws) return;
          this.cipher = cipher;
        } catch (err) {
          if (ws !== this.ws) return;
          this.stopped = true;
          this.setStatus("fatal", `${err.message}. The device identity could not be verified; refusing to continue.`);
          this.teardown("handshake verification failed");
          return;
        }
        const proof = await operatorProof(this.pinnedPublicKey, msg.signature).catch(() => null);
        if (ws !== this.ws || ws.readyState !== WebSocket.OPEN) return;
        markLive();
        // Queue before any status listeners can send application traffic.
        const negotiated = this.cipher;
        const meta = proof && this.totp ? {totp:this.totp} : {};
        this.totp = null;
        const frame = encodePacket(Channel.Control, Kind.OPERATOR_PROOF, meta, proof);
        try {
          const {seq, ciphertext} = await negotiated.encrypt(frame);
          if (ws !== this.ws || negotiated !== this.cipher) return;
          ws.send(encodeBinaryEnvelope(this.sessionId, seq, ciphertext));
        } catch {
          ws.close(4003, "operator negotiation failed");
          return;
        }
        this.verifying = false;
        if (this.earlyFrame) this.onEnvelope(this.earlyFrame);
        this.earlyFrame = null;
        break;
      case "SessionClosed":
        if (msg.session_id === this.sessionId) {
          try {
            this.ws?.close(1000, truncateCloseReason(msg.reason || "session closed"));
          } catch {
            this.ws?.close();
          }
        }
        break;
      case "TakeoverNotice":
        this.setStatus("takeover", "Session taken over by another tab");
        this.teardown(null);
        break;
      default:
        break;
    }
  }

  onEnvelope(bytes) {
    if (!this.cipher) return;
    let env;
    try {
      env = decodeBinaryEnvelope(bytes);
    } catch {
      return;
    }
    if (env.sessionId !== this.sessionId) return;
    const cipher = this.cipher;
    cipher.decrypt(env.seq, env.ciphertext).then(
      (plaintext) => {
        if (cipher !== this.cipher) return;
        let packet;
        try {
          packet = decodePacket(plaintext);
        } catch (err) {
          console.warn("desqlo: bad packet", err);
          return;
        }
        this.inBytes += bytes.byteLength;
        this.lastAuthenticated = performance.now();
        this.dispatchPacket(packet);
      },
      (err) => {
        if (cipher !== this.cipher) return;
        if (err?.name === "ReplayError") {
          console.warn("desqlo:", err.message);
          return;
        }
        console.error("desqlo: envelope authentication failed", err);
        this.ws?.close(4003, "decryption failed");
      },
    );
  }

  dispatchPacket(packet) {
    if (packet.channel === Channel.Control) {
      if (packet.kind === Kind.KEEPALIVE_PING) {
        this.send(Channel.Control, Kind.KEEPALIVE_PONG, packet.metaJson || "{}");
      } else if (packet.kind === Kind.KEEPALIVE_PONG) {
        const id = packet.meta?.t;
        const start = this.probes.get(id);
        if (start === undefined) return;
        this.probes.delete(id);
        const ms = Math.round(performance.now() - start);
        this.samples.push(ms);
        if (this.samples.length > 24) this.samples.shift();
        this.reportNetwork();
      } else if (packet.kind === Kind.UDP_OFFER && this.ready) {
        this.udp?.accept(packet.meta?.sdp);
      } else if (packet.kind === Kind.DIRECT_BARRIER) {
        this.switchDownlink();
      } else if (packet.kind === Kind.AGENT_INVENTORY && this.ready) {
        this.emit("inventory", packet.meta);
      } else if (packet.kind === Kind.SESSION_INFO) {
        this.observer = packet.meta?.capabilities?.includes("observer") === true;
        const {direct, ...info} = packet.meta;
        // Fleet metadata cannot establish permissions. Wait for encrypted host policy.
        const initial = this.state === "handshaking" && this.cipher;
        if (initial) {
          clearTimeout(this.handshakeTimer);
          this.attempt = 0;
          this.resetTraffic();
          if (this.disconnectedAt != null) {
            this.recoveryMs = Math.round(performance.now() - this.disconnectedAt);
            this.disconnectedAt = null;
            this.recoveries++;
          }
          this.setStatus("ready", "End-to-end encrypted");
        }
        this.emit("info", info);
        if (initial) {
          this.emit("ready");
          this.sendKeepalives();
        }
        if (initial && info.udp === true && !this.directDisabled) this.tryUdp();
        else if (!this.udp && direct && this.observer) this.tryDownlink(direct);
      }
      return;
    }
    this.emit("packet", packet);
  }

  reportNetwork() {
    this.measureTraffic();
    const sorted = [...this.samples].sort((a,b) => a-b);
    this.emit("latency", {
      route: this.switched ? (this.udp ? "Direct UDP" : "Direct ↓") : "Relay",
      ms: this.samples.at(-1),
      p95: sorted[Math.ceil(sorted.length * .95) - 1],
      count: sorted.length, queued: this.bufferedAmount,
      rates: this.rates, recoveries: this.recoveries, recoveryMs: this.recoveryMs,
    });
  }

  tryUdp() {
    if (!globalThis.RTCPeerConnection || this.udp || this.direct || !this.ready) return;
    try {
      const peer = new UdpDownlink(
        sdp => this.udp === peer && this.send(Channel.Control, Kind.UDP_ANSWER, {sdp}),
        bytes => { if (this.udp === peer && this.switched) this.onEnvelope(bytes); },
        () => {
          if (this.udp !== peer) return;
          this.udp = null;
          if (this.switched) this.relayFallback();
        },
      );
      this.udp = peer;
      if (!this.send(Channel.Control, Kind.UDP_REQUEST)) peer.close();
    } catch { this.udp?.close(); }
  }

  tryDownlink({url, ticket}) {
    const allowed = this.directUrl ?? document.querySelector('meta[name="desqlo-downlink"]')?.content;
    if (!allowed || url !== allowed || this.directDisabled || this.direct ||
        typeof ticket !== "string" || !/^[A-Za-z0-9_-]{43}$/.test(ticket)) return;
    if (url.startsWith("ws:") && !["localhost","127.0.0.1"].includes(location.hostname)) return;
    let socket;
    try { socket = new WebSocket(url); } catch { return; }
    this.direct = socket;
    socket.binaryType = "arraybuffer";
    const timer = setTimeout(() => socket.close(), 8000);
    socket.onopen = () => {
      if (this.direct === socket && this.ready) socket.send(ticket);
    };
    socket.onmessage = event => {
      if (this.direct !== socket || !this.switched) return;
      if (!(event.data instanceof ArrayBuffer)) return this.relayFallback();
      this.onEnvelope(new Uint8Array(event.data));
    };
    socket.onclose = () => {
      clearTimeout(timer);
      if (this.direct !== socket) return;
      this.direct = null;
      if (this.switched) this.relayFallback();
    };
    this.directTimer = timer;
  }

  switchDownlink() {
    if ((!this.udp && (!this.direct || this.direct.readyState !== WebSocket.OPEN)) || this.switched) {
      this.relayFallback();
      return;
    }
    clearTimeout(this.directTimer);
    this.switched = true;
    if (this.udp) {
      this.udp.fenced = true;
      this.udp.activate();
    } else this.direct.send("ready");
    this.probes.clear();
    this.samples = [];
    this.reportNetwork();
    this.sendKeepalives();
  }

  relayFallback() {
    // Never splice streams after packet loss. Get fresh keys and recheck access.
    this.directDisabled = true;
    this.ws?.close(4004, "Downlink unavailable");
  }

  /** Encrypt and send an application packet. Returns false if no session is ready. */
  send(channel, kind, meta = {}, payload = null) {
    if (!this.ready) return false;
    if (this.observer && [Channel.Input, Channel.Files, Channel.Shell].includes(channel)) return false;
    const ws = this.ws;
    const cipher = this.cipher;
    const sessionId = this.sessionId;
    cipher.encrypt(encodePacket(channel, kind, meta, payload)).then(
      ({ seq, ciphertext }) => {
        if (ws.readyState === WebSocket.OPEN && cipher === this.cipher) {
          const wire = encodeBinaryEnvelope(sessionId, seq, ciphertext);
          ws.send(wire);
          this.outBytes += wire.byteLength;
          if (channel === Channel.Screen && kind === Kind.FRAME_ACK) this.frameAcks++;
        }
      },
      (err) => console.error("desqlo: encrypt failed", err),
    );
    return true;
  }

  /** Bytes queued in the socket — used by bulk senders for backpressure. */
  get bufferedAmount() {
    return this.ws?.bufferedAmount ?? 0;
  }

  sendKeepalives() {
    if (this.ws?.readyState !== WebSocket.OPEN) return;
    this.ws.send(JSON.stringify({ type: "Ping" }));
    if (!this.ready) return;
    const now = performance.now();
    if (!this.switched && this.probes.size >= 3 && now - this.lastAuthenticated >= 25000) {
      // A network change can leave the old socket apparently open indefinitely.
      this.disconnectedAt ??= now;
      this.teardown("agent heartbeat timed out");
      this.scheduleReconnect("Agent stopped responding");
      return;
    }
    if (this.switched) {
      if (this.probes.size && now - this.probes.values().next().value >= 15000) {
        this.relayFallback();
        return;
      }
      this.send(Channel.Control, Kind.DIRECT_HEARTBEAT);
    }
    if (this.probes.size >= 6) this.probes.delete(this.probes.keys().next().value);
    const t = Date.now();
    this.probes.set(t, now);
    this.send(Channel.Control, Kind.KEEPALIVE_PING, {t});
  }

  scheduleReconnect(reason) {
    if (this.stopped) return;
    const delay = BACKOFF_MS[Math.min(this.attempt, BACKOFF_MS.length - 1)];
    this.attempt++;
    const until = Date.now() + delay;
    this.setStatus("waiting", `${reason}. Reconnecting in ${Math.ceil(delay / 1000)}s…`);
    this.emit("retry", { until, reason });
    clearTimeout(this.retryTimer);
    this.retryTimer = setTimeout(() => this.connect(), delay);
  }

  cleanupSocket() {
    clearTimeout(this.directTimer);
    const peer = this.udp;
    this.udp = null;
    peer?.close();
    const direct = this.direct;
    this.direct = null;
    this.switched = false;
    direct?.close();
    this.samples = [];
    this.probes.clear();
    this.resetTraffic();
    clearInterval(this.pingTimer);
    clearTimeout(this.handshakeTimer);
    this.pingTimer = null;
    this.handshakeTimer = null;
    this.cipher = null;
    this.verifying = false;
    this.earlyFrame = null;
    this.handshake = null;
    this.ws = null;
  }

  /** Close the socket (sending SessionClosed if possible) without scheduling a reconnect. */
  teardown(reason) {
    this.generation++;
    const ws = this.ws;
    const hadSession = !!this.cipher;
    if (!ws) return;
    if (reason && this.sessionId && ws.readyState === WebSocket.OPEN) {
      try {
        ws.send(JSON.stringify({ type: "SessionClosed", session_id: this.sessionId, reason }));
      } catch {
        /* socket already failing */
      }
    }
    this.cleanupSocket();
    try {
      ws.close(1000, "closed by viewer");
    } catch {
      /* ignore */
    }
    if (hadSession) this.emit("lost");
  }
}
