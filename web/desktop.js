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
const CODEC_JPEG = 2;

const IS_COARSE_POINTER = typeof window !== "undefined" && Boolean(window.matchMedia?.("(pointer: coarse)")?.matches);

function dataByteSize(w, h, data) {
  if (data && typeof data.byteLength === "number") return data.byteLength;
  return w * h * 4;
}

/** Bounded LRU cache of GPU ImageBitmaps (or RGBA Uint8Array in tests) keyed by hex content id. */
export class TileLRU {
  constructor(maxEntries = VC_DEFAULT_MAX_ENTRIES, maxBytes = VC_DEFAULT_MAX_BYTES) {
    this.maxEntries = maxEntries;
    this.maxBytes = maxBytes;
    this.map = new Map(); // id(hex) -> { w, h, bmp, rgba, byteSize, tick }
    this.bytes = 0;
    this.tick = 0;
  }

  get(id) {
    const entry = this.map.get(id);
    if (entry) entry.tick = ++this.tick;
    return entry ?? null;
  }

  set(id, w, h, data) {
    const isBitmap = Boolean(data && data.bmp);
    const bmp = isBitmap ? data.bmp : null;
    const rgba = isBitmap ? null : data;
    const size = dataByteSize(w, h, rgba);
    this.remove(id);
    this._evictUntil(this.maxEntries - 1, this.maxBytes - size);
    if (size > this.maxBytes) {
      bmp?.close?.();
      return; // single tile too large
    }
    this.map.set(id, { w, h, bmp, rgba, byteSize: size, tick: ++this.tick });
    this.bytes += size;
  }

  remove(id) {
    const entry = this.map.get(id);
    if (!entry) return;
    this.bytes -= entry.byteSize;
    entry.bmp?.close?.();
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
      this.bytes -= oldest.byteSize;
      oldest.bmp?.close?.();
      this.map.delete(oldestKey);
    }
  }

  clear() {
    for (const entry of this.map.values()) entry.bmp?.close?.();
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

/**
 * Decode a tile codec payload directly to a GPU-resident `{ bmp }` (zero CPU readback!)
 * or a `Uint8Array` for raw pixels. Callers must handle sync and Promise returns.
 */
function decodeTileCodec(codec, w, h, payload) {
  if (codec === CODEC_RAW) {
    if (payload.byteLength !== w * h * 4) return null;
    return new Uint8Array(payload.buffer ?? payload, payload.byteOffset ?? 0, payload.byteLength);
  }
  if (codec === CODEC_WEBP_LOSSLESS || codec === CODEC_JPEG) {
    const type = codec === CODEC_JPEG ? "image/jpeg" : "image/webp";
    return createImageBitmap(new Blob([payload], { type }))
      .then((bmp) => ({ bmp }))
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
      codecs: ["webp_lossless", "jpeg", "raw"],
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
            const tile = resolved[i];
            if (tile) this._blitDecoded(op.x, op.y, op.w, op.h, tile, false);
            else repairs.push({ type: "region", x: op.x, y: op.y, w: op.w, h: op.h });
            break;
          }
          case TAG_DEFINE: {
            const tile = resolved[i];
            if (tile) {
              this.cache.set(op.id, op.w, op.h, tile);
              this._blitDecoded(op.x, op.y, op.w, op.h, tile, true);
            } else {
              repairs.push({ type: "region", x: op.x, y: op.y, w: op.w, h: op.h });
            }
            break;
          }
          case TAG_REF: {
            const entry = this.cache.get(op.id);
            if (entry) {
              if (entry.bmp) this.ctx.drawImage(entry.bmp, op.x, op.y);
              else this._blitRGBA(op.x, op.y, entry.w, entry.h, entry.rgba);
            } else {
              repairs.push({ type: "missing_object", id: op.id, x: op.x, y: op.y });
            }
            break;
          }
          case TAG_COPY: {
            try {
              if (this.offscreen && typeof this.ctx.drawImage === "function") {
                this.ctx.drawImage(this.offscreen, op.srcX, op.srcY, op.w, op.h, op.dstX, op.dstY, op.w, op.h);
              } else {
                const src = this.offCtx
                  ? this.offCtx.getImageData(op.srcX, op.srcY, op.w, op.h)
                  : this.ctx.getImageData(op.srcX, op.srcY, op.w, op.h);
                this.ctx.putImageData(src, op.dstX, op.dstY);
              }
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

  _blitDecoded(x, y, w, h, decoded, keepBitmap) {
    if (decoded && decoded.bmp) {
      this.ctx.drawImage(decoded.bmp, x, y);
      if (!keepBitmap) decoded.bmp.close?.();
      return;
    }
    this._blitRGBA(x, y, w, h, decoded?.rgba ?? decoded);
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
    this.background = document.hidden;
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
    this.cssFullscreen = false;
    this.dockVisible = IS_COARSE_POINTER || (typeof window !== "undefined" && window.innerWidth <= 720);
    this.touchMode = "trackpad"; // "trackpad" | "direct"
    this.stickyMods = new Set();
    this.modButtons = new Map();
    this.zoom = 1;
    this.panX = 0;
    this.panY = 0;
    this.virtualPtr = null;
    this.touches = new Map();
    this.touchGesture = null;
    this.lastTapAt = 0;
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
    const button = (label, title, onclick, extra = {}) =>
      h("button", { class: "btn btn-sm", type: "button", title, onclick, ...extra }, label);
    this.dockBtn = button("⌨ Keys", "Toggle touch keyboard & shortcut bar", () => this.toggleDock(), {
      "aria-pressed": String(this.dockVisible),
    });
    this.dockBtn.classList.toggle("is-active", this.dockVisible);
    this.fetchClipboard = button("Get Mac text", "Copy the Mac clipboard to this device", () => this.transfer("fetch"));
    this.fetchClipboard.classList.add("hidden");
    this.transferId = 0;
    const toolbar = h(
      "div",
      { class: "toolbar desktop-toolbar" },
      h("span", { class: "toolbar-title" }, "Desktop"),
      this.monitorSelect,
      h("span", { class: "spacer" }),
      this.statsLabel,
      this.dockBtn,
      button("⟳ Keyframe", "Request a full refresh", () => this.requestKeyframe()),
      this.fetchClipboard,
      button("📋 Paste text", "Send local text to the focused remote window (Ctrl/⌘ + Shift + V)", () => this.pasteText()),
      button("⛶ Fullscreen", "Fullscreen (works on iOS & desktop)", () => this.toggleFullscreen()),
    );
    this.canvas = h("canvas", { class: "desktop-canvas", tabindex: "0", width: 1280, height: 720, "aria-label": "Remote desktop" });
    this.canvasWrap = h("div", { class: "desktop-canvas-wrap" }, this.canvas);
    this.vCursor = h("div", { class: "desktop-vcursor hidden", "aria-hidden": "true" });
    this.touchKbdInput = h("input", {
      class: "touch-kbd-input",
      type: "text",
      autocomplete: "off",
      autocorrect: "off",
      autocapitalize: "off",
      spellcheck: "false",
      tabindex: "-1",
      "aria-label": "Mobile keyboard input",
    });
    this.ctx = this.canvas.getContext("2d", { alpha: false });
    this.overlay = h("div", { class: "desktop-overlay" }, "Waiting for the first frame…");
    this.hud = this.buildHud();
    this.dock = this.buildDock();
    this.stage = h(
      "div",
      { class: `desktop-stage${this.dockVisible ? " dock-open" : ""}` },
      this.canvasWrap,
      this.vCursor,
      this.overlay,
      this.hud,
      this.dock,
      this.touchKbdInput,
    );
    this.root = h("div", { class: "panel desktop-panel" }, toolbar, this.stage);
    container.append(this.root);
    this.bindInput();
    this.bindHud();
    this.onFullscreenChange = () => {
      const nativeActive = document.fullscreenElement === this.stage;
      if (!nativeActive) navigator.keyboard?.unlock?.();
      this.syncFullscreen(nativeActive || this.cssFullscreen);
    };
    document.addEventListener("fullscreenchange", this.onFullscreenChange);
    this.onVisibilityChange = () => this.setBackground(document.hidden);
    document.addEventListener("visibilitychange", this.onVisibilityChange);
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
    this.hudTouchBtn = hudButton("🖱 Track", "Switch Trackpad / Direct touch mode", () => this.toggleTouchMode(), "hud-touch");
    this.hudKeysBtn = hudButton("⌨", "Toggle shortcut bar", () => this.toggleDock());
    return h(
      "div",
      { class: "desktop-hud", role: "toolbar", "aria-label": "Fullscreen controls" },
      this.hudMonitors,
      this.hudTouchBtn,
      this.hudKeysBtn,
      hudButton("⟳", "Request a full refresh", () => this.requestKeyframe()),
      hudButton("✕", "Exit fullscreen", () => this.toggleFullscreen(), "hud-exit"),
    );
  }

  buildDock() {
    const mod = (label, key, title) => {
      const btn = h("button", {
        class: "dock-pill dock-mod",
        type: "button",
        title,
        "aria-pressed": "false",
        onclick: () => this.toggleStickyModifier(key),
      }, label);
      this.modButtons.set(key, btn);
      return btn;
    };
    const tap = (label, keys, title, extraClass = "") =>
      h("button", {
        class: `dock-pill ${extraClass}`.trim(),
        type: "button",
        title: title || label,
        onclick: () => this.sendShortcutKeys(keys),
      }, label);

    this.zoomResetBtn = h("button", {
      class: "dock-pill hidden",
      type: "button",
      title: "Reset zoom to 1×",
      onclick: () => this.resetZoom(),
    }, "1×");
    this.touchModeDockBtn = h("button", {
      class: "dock-pill dock-mode",
      type: "button",
      title: "Switch Trackpad vs Direct touch input",
      onclick: () => this.toggleTouchMode(),
    }, "🖱 Trackpad");
    this.hudToggleBtn = h("button", {
      class: "dock-pill dock-hud-btn",
      type: "button",
      title: "Show / hide fullscreen bar",
      onclick: () => (this.stage.classList.contains("hud-visible") ? this.hideHud() : this.revealHud({ sticky: true })),
    }, "⋯ HUD");
    this.fsExitDockBtn = h("button", {
      class: "dock-pill dock-fs-exit",
      type: "button",
      title: "Exit fullscreen",
      onclick: () => this.toggleFullscreen(),
    }, "✕ Exit");

    const dock = h(
      "div",
      { class: "desktop-dock", role: "toolbar", "aria-label": "Mobile keyboard and shortcut dock" },
      h("button", {
        class: "dock-pill dock-primary",
        type: "button",
        title: "Open on-screen keyboard",
        onclick: () => this.openTouchKeyboard(),
      }, "⌨ Type"),
      mod("Ctrl", "Control", "Sticky Ctrl modifier"),
      mod("Alt", "Alt", "Sticky Alt modifier"),
      mod("⌘", "Meta", "Sticky Super / Cmd modifier"),
      mod("⇧", "Shift", "Sticky Shift modifier"),
      tap("Esc", ["Escape"], "Escape"),
      tap("Tab", ["Tab"], "Tab"),
      tap("Ctrl+C", ["Control", { Char: "c" }], "Copy / Interrupt (Ctrl+C)"),
      tap("Ctrl+V", ["Control", { Char: "v" }], "Paste (Ctrl+V)"),
      tap("Ctrl+X", ["Control", { Char: "x" }], "Cut (Ctrl+X)"),
      tap("Ctrl+Z", ["Control", { Char: "z" }], "Undo (Ctrl+Z)"),
      tap("Ctrl+A", ["Control", { Char: "a" }], "Select all (Ctrl+A)"),
      tap("Alt+Tab", ["Alt", "Tab"], "Switch window (Alt+Tab)"),
      tap("⌘", ["Meta"], "App launcher / Start menu"),
      tap("↵", ["Return"], "Enter / Return"),
      tap("⌫", ["Backspace"], "Backspace"),
      tap("Del", ["Delete"], "Delete"),
      tap("←", ["LeftArrow"], "Left Arrow"),
      tap("↑", ["UpArrow"], "Up Arrow"),
      tap("↓", ["DownArrow"], "Down Arrow"),
      tap("→", ["RightArrow"], "Right Arrow"),
      tap("Home", ["Home"], "Home"),
      tap("End", ["End"], "End"),
      tap("PgUp", ["PageUp"], "Page Up"),
      tap("PgDn", ["PageDown"], "Page Down"),
      this.touchModeDockBtn,
      this.zoomResetBtn,
      this.hudToggleBtn,
      this.fsExitDockBtn,
    );
    for (const type of ["pointerdown", "pointerup", "click", "wheel", "contextmenu"]) {
      dock.addEventListener(type, (e) => e.stopPropagation());
    }
    return dock;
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
    c.addEventListener("paste", (e) => {
      e.preventDefault();
      const text = e.clipboardData?.getData("text/plain");
      if (this.textClipboard && !this.reviewPaste && e.isTrusted) {
        if (text) this.transfer("paste", text);
        else this.toast?.("Only plain text can be pasted.", "info");
      } else if (text) this.pasteText(text);
      this.reviewPaste = false;
    });
    c.addEventListener("blur", () => this.releaseAll());
    this.bindTouchKeyboard();
  }

  bindTouchKeyboard() {
    const el = this.touchKbdInput;
    el.addEventListener("keydown", (e) => {
      if (!this.active) return;
      if (e.isComposing || e.key === "Unidentified" || e.keyCode === 229) return;
      const key = keyEventToUnifiedKey(e);
      if (key === null) return;
      if (key === "Backspace" || key === "Return" || key === "Escape" || key === "Tab" || e.ctrlKey || e.altKey || e.metaKey || this.stickyMods.size > 0) {
        e.preventDefault();
        this._sendKeyWithSticky(key);
      }
    });
    el.addEventListener("input", (e) => {
      if (e.isComposing) return;
      this._flushTouchKeyboard();
    });
    el.addEventListener("compositionend", () => this._flushTouchKeyboard());
    for (const type of ["pointerdown", "pointerup", "click"]) {
      el.addEventListener(type, (e) => e.stopPropagation());
    }
  }

  _flushTouchKeyboard() {
    const val = this.touchKbdInput.value;
    this.touchKbdInput.value = "";
    if (!val || !this.active) return;
    if (this.stickyMods.size > 0 && [...val].length === 1) {
      this._sendKeyWithSticky({ Char: val });
      return;
    }
    this.stickyModsClear();
    if ([...val].length === 1 && val.charCodeAt(0) < 127) {
      const k = { Char: val };
      this.session.send(Channel.Input, Kind.KEY_EVENT, { key: k, down: true });
      this.session.send(Channel.Input, Kind.KEY_EVENT, { key: k, down: false });
    } else {
      this.session.send(Channel.Input, Kind.CLIPBOARD_SET, { text: val });
    }
  }

  openTouchKeyboard() {
    this.touchKbdInput.focus({ preventScroll: true });
  }

  toggleDock(force) {
    this.dockVisible = typeof force === "boolean" ? force : !this.dockVisible;
    this.stage.classList.toggle("dock-open", this.dockVisible);
    this.dockBtn?.classList.toggle("is-active", this.dockVisible);
    this.dockBtn?.setAttribute("aria-pressed", String(this.dockVisible));
  }

  toggleTouchMode() {
    this.touchMode = this.touchMode === "trackpad" ? "direct" : "trackpad";
    const track = this.touchMode === "trackpad";
    if (this.touchModeDockBtn) this.touchModeDockBtn.textContent = track ? "🖱 Trackpad" : "👆 Direct";
    if (this.hudTouchBtn) this.hudTouchBtn.textContent = track ? "🖱 Track" : "👆 Direct";
    if (!track) this.vCursor.classList.add("hidden");
    else if (this.virtualPtr) this._positionVirtualCursor();
  }

  toggleStickyModifier(modKey) {
    const active = !this.stickyMods.has(modKey);
    if (active) {
      this.stickyMods.add(modKey);
      if (this.active) this.session.send(Channel.Input, Kind.KEY_EVENT, { key: modKey, down: true });
    } else {
      this.stickyMods.delete(modKey);
      if (this.active) this.session.send(Channel.Input, Kind.KEY_EVENT, { key: modKey, down: false });
    }
    const btn = this.modButtons.get(modKey);
    if (btn) {
      btn.classList.toggle("active", active);
      btn.setAttribute("aria-pressed", String(active));
    }
  }

  stickyModsClear() {
    if (!this.stickyMods.size) return;
    for (const modKey of this.stickyMods) {
      if (this.active) this.session.send(Channel.Input, Kind.KEY_EVENT, { key: modKey, down: false });
      const btn = this.modButtons.get(modKey);
      if (btn) {
        btn.classList.remove("active");
        btn.setAttribute("aria-pressed", "false");
      }
    }
    this.stickyMods.clear();
  }

  _sendKeyWithSticky(key) {
    if (!this.active) return;
    this.session.send(Channel.Input, Kind.KEY_EVENT, { key, down: true });
    this.session.send(Channel.Input, Kind.KEY_EVENT, { key, down: false });
    this.stickyModsClear();
  }

  sendShortcutKeys(keys) {
    if (!this.active || !Array.isArray(keys) || !keys.length) return;
    const heldByDock = keys.filter((k) => !this.stickyMods.has(k));
    const extraMods = heldByDock.slice(0, -1);
    const mainKey = heldByDock[heldByDock.length - 1] ?? keys[keys.length - 1];
    for (const m of extraMods) this.session.send(Channel.Input, Kind.KEY_EVENT, { key: m, down: true });
    this.session.send(Channel.Input, Kind.KEY_EVENT, { key: mainKey, down: true });
    this.session.send(Channel.Input, Kind.KEY_EVENT, { key: mainKey, down: false });
    for (let i = extraMods.length - 1; i >= 0; i--) {
      this.session.send(Channel.Input, Kind.KEY_EVENT, { key: extraMods[i], down: false });
    }
    this.stickyModsClear();
  }

  get active() {
    return this.visible && !this.background && this.session.ready;
  }

  setBackground(hidden) {
    if (hidden === this.background) return;
    // Release held input while the panel is still active. Keep the encrypted
    // session and selected monitor, then request a fresh baseline on return.
    if (hidden && this.visible) {
      this.releaseAll();
      if (this.session.ready) this.session.send(Channel.Screen, Kind.STREAM_STOP, {});
    }
    this.background = hidden;
    if (!hidden && this.visible) this.startStream();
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
    this.clearTransfer();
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
    this.setClipboard(false);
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
    if (packet.channel === Channel.Input) {
      if (kind === Kind.CLIPBOARD_TRANSFER) this.receiveTransfer(meta);
      return;
    }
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
    if (e.pointerType === "touch") {
      this.onTouchMove(e);
      return;
    }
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
    if (e.pointerType === "touch") {
      if (down) this.onTouchDown(e);
      else this.onTouchUp(e);
      return;
    }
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

  _ensureVirtualPointer() {
    if (!this.virtualPtr) {
      this.virtualPtr = { x: Math.floor(this.canvas.width / 2), y: Math.floor(this.canvas.height / 2) };
    }
    return this.virtualPtr;
  }

  _positionVirtualCursor() {
    if (!this.virtualPtr || this.touchMode !== "trackpad") {
      this.vCursor.classList.add("hidden");
      return;
    }
    const cRect = this.canvas.getBoundingClientRect();
    const sRect = this.stage.getBoundingClientRect();
    const { width, height } = this.canvas;
    const scale = Math.min(cRect.width / width, cRect.height / height) || 1;
    const offsetX = (cRect.width - width * scale) / 2;
    const offsetY = (cRect.height - height * scale) / 2;
    const px = cRect.left - sRect.left + offsetX + this.virtualPtr.x * scale;
    const py = cRect.top - sRect.top + offsetY + this.virtualPtr.y * scale;
    this.vCursor.style.transform = `translate(${Math.round(px)}px, ${Math.round(py)}px)`;
    this.vCursor.classList.remove("hidden");
  }

  _applyZoomTransform() {
    const z = this.zoom;
    if (z <= 1.02) {
      this.zoom = 1;
      this.panX = 0;
      this.panY = 0;
      this.canvasWrap.style.transform = "";
      this.zoomResetBtn?.classList.add("hidden");
    } else {
      const sRect = this.stage.getBoundingClientRect();
      const maxX = (sRect.width * (z - 1)) / 2;
      const maxY = (sRect.height * (z - 1)) / 2;
      this.panX = Math.max(-maxX, Math.min(maxX, this.panX));
      this.panY = Math.max(-maxY, Math.min(maxY, this.panY));
      this.canvasWrap.style.transform = `translate(${this.panX}px, ${this.panY}px) scale(${z})`;
      if (this.zoomResetBtn) {
        this.zoomResetBtn.textContent = `${z.toFixed(1)}×`;
        this.zoomResetBtn.classList.remove("hidden");
      }
    }
    this._positionVirtualCursor();
  }

  resetZoom() {
    this.zoom = 1;
    this._applyZoomTransform();
  }

  _clearLongPress() {
    if (this.touchGesture?.longPressTimer) {
      clearTimeout(this.touchGesture.longPressTimer);
      this.touchGesture.longPressTimer = 0;
    }
  }

  onTouchDown(e) {
    e.preventDefault();
    this.canvas.setPointerCapture?.(e.pointerId);
    this.touches.set(e.pointerId, { x: e.clientX, y: e.clientY });
    this._clearLongPress();
    if (!this.active) return;

    if (this.touches.size === 1) {
      const now = performance.now();
      const dragTap = this.touchMode === "trackpad" && now - this.lastTapAt < 280;
      const ptr = this.touchMode === "trackpad" ? this._ensureVirtualPointer() : this.toFramePoint(e);
      if (this.touchMode === "trackpad") this._positionVirtualCursor();
      if (dragTap) {
        this.lastTapAt = 0;
        this.heldButtons.add("left");
        this.session.send(Channel.Input, Kind.MOUSE_BUTTON, { button: "left", down: true });
      }
      const lpTimer = setTimeout(() => {
        if (!this.touchGesture || this.touchGesture.moved || this.touches.size !== 1) return;
        this.touchGesture.longPressed = true;
        const p = this.touchMode === "trackpad" ? this._ensureVirtualPointer() : this.toFramePoint(e);
        this.session.send(Channel.Input, Kind.MOUSE_MOVE, { display_idx: this.activeIdx, x: p.x, y: p.y });
        this.session.send(Channel.Input, Kind.MOUSE_BUTTON, { button: "right", down: true });
        this.session.send(Channel.Input, Kind.MOUSE_BUTTON, { button: "right", down: false });
        this.vCursor.classList.add("pulse");
        setTimeout(() => this.vCursor.classList.remove("pulse"), 220);
      }, 460);
      this.touchGesture = {
        mode: "one",
        startX: e.clientX,
        startY: e.clientY,
        lastX: e.clientX,
        lastY: e.clientY,
        startAt: now,
        moved: false,
        dragging: dragTap,
        longPressed: false,
        longPressTimer: lpTimer,
        lastFramePt: ptr,
      };
    } else if (this.touches.size === 2) {
      const pts = [...this.touches.values()];
      const dx = pts[1].x - pts[0].x;
      const dy = pts[1].y - pts[0].y;
      const midX = (pts[0].x + pts[1].x) / 2;
      const midY = (pts[0].y + pts[1].y) / 2;
      if (this.touchGesture?.dragging) {
        this.releaseButtons();
      }
      this.touchGesture = {
        mode: "two",
        prevDist: Math.hypot(dx, dy) || 1,
        prevMidX: midX,
        prevMidY: midY,
        startAt: performance.now(),
        moved: false,
        pinchActive: false,
        longPressTimer: 0,
      };
    }
  }

  onTouchMove(e) {
    if (!this.touches.has(e.pointerId) || !this.touchGesture) return;
    this.touches.set(e.pointerId, { x: e.clientX, y: e.clientY });
    if (this.touchGesture.mode === "one" && this.touches.size === 1) {
      const g = this.touchGesture;
      const dx = e.clientX - g.lastX;
      const dy = e.clientY - g.lastY;
      g.lastX = e.clientX;
      g.lastY = e.clientY;
      if (!g.moved && Math.hypot(e.clientX - g.startX, e.clientY - g.startY) > 7) {
        g.moved = true;
        this._clearLongPress();
      }
      if (!g.moved) return;
      if (this.touchMode === "trackpad") {
        const ptr = this._ensureVirtualPointer();
        const rect = this.canvas.getBoundingClientRect();
        const { width, height } = this.canvas;
        const scale = Math.min(rect.width / width, rect.height / height) || 1;
        const gain = 1.45;
        ptr.x = Math.max(0, Math.min(width - 1, Math.round(ptr.x + (dx / scale) * gain)));
        ptr.y = Math.max(0, Math.min(height - 1, Math.round(ptr.y + (dy / scale) * gain)));
        this._positionVirtualCursor();
        this.pendingMove = { ...ptr };
        if (!this.moveRaf) this.moveRaf = requestAnimationFrame(() => this.flushMove());
      } else {
        const p = this.toFramePoint(e);
        g.lastFramePt = p;
        this.pendingMove = p;
        if (!this.moveRaf) this.moveRaf = requestAnimationFrame(() => this.flushMove());
      }
    } else if (this.touches.size === 2) {
      const g = this.touchGesture;
      const pts = [...this.touches.values()];
      const dist = Math.hypot(pts[1].x - pts[0].x, pts[1].y - pts[0].y) || 1;
      const midX = (pts[0].x + pts[1].x) / 2;
      const midY = (pts[0].y + pts[1].y) / 2;
      const distRatio = dist / (g.prevDist || dist);
      const midDy = midY - g.prevMidY;
      const midDx = midX - g.prevMidX;
      if (Math.abs(distRatio - 1) > 0.04 || this.zoom > 1.05) {
        g.pinchActive = true;
        g.moved = true;
        this.zoom = Math.max(1, Math.min(3, this.zoom * distRatio));
        this.panX += midDx;
        this.panY += midDy;
        this._applyZoomTransform();
      } else if (Math.abs(midDy) >= 4 || Math.abs(midDx) >= 4) {
        g.moved = true;
        this.wheel.x -= midDx / 28;
        this.wheel.y -= midDy / 28;
        const wx = Math.trunc(this.wheel.x);
        const wy = Math.trunc(this.wheel.y);
        if (wx || wy) {
          this.wheel.x -= wx;
          this.wheel.y -= wy;
          this.session.send(Channel.Input, Kind.MOUSE_WHEEL, { dx: wx, dy: wy });
        }
      }
      g.prevDist = dist;
      g.prevMidX = midX;
      g.prevMidY = midY;
    }
  }

  onTouchUp(e) {
    this.touches.delete(e.pointerId);
    const g = this.touchGesture;
    this._clearLongPress();
    if (!g) return;
    if (g.mode === "two") {
      if (!g.moved && performance.now() - g.startAt < 260 && this.touches.size === 0) {
        this.session.send(Channel.Input, Kind.MOUSE_BUTTON, { button: "right", down: true });
        this.session.send(Channel.Input, Kind.MOUSE_BUTTON, { button: "right", down: false });
      }
      if (this.touches.size === 0) this.touchGesture = null;
      return;
    }
    if (g.dragging) {
      this.releaseButtons();
      this.touchGesture = null;
      return;
    }
    if (!g.moved && !g.longPressed && performance.now() - g.startAt < 250) {
      const p = this.touchMode === "trackpad" ? this._ensureVirtualPointer() : this.toFramePoint(e);
      if (this.touchMode === "trackpad") this._positionVirtualCursor();
      this.session.send(Channel.Input, Kind.MOUSE_MOVE, { display_idx: this.activeIdx, x: p.x, y: p.y });
      this.session.send(Channel.Input, Kind.MOUSE_BUTTON, { button: "left", down: true });
      this.session.send(Channel.Input, Kind.MOUSE_BUTTON, { button: "left", down: false });
      this.lastTapAt = performance.now();
    }
    if (this.touches.size === 0) this.touchGesture = null;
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

  setClipboard(enabled, host = "Mac") {
    this.clipboardHost = host;
    this.fetchClipboard.textContent = "Get " + host + " text";
    this.fetchClipboard.title = "Copy the " + host + " clipboard to this device";
    this.clearTransfer();
    this.textClipboard = enabled;
    this.fetchClipboard.classList.toggle("hidden", !enabled);
  }

  clearTransfer() {
    clearTimeout(this.transferTimer);
    this.pendingTransfer = null;
    this.reviewPaste = false;
  }

  transfer(op, text) {
    if (!this.active || this.session.observer || !this.textClipboard) return;
    if (text && new TextEncoder().encode(text).length > 65536) return this.toast?.("Paste up to 64 KiB of text at a time.");
    this.releaseAll();
    this.clearTransfer();
    this.canvas.focus({preventScroll:true});
    const id = ++this.transferId;
    if (!this.session.send(Channel.Input, Kind.CLIPBOARD_TRANSFER, {op, id, text})) return;
    this.pendingTransfer = {op, id};
    this.transferTimer = setTimeout(() => {
      this.clearTransfer();
      this.toast?.(this.clipboardHost + " clipboard did not respond. Try again.");
    }, 6000);
  }

  async receiveTransfer({id, text, error}) {
    if (!this.pendingTransfer || id !== this.pendingTransfer.id) return;
    const {op} = this.pendingTransfer;
    this.clearTransfer();
    const current = () => this.active && this.textClipboard && !this.session.observer &&
      this.transferId === id && this.canvas.isConnected && document.activeElement === this.canvas;
    if (!current()) return;
    if (error) return this.toast?.(error);
    if (op === "paste" || typeof text !== "string" || !text || new TextEncoder().encode(text).length > 65536) return;
    try {
      await navigator.clipboard.writeText(text);
      if (current()) this.toast?.(this.clipboardHost + " text copied to this device.", "success", 1800);
    } catch {
      if (current()) await promptModal("Copy " + this.clipboardHost + " text", {
        label:"Clipboard access blocked. Press Ctrl+C or ⌘C to copy the selected text.",
        multiline:true, value:text, confirmLabel:"Done",
      });
    }
  }

  async pasteText(value = "") {
    if (!this.active || this.session.observer) {
      this.toast?.("Paste requires an active operator session.", "info");
      return;
    }
    const epoch = this.epoch;
    this.releaseAll();
    const text = await promptModal("Paste text", {
      label: "Review the text before sending. Line breaks can run commands in a terminal.",
      placeholder: "Paste here with Ctrl+V or ⌘V",
      multiline: true, value, confirmLabel: "Send text",
    });
    if (!this.active || this.session.observer || this.epoch !== epoch || !this.canvas.isConnected) {
      if (text) this.toast?.("Session changed. Text was not sent.", "info");
      return;
    }
    this.canvas.focus({ preventScroll: true });
    if (!text) return;
    if (new TextEncoder().encode(text).length > 64 * 1024) {
      this.toast?.("Paste up to 64 KiB of text at a time.");
      return;
    }
    this.session.send(Channel.Input, Kind.CLIPBOARD_SET, { text });
  }

  onKey(e, down) {
    if (!this.active) return;
    const chord = (e.ctrlKey || e.metaKey) && !e.altKey;
    if (this.textClipboard && chord && !e.shiftKey && ["KeyC","KeyV"].includes(e.code)) {
      if (e.code === "KeyC" || e.repeat) e.preventDefault();
      if (down && !e.repeat) {
        if (e.code === "KeyC") this.transfer("copy");
        else if (e.ctrlKey && !e.metaKey && /Mac/.test(navigator.platform)) {
          // On macOS only Command+V produces a native paste event.
          e.preventDefault();
          this.releaseAll();
          const epoch = this.epoch;
          navigator.clipboard?.readText().then(text => {
            if (text && this.epoch === epoch && document.activeElement === this.canvas) this.transfer("paste", text);
          }).catch(() => this.toast?.("Press ⌘V or use Paste text.", "info"));
        } else { this.releaseAll(); this.reviewPaste = false; }
      }
      return;
    }
    // Older hosts keep ordinary paste in the remote application.
    if (e.code === "KeyV" && (e.ctrlKey || e.metaKey) && e.shiftKey && !e.altKey) {
      this.reviewPaste = down;
      if (!down) return;
      // Let the browser deliver its native paste event to the focused canvas.
      if (!e.repeat) this.releaseAll();
      return;
    }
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
    this.touches.clear();
    this._clearLongPress();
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
    this.stickyModsClear();
    this.releaseButtons();
  }

  syncFullscreen(active) {
    this.stage.classList.toggle("fullscreen", active);
    document.body.classList.toggle("mobile-fullscreen", active);
    if (active) {
      this.revealHud({ sticky: IS_COARSE_POINTER });
    } else {
      clearTimeout(this.hudTimer);
      this.stage.classList.remove("hud-visible");
    }
    requestAnimationFrame(() => this._positionVirtualCursor());
  }

  async toggleFullscreen() {
    if (document.fullscreenElement === this.stage) {
      this.cssFullscreen = false;
      await document.exitFullscreen().catch(() => {});
      this.syncFullscreen(false);
      return;
    }
    if (this.cssFullscreen) {
      this.cssFullscreen = false;
      this.syncFullscreen(false);
      return;
    }
    const supportsNative = Boolean(document.fullscreenEnabled && typeof this.stage.requestFullscreen === "function");
    if (supportsNative) {
      try {
        await this.stage.requestFullscreen({ navigationUI: "hide" });
        await navigator.keyboard?.lock?.().catch(() => {});
        this.syncFullscreen(true);
        this.canvas.focus({ preventScroll: true });
        return;
      } catch {
        // Fall through to viewport CSS fullscreen (iOS Safari / embedded webviews).
      }
    }
    this.cssFullscreen = true;
    this.syncFullscreen(true);
  }

  destroy() {
    this.clearTransfer();
    clearInterval(this.statsTimer);
    clearTimeout(this.hudTimer);
    this._clearLongPress();
    cancelAnimationFrame(this.moveRaf);
    document.body.classList.remove("mobile-fullscreen");
    document.removeEventListener("fullscreenchange", this.onFullscreenChange);
    document.removeEventListener("visibilitychange", this.onVisibilityChange);
    if (document.fullscreenElement === this.stage) document.exitFullscreen().catch(() => {});
    if (this.visualCache) this.visualCache.reset();
    this.root.remove();
  }
}
