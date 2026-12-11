// Desktop tab: dirty-tile canvas renderer plus mouse/keyboard/clipboard input.

import { Channel, Kind, keyEventToUnifiedKey } from "./protocol.js";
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
    this.build(container);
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
    if (this.visible) this.startStream();
  }

  onSessionLost() {
    this.epoch++;
    this.drawChain = Promise.resolve();
    this.heldKeys.clear();
    this.heldButtons.clear();
    this.overlay.textContent = "Connection lost — reconnecting…";
    this.overlay.classList.remove("hidden");
  }

  /** Run render steps strictly in packet order; stale steps from previous sessions are skipped. */
  enqueue(step) {
    const epoch = this.epoch;
    this.drawChain = this.drawChain.then(() => (epoch === this.epoch ? step() : undefined)).catch((err) => console.warn("desqlo: render step failed", err));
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
    this.root.remove();
  }
}
