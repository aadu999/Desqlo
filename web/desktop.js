// Desktop tab: dirty-tile canvas renderer plus mouse/keyboard/clipboard input.

import { Channel, Kind, encodePacket, keyEventToUnifiedKey } from "./protocol.js";
import { h, promptModal } from "./ui.js";

const MIME_BY_ENCODING = { WebP: "image/webp", Jpeg: "image/jpeg" };
const BUTTON_NAMES = ["left", "middle", "right", "back", "forward"];
const WHEEL_PIXELS_PER_NOTCH = 100;
const WHEEL_LINES_PER_NOTCH = 3;
/** Fullscreen HUD: hide after this much pointer inactivity, reveal near the top edge. */
const HUD_HIDE_MS = 2500;
const HUD_REVEAL_EDGE_PX = 48;
/** Above this many monitors the HUD shows a compact select instead of one pill each. */
const HUD_MAX_PILLS = 4;

// ---- Visual cache: bounded LRU tile cache + batch decoding (aether.visual_cache.v1) ----

const VC_DEFAULT_MAX_ENTRIES = 2048;
const VC_DEFAULT_MAX_BYTES = 2048 * 64 * 64 * 4;

// Op tags (little-endian wire format, matching aether-visual codec.rs)
const TAG_PUT = 1;
const TAG_DEFINE = 2;
const TAG_REF = 3;
const TAG_COPY = 4;
const TAG_EVICT = 5;
const TAG_FRAME_END = 0xf0;

// Tile codecs
const CODEC_RAW = 0;
const CODEC_WEBP_LOSSLESS = 1;

/** Bounded LRU cache of decoded RGBA tiles keyed by hex content id. */
export class TileLRU {
  constructor(maxEntries = VC_DEFAULT_MAX_ENTRIES, maxBytes = VC_DEFAULT_MAX_BYTES) {
    this.maxEntries = maxEntries;
    this.maxBytes = maxBytes;
    this.map = new Map(); // id(hex) -> { w, h, rgba, tick }
    this.bytes = 0;
    this.tick = 0;
  }

  get(id) {
    const entry = this.map.get(id);
    if (entry) entry.tick = ++this.tick;
    return entry ?? null;
  }

  set(id, w, h, rgba) {
    const size = rgba.byteLength;
    this.remove(id);
    this._evictUntil(this.maxEntries - 1, this.maxBytes - size);
    if (size > this.maxBytes) return; // single tile too large
    this.map.set(id, { w, h, rgba, tick: ++this.tick });
    this.bytes += size;
  }

  remove(id) {
    const entry = this.map.get(id);
    if (!entry) return;
    this.bytes -= entry.rgba.byteLength;
    this.map.delete(id);
  }

  _evictUntil(maxEntries, maxBytes) {
    while (this.map.size > maxEntries || this.bytes > maxBytes) {
      let oldest = null;
      let oldestKey = null;
      for (const [k, v] of this.map) {
        if (!oldest || v.tick < oldest.tick) {
          oldest = v;
          oldestKey = k;
        }
      }
      if (!oldestKey) break;
      this.bytes -= oldest.rgba.byteLength;
      this.map.delete(oldestKey);
    }
  }

  clear() {
    this.map.clear();
    this.bytes = 0;
    this.tick = 0;
  }

  get size() {
    return this.map.size;
  }
}

function hexId(buf, offset) {
  let s = "";
  for (let i = 0; i < 32; i++) s += buf[offset + i].toString(16).padStart(2, "0");
  return s;
}

function leU16(buf, off) {
  return buf[off] | (buf[off + 1] << 8);
}

function leU32(buf, off) {
  return buf[off] | (buf[off + 1] << 8) | (buf[off + 2] << 16) | ((buf[off + 3] << 24) >>> 0);
}

function leU64(buf, off) {
  const lo = leU32(buf, off);
  const hi = leU32(buf, off + 4);
  return lo + hi * 0x100000000;
}

/**
 * Decode an aether-visual codec frame from binary payload.
 * Returns `{ seq, ops }` where each op is `{ tag, ... }` or null on failure.
 */
export function decodeVisualFrame(buf) {
  const ops = [];
  let pos = 0;
  const u8 = new Uint8Array(buf.buffer ?? buf, buf.byteOffset ?? 0, buf.byteLength ?? buf.length);

  while (pos < u8.length) {
    if (u8[pos] === TAG_FRAME_END) {
      if (pos + 13 > u8.length) return null; // truncated
      const seq = leU64(u8, pos + 1);
      const count = leU32(u8, pos + 9);
      if (count !== ops.length) return null;
      if (pos + 13 !== u8.length) return null; // trailing
      return { seq, ops };
    }
    const tag = u8[pos++];
    switch (tag) {
      case TAG_PUT: {
        if (pos + 9 > u8.length) return null;
        const x = leU16(u8, pos); const y = leU16(u8, pos + 2);
        const w = leU16(u8, pos + 4); const h = leU16(u8, pos + 6);
        const codec = u8[pos + 8]; pos += 9;
        if (pos + 4 > u8.length) return null;
        const len = leU32(u8, pos); pos += 4;
        if (pos + len > u8.length) return null;
        const payload = u8.subarray(pos, pos + len); pos += len;
        ops.push({ tag, x, y, w, h, codec, payload });
        break;
      }
      case TAG_DEFINE: {
        if (pos + 41 > u8.length) return null;
        const x = leU16(u8, pos); const y = leU16(u8, pos + 2);
        const w = leU16(u8, pos + 4); const h = leU16(u8, pos + 6);
        const id = hexId(u8, pos + 8);
        const codec = u8[pos + 40]; pos += 41;
        if (pos + 4 > u8.length) return null;
        const len = leU32(u8, pos); pos += 4;
        if (pos + len > u8.length) return null;
        const payload = u8.subarray(pos, pos + len); pos += len;
        ops.push({ tag, x, y, w, h, id, codec, payload });
        break;
      }
      case TAG_REF: {
        if (pos + 36 > u8.length) return null;
        const x = leU16(u8, pos); const y = leU16(u8, pos + 2);
        const id = hexId(u8, pos + 4); pos += 36;
        ops.push({ tag, x, y, id });
        break;
      }
      case TAG_COPY: {
        if (pos + 12 > u8.length) return null;
        const srcX = leU16(u8, pos); const srcY = leU16(u8, pos + 2);
        const dstX = leU16(u8, pos + 4); const dstY = leU16(u8, pos + 6);
        const w = leU16(u8, pos + 8); const h = leU16(u8, pos + 10); pos += 12;
        ops.push({ tag, srcX, srcY, dstX, dstY, w, h });
        break;
      }
      case TAG_EVICT: {
        if (pos + 32 > u8.length) return null;
        const id = hexId(u8, pos); pos += 32;
        ops.push({ tag, id });
        break;
      }
      default:
        return null; // unknown tag
    }
  }
  return null; // no FRAME_END found
}

/** Decode a tile codec payload to RGBA Uint8Array (or null). */
function decodeTileCodec(codec, w, h, payload) {
  if (codec === CODEC_RAW) {
    if (payload.byteLength !== w * h * 4) return null;
    return new Uint8Array(payload.buffer ?? payload, payload.byteOffset ?? 0, payload.byteLength);
  }
  // WebP lossless — decode on main thread via OffscreenCanvas/ImageBitmap is async,
  // return a Promise. Callers must handle both sync and async returns.
  if (codec === CODEC_WEBP_LOSSLESS) {
    return createImageBitmap(new Blob([payload], { type: "image/webp" }))
      .then((bmp) => {
        const canvas = new OffscreenCanvas(w, h);
        const ctx = canvas.getContext("2d");
        ctx.drawImage(bmp, 0, 0);
        bmp.close();
        return ctx.getImageData(0, 0, w, h).data;
      })
      .catch(() => null);
  }
  return null;
}

/** Manages VisualCache batch decoding on the viewer side. */
export class VisualCacheClient {
  constructor(session, ctx, enqueueRender, opts = {}) {
    this.session = session;
    this.ctx = ctx;
    this.enqueueRender = enqueueRender;
    this.opts = opts;
    this.cache = new TileLRU();
    this.negotiated = false;
    this.offscreen = null;
    this.offCtx = null;
  }

  sendCacheCaps() {
    if (!this.session.ready) return;
    this.session.send(Channel.VisualCache, Kind.CACHE_CAPS, {
      version: 1,
      max_entries: this.cache.maxEntries,
      max_bytes: this.cache.maxBytes,
    });
  }

  sendRepairRequest(repairs, reset = false) {
    if (!this.session.ready) return;
    this.session.send(Channel.VisualCache, Kind.VISUAL_REPAIR_REQUEST, { reset, repairs });
  }

  handlePacket(packet) {
    const { kind, meta, payload } = packet;
    if (kind === Kind.CACHE_CAPS) {
      this.negotiated = true;
      if (meta.max_entries) this.cache.maxEntries = meta.max_entries;
      if (meta.max_bytes) this.cache.maxBytes = meta.max_bytes;
      return;
    }
    if (kind === Kind.TILE_OP_BATCH) {
      if (typeof meta?.display_idx === "number" && this.opts.isDisplayActive && !this.opts.isDisplayActive(meta.display_idx)) {
        return;
      }
      const frame = decodeVisualFrame(payload);
      if (!frame) {
        console.warn("desqlo: visual frame decode failed, requesting repair");
        this.sendRepairRequest([], true);
        return;
      }
      this._applyFrame(frame, meta || {});
    }
  }

  _applyFrame(frame, meta) {
    // Kick off any WebP/codec decodes eagerly in parallel, then apply the entire frame
    // sequentially inside one enqueueRender step so DefineTile->RefTile and CopyRect
    // snapshots never race with async decode promises or earlier frames.
    const decodedOps = frame.ops.map((op) => {
      if (op.tag !== TAG_PUT && op.tag !== TAG_DEFINE) return null;
      return decodeTileCodec(op.codec, op.w, op.h, op.payload);
    });
    const hasCopy = frame.ops.some((op) => op.tag === TAG_COPY);

    this.enqueueRender(async () => {
      if (meta.width && meta.height) this.opts.ensureCanvasSize?.(meta.width, meta.height);
      const resolved = await Promise.all(decodedOps.map((d) => (d instanceof Promise ? d : Promise.resolve(d))));
      if (hasCopy) this._ensureOffscreen();

      const repairs = [];
      for (let i = 0; i < frame.ops.length; i++) {
        const op = frame.ops[i];
        switch (op.tag) {
          case TAG_PUT: {
            const rgba = resolved[i];
            if (rgba) this._blitRGBA(op.x, op.y, op.w, op.h, rgba);
            else repairs.push({ type: "region", x: op.x, y: op.y, w: op.w, h: op.h });
            break;
          }
          case TAG_DEFINE: {
            const rgba = resolved[i];
            if (rgba) {
              this.cache.set(op.id, op.w, op.h, rgba);
              this._blitRGBA(op.x, op.y, op.w, op.h, rgba);
            } else {
              repairs.push({ type: "region", x: op.x, y: op.y, w: op.w, h: op.h });
            }
            break;
          }
          case TAG_REF: {
            const entry = this.cache.get(op.id);
            if (entry) this._blitRGBA(op.x, op.y, entry.w, entry.h, entry.rgba);
            else repairs.push({ type: "missing_object", id: op.id, x: op.x, y: op.y });
            break;
          }
          case TAG_COPY: {
            try {
              const src = this.offCtx
                ? this.offCtx.getImageData(op.srcX, op.srcY, op.w, op.h)
                : this.ctx.getImageData(op.srcX, op.srcY, op.w, op.h);
              this.ctx.putImageData(src, op.dstX, op.dstY);
            } catch {
              repairs.push({ type: "region", x: op.dstX, y: op.dstY, w: op.w, h: op.h });
            }
            break;
          }
          case TAG_EVICT:
            this.cache.remove(op.id);
            break;
        }
      }

      if (repairs.length > 0) {
        this.sendRepairRequest(repairs);
      }
      const part = typeof meta.part === "number" ? meta.part : 0;
      const parts = typeof meta.parts === "number" ? meta.parts : 1;
      if (part + 1 >= parts) {
        this.opts.onFramePainted?.(meta);
      }
    });
  }

  _blitRGBA(x, y, w, h, rgba) {
    const clamped = rgba instanceof Uint8ClampedArray ? rgba : new Uint8ClampedArray(rgba.buffer, rgba.byteOffset, rgba.byteLength);
    this.ctx.putImageData(new ImageData(clamped, w, h), x, y);
  }

  _ensureOffscreen() {
    const { width, height } = this.ctx.canvas;
    if (typeof OffscreenCanvas === "undefined") {
      this.offscreen = null;
      this.offCtx = null;
      return;
    }
    if (!this.offscreen || this.offscreen.width !== width || this.offscreen.height !== height) {
      this.offscreen = new OffscreenCanvas(width, height);
      this.offCtx = this.offscreen.getContext("2d");
    }
    this.offCtx.drawImage(this.ctx.canvas, 0, 0);
  }

  reset() {
    this.cache.clear();
    this.negotiated = false;
    this.offscreen = null;
    this.offCtx = null;
  }
}

export class DesktopPanel {
  constructor({ container, session, toast }) {
    this.session = session;
    this.toast = toast;
    this.displays = [];
    this.activeIdx = 0;
    this.visible = false;
    this.epoch = 0;
    this.drawChain = Promise.resolve();
    this.heldKeys = new Map();
    this.heldButtons = new Set();
    this.pendingMove = null;
    this.lastMove = null;
    this.moveRaf = 0;
    this.wheel = { x: 0, y: 0 };
    this.stats = { frames: 0, bytes: 0 };
    this.gotFrame = false;
    this.hudTimer = 0;
    this.visualCache = null; // initialized after canvas build
    this.build(container);
    this.visualCache = new VisualCacheClient(session, this.ctx, (step) => this.enqueue(step), {
      isDisplayActive: (idx) => idx === this.activeIdx,
      ensureCanvasSize: (w, h) => this.resizeCanvas(w, h),
      onFramePainted: (meta) => {
        this.stats.frames++;
        if (!this.gotFrame) {
          this.gotFrame = true;
          this.overlay.classList.add("hidden");
        }
        if (typeof meta?.frame_id === "number") {
          this.session.send(Channel.Screen, Kind.FRAME_ACK, `{"frame_id":${meta.frame_id}}`);
        }
      },
    });
    this.statsTimer = setInterval(() => this.updateStats(), 1000);
  }

  build(container) {
    this.monitorSelect = h("select", { class: "select select-sm", title: "Monitor", onchange: () => this.selectDisplay(Number(this.monitorSelect.value)) });
    this.statsLabel = h("span", { class: "muted mono stats" }, "— fps · — kbps");
    const button = (label, title, onclick) => h("button", { class: "btn btn-sm", type: "button", title, onclick }, label);
    const toolbar = h(
      "div",
      { class: "toolbar" },
      h("span", { class: "toolbar-title" }, "Desktop"),
      this.monitorSelect,
      h("span", { class: "spacer" }),
      this.statsLabel,
      button("⟳ Keyframe", "Request a full refresh", () => this.requestKeyframe()),
      button("📋 Paste text", "Type text into the remote focused window", () => this.pasteText()),
      button("⛶ Fullscreen", "Fullscreen (keyboard lock where supported)", () => this.toggleFullscreen()),
    );
    this.canvas = h("canvas", { class: "desktop-canvas", tabindex: "0", width: 1280, height: 720, "aria-label": "Remote desktop" });
    this.ctx = this.canvas.getContext("2d", { alpha: false });
    this.overlay = h("div", { class: "desktop-overlay" }, "Waiting for the first frame…");
    this.hud = this.buildHud();
    this.stage = h("div", { class: "desktop-stage" }, this.canvas, this.overlay, this.hud);
    this.root = h("div", { class: "panel desktop-panel" }, toolbar, this.stage);
    container.append(this.root);
    this.bindInput();
    this.bindHud();
    this.onFullscreenChange = () => {
      const active = document.fullscreenElement === this.stage;
      this.stage.classList.toggle("fullscreen", active);
      if (active) this.revealHud();
      else {
        clearTimeout(this.hudTimer);
        this.stage.classList.remove("hud-visible");
        navigator.keyboard?.unlock?.();
      }
    };
    document.addEventListener("fullscreenchange", this.onFullscreenChange);
  }

  /**
   * Floating bar inside the fullscreen element (the page toolbar is outside it). It is a
   * sibling of the canvas, so its clicks and keys never reach the remote input handlers.
   */
  buildHud() {
    const hudButton = (label, title, onclick, extraClass = "") =>
      h("button", { class: `hud-btn ${extraClass}`.trim(), type: "button", title, "aria-label": title, onclick }, label);
    this.hudPrev = hudButton("◀", "Previous monitor", () => this.cycleDisplay(-1), "hud-nav");
    this.hudNext = hudButton("▶", "Next monitor", () => this.cycleDisplay(1), "hud-nav");
    this.hudPills = h("div", { class: "hud-pills", role: "group", "aria-label": "Monitors" });
    this.hudSelect = h("select", { class: "select select-sm hud-select hidden", title: "Monitor", "aria-label": "Monitor", onchange: () => this.selectDisplay(Number(this.hudSelect.value)) });
    this.hudMonitors = h("div", { class: "hud-monitors hidden" }, this.hudPrev, this.hudPills, this.hudSelect, this.hudNext, h("span", { class: "hud-sep", "aria-hidden": "true" }));
    return h(
      "div",
      { class: "desktop-hud", role: "toolbar", "aria-label": "Fullscreen controls" },
      this.hudMonitors,
      hudButton("⟳", "Request a full refresh", () => this.requestKeyframe()),
      hudButton("✕", "Exit fullscreen", () => this.toggleFullscreen(), "hud-exit"),
    );
  }

  bindHud() {
    // Reveal when the pointer nears the top edge; any interaction keeps it open.
    this.stage.addEventListener("pointermove", (e) => {
      if (!this.isFullscreen()) return;
      const top = this.stage.getBoundingClientRect().top;
      if (e.clientY - top <= HUD_REVEAL_EDGE_PX || this.hud.contains(e.target)) this.revealHud();
    });
    this.hud.addEventListener("pointerenter", () => this.revealHud({ sticky: true }));
    this.hud.addEventListener("pointerleave", () => this.revealHud());
    this.hud.addEventListener("focusin", () => this.revealHud({ sticky: true }));
    this.hud.addEventListener("focusout", () => this.revealHud());
    // Keep HUD presses from reaching anything behind it (and from scrolling the page).
    for (const type of ["pointerdown", "pointerup", "click", "wheel", "contextmenu"]) {
      this.hud.addEventListener(type, (e) => e.stopPropagation());
    }
    this.hud.addEventListener("keydown", (e) => {
      e.stopPropagation();
      if (e.key === "Escape") this.canvas.focus({ preventScroll: true });
    });
  }

  isFullscreen() {
    return this.stage.classList.contains("fullscreen");
  }

  /** Show the HUD; unless `sticky`, hide it again after HUD_HIDE_MS of inactivity. */
  revealHud({ sticky = false } = {}) {
    clearTimeout(this.hudTimer);
    this.hudTimer = 0;
    if (!this.isFullscreen()) return;
    this.stage.classList.add("hud-visible");
    if (!sticky) this.hudTimer = setTimeout(() => this.hideHud(), HUD_HIDE_MS);
  }

  hideHud() {
    clearTimeout(this.hudTimer);
    this.hudTimer = 0;
    if (this.hud.matches(":hover") || this.hud.contains(document.activeElement)) return;
    this.stage.classList.remove("hud-visible");
  }

  bindInput() {
    const c = this.canvas;
    c.addEventListener("pointermove", (e) => this.onPointerMove(e));
    c.addEventListener("pointerdown", (e) => this.onPointerButton(e, true));
    c.addEventListener("pointerup", (e) => this.onPointerButton(e, false));
    c.addEventListener("pointercancel", () => this.releaseButtons());
    c.addEventListener("mouseup", (e) => e.button > 2 && e.preventDefault());
    c.addEventListener("auxclick", (e) => e.preventDefault());
    c.addEventListener("contextmenu", (e) => e.preventDefault());
    c.addEventListener("wheel", (e) => this.onWheel(e), { passive: false });
    c.addEventListener("keydown", (e) => this.onKey(e, true));
    c.addEventListener("keyup", (e) => this.onKey(e, false));
    c.addEventListener("blur", () => this.releaseAll());
  }

  get active() {
    return this.visible && this.session.ready;
  }

  setDisplays(displays) {
    if (!Array.isArray(displays) || !displays.length) return;
    const first = !this.displays.length;
    this.displays = displays;
    if (first) {
      const primary = displays.find((d) => d.is_primary) ?? displays[0];
      this.activeIdx = primary.index;
      this.resizeCanvas(primary.width, primary.height);
    }
    this.renderMonitorOptions();
  }

  renderMonitorOptions() {
    this.monitorSelect.replaceChildren(
      ...this.displays.map((d, i) =>
        h("option", { value: String(d.index), selected: d.index === this.activeIdx }, `Monitor ${i + 1}${d.is_primary ? " ★" : ""} · ${d.width}×${d.height}`),
      ),
    );
    this.monitorSelect.classList.toggle("hidden", this.displays.length < 2);
    this.renderHudMonitors();
  }

  renderHudMonitors() {
    const multi = this.displays.length >= 2;
    const usePills = this.displays.length <= HUD_MAX_PILLS;
    this.hudMonitors.classList.toggle("hidden", !multi);
    this.hudPills.classList.toggle("hidden", !usePills);
    this.hudSelect.classList.toggle("hidden", usePills);
    const describe = (d, i) => `Monitor ${i + 1}${d.is_primary ? " ★ primary" : ""} · ${d.width}×${d.height}`;
    this.hudPills.replaceChildren(
      ...(usePills
        ? this.displays.map((d, i) => {
            const active = d.index === this.activeIdx;
            return h(
              "button",
              {
                class: `hud-pill${active ? " active" : ""}`,
                type: "button",
                title: describe(d, i),
                "aria-label": describe(d, i),
                "aria-pressed": active ? "true" : "false",
                dataset: { displayIdx: String(d.index) },
                onclick: () => this.selectDisplay(d.index),
              },
              `M${i + 1}`,
              d.is_primary ? h("span", { class: "hud-star", "aria-hidden": "true" }, "★") : null,
            );
          })
        : []),
    );
    this.hudSelect.replaceChildren(
      ...(usePills ? [] : this.displays.map((d, i) => h("option", { value: String(d.index), selected: d.index === this.activeIdx }, describe(d, i)))),
    );
  }

  /** Switch to the previous (-1) or next (+1) monitor in display-list order. */
  cycleDisplay(step) {
    if (this.displays.length < 2) return;
    const pos = Math.max(0, this.displays.findIndex((d) => d.index === this.activeIdx));
    const next = this.displays[(pos + step + this.displays.length) % this.displays.length];
    this.selectDisplay(next.index);
  }

  resizeCanvas(width, height) {
    if (!width || !height) return;
    if (this.canvas.width !== width || this.canvas.height !== height) {
      this.canvas.width = width;
      this.canvas.height = height;
      this.ctx.fillStyle = "#000";
      this.ctx.fillRect(0, 0, width, height);
    }
  }

  show() {
    this.visible = true;
    this.startStream();
    requestAnimationFrame(() => this.canvas.focus({ preventScroll: true }));
  }

  hide() {
    if (this.active) this.session.send(Channel.Screen, Kind.STREAM_STOP, {});
    this.releaseAll();
    this.visible = false;
  }

  startStream() {
    if (!this.active) return;
    this.gotFrame = false;
    this.overlay.textContent = "Waiting for the first frame…";
    this.overlay.classList.remove("hidden");
    this.session.send(Channel.Screen, Kind.SELECT_DISPLAY, { display_idx: this.activeIdx });
  }

  selectDisplay(index) {
    this.releaseAll();
    this.activeIdx = index;
    this.lastMove = null;
    this.renderMonitorOptions();
    this.startStream();
    this.canvas.focus({ preventScroll: true });
    this.revealHud();
  }

  requestKeyframe() {
    if (this.active) this.session.send(Channel.Screen, Kind.REQUEST_KEYFRAME, {});
    this.canvas.focus({ preventScroll: true });
  }

  onSessionReady() {
    this.epoch++;
    this.drawChain = Promise.resolve();
    if (this.visualCache) this.visualCache.reset();
    if (this.visible) this.startStream();
  }

  onSessionLost() {
    this.epoch++;
    this.drawChain = Promise.resolve();
    this.heldKeys.clear();
    this.heldButtons.clear();
    if (this.visualCache) this.visualCache.reset();
    this.overlay.textContent = "Connection lost — reconnecting…";
    this.overlay.classList.remove("hidden");
  }

  /** Run render steps strictly in packet order; stale steps from previous sessions are skipped. */
  enqueue(step) {
    const epoch = this.epoch;
    this.drawChain = this.drawChain.then(() => (epoch === this.epoch ? step() : undefined)).catch((err) => console.warn("desqlo: render step failed", err));
  }

  /** Called for channel 8 (VisualCache) packets routed from app.js. */
  handleVisualCachePacket(packet) {
    if (!this.visualCache) return;
    if (packet.kind === Kind.TILE_OP_BATCH) {
      this.stats.bytes += packet.payload.byteLength;
    }
    this.visualCache.handlePacket(packet);
  }

  /** Notify the desktop panel of session extensions so it can negotiate CACHE_CAPS. */
  onExtensions(extensions) {
    if (Array.isArray(extensions) && extensions.includes("aether.visual_cache.v1") && this.visualCache) {
      this.visualCache.sendCacheCaps();
    }
  }

  handlePacket(packet) {
    const { kind, meta, payload } = packet;
    if (kind === Kind.DISPLAY_LIST) {
      this.displays = meta.displays || [];
      if (typeof meta.active === "number") this.activeIdx = meta.active;
      this.renderMonitorOptions();
      const display = this.displays.find((d) => d.index === this.activeIdx);
      this.enqueue(() => display && this.resizeCanvas(display.width, display.height));
    } else if (kind === Kind.TILE_UPDATE) {
      this.stats.bytes += payload.byteLength;
      if (meta.display_idx !== this.activeIdx) return;
      const decoded = this.decodeTile(meta, payload);
      this.enqueue(async () => {
        const image = await decoded;
        if (!image) return;
        if (image instanceof ImageData) this.ctx.putImageData(image, meta.x, meta.y);
        else {
          this.ctx.drawImage(image, meta.x, meta.y);
          image.close();
        }
        if (!this.gotFrame) {
          this.gotFrame = true;
          this.overlay.classList.add("hidden");
        }
      });
    } else if (kind === Kind.FRAME_END) {
      const match = /"frame_id"\s*:\s*(\d+)/.exec(packet.metaJson);
      if (!match) return;
      // Echo the id textually so u64 values beyond 2^53 survive.
      const ackMeta = `{"frame_id":${match[1]}}`;
      this.enqueue(() => {
        this.stats.frames++;
        this.session.send(Channel.Screen, Kind.FRAME_ACK, ackMeta);
      });
    }
  }

  decodeTile(meta, payload) {
    if (meta.encoding === "RawRgba") {
      if (payload.byteLength !== meta.width * meta.height * 4) return Promise.resolve(null);
      const pixels = new Uint8ClampedArray(payload.byteLength);
      pixels.set(payload);
      return Promise.resolve(new ImageData(pixels, meta.width, meta.height));
    }
    const type = MIME_BY_ENCODING[meta.encoding];
    if (!type) return Promise.resolve(null);
    return createImageBitmap(new Blob([payload], { type })).catch((err) => {
      console.warn("desqlo: tile decode failed", err);
      return null;
    });
  }

  updateStats() {
    const { frames, bytes } = this.stats;
    this.stats = { frames: 0, bytes: 0 };
    if (this.visible) this.statsLabel.textContent = `${frames} fps · ${Math.round((bytes * 8) / 1000)} kbps`;
  }

  toFramePoint(e) {
    const rect = this.canvas.getBoundingClientRect();
    const { width, height } = this.canvas;
    const scale = Math.min(rect.width / width, rect.height / height) || 1;
    const offsetX = (rect.width - width * scale) / 2;
    const offsetY = (rect.height - height * scale) / 2;
    const x = Math.round((e.clientX - rect.left - offsetX) / scale);
    const y = Math.round((e.clientY - rect.top - offsetY) / scale);
    return { x: Math.max(0, Math.min(width - 1, x)), y: Math.max(0, Math.min(height - 1, y)) };
  }

  onPointerMove(e) {
    if (!this.active) return;
    this.pendingMove = this.toFramePoint(e);
    if (!this.moveRaf) this.moveRaf = requestAnimationFrame(() => this.flushMove());
  }

  flushMove() {
    this.moveRaf = 0;
    const p = this.pendingMove;
    this.pendingMove = null;
    if (!p || !this.active) return;
    if (this.lastMove && this.lastMove.x === p.x && this.lastMove.y === p.y) return;
    this.lastMove = p;
    this.session.send(Channel.Input, Kind.MOUSE_MOVE, { display_idx: this.activeIdx, x: p.x, y: p.y });
  }

  onPointerButton(e, down) {
    const button = BUTTON_NAMES[e.button];
    if (!button) return;
    e.preventDefault();
    if (down) {
      this.canvas.focus({ preventScroll: true });
      this.canvas.setPointerCapture?.(e.pointerId);
    }
    if (!this.active) return;
    this.pendingMove = this.toFramePoint(e);
    this.flushMove();
    if (down) this.heldButtons.add(button);
    else if (!this.heldButtons.delete(button)) return;
    this.session.send(Channel.Input, Kind.MOUSE_BUTTON, { button, down });
  }

  onWheel(e) {
    e.preventDefault();
    if (!this.active) return;
    const divisor = e.deltaMode === 1 ? WHEEL_LINES_PER_NOTCH : e.deltaMode === 2 ? 1 : WHEEL_PIXELS_PER_NOTCH;
    this.wheel.x += e.deltaX / divisor;
    this.wheel.y += e.deltaY / divisor;
    const dx = Math.trunc(this.wheel.x);
    const dy = Math.trunc(this.wheel.y);
    if (!dx && !dy) return;
    this.wheel.x -= dx;
    this.wheel.y -= dy;
    this.session.send(Channel.Input, Kind.MOUSE_WHEEL, { dx, dy });
  }

  onKey(e, down) {
    if (!this.active) return;
    e.preventDefault();
    e.stopPropagation();
    let key;
    if (down) {
      key = keyEventToUnifiedKey(e);
      if (key === null) return;
      this.heldKeys.set(e.code || e.key, key);
    } else {
      const id = e.code || e.key;
      key = this.heldKeys.get(id) ?? keyEventToUnifiedKey(e);
      this.heldKeys.delete(id);
      if (key === null) return;
    }
    this.session.send(Channel.Input, Kind.KEY_EVENT, { key, down });
  }

  releaseButtons() {
    for (const button of this.heldButtons) {
      if (this.session.ready) this.session.send(Channel.Input, Kind.MOUSE_BUTTON, { button, down: false });
    }
    this.heldButtons.clear();
  }

  releaseAll() {
    for (const key of this.heldKeys.values()) {
      if (this.session.ready) this.session.send(Channel.Input, Kind.KEY_EVENT, { key, down: false });
    }
    this.heldKeys.clear();
    this.releaseButtons();
  }

  async pasteText() {
    let initial = "";
    try {
      initial = (await navigator.clipboard?.readText?.()) ?? "";
    } catch {
      /* clipboard permission denied: start empty */
    }
    const text = await promptModal("Paste text to remote", {
      label: "This text will be typed into the focused window on the remote desktop.",
      value: initial,
      multiline: true,
      confirmLabel: "Send",
    });
    if (text && this.session.ready) this.session.send(Channel.Input, Kind.CLIPBOARD_SET, { text });
    else if (text) this.toast("Not connected.");
    this.canvas.focus({ preventScroll: true });
  }

  async toggleFullscreen() {
    try {
      if (document.fullscreenElement) {
        await document.exitFullscreen();
      } else {
        await this.stage.requestFullscreen({ navigationUI: "hide" });
        await navigator.keyboard?.lock?.().catch(() => {});
        this.canvas.focus({ preventScroll: true });
      }
    } catch (err) {
      this.toast(`Fullscreen failed: ${err.message}`);
    }
  }

  destroy() {
    clearInterval(this.statsTimer);
    clearTimeout(this.hudTimer);
    cancelAnimationFrame(this.moveRaf);
    document.removeEventListener("fullscreenchange", this.onFullscreenChange);
    if (document.fullscreenElement === this.stage) document.exitFullscreen().catch(() => {});
    if (this.visualCache) this.visualCache.reset();
    this.root.remove();
  }
}
