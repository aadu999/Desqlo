import { labels } from "./catalog.js";
// Shell tab: DOM renderer for the vt.js emulator plus the SHELL_* channel glue.

import { Channel, Kind } from "./protocol.js";
import { h } from "./ui.js";
import { TerminalEmulator } from "./vt.js";

const textEncoder = new TextEncoder();

const CURSOR_FINALS = { ArrowUp: "A", ArrowDown: "B", ArrowRight: "C", ArrowLeft: "D", Home: "H", End: "F" };
const TILDE_KEYS = { Insert: 2, Delete: 3, PageUp: 5, PageDown: 6, F5: 15, F6: 17, F7: 18, F8: 19, F9: 20, F10: 21, F11: 23, F12: 24 };
const SS3_KEYS = { F1: "P", F2: "Q", F3: "R", F4: "S" };
const CTRL_SYMBOLS = {
  " ": "\x00", "@": "\x00", "2": "\x00", "[": "\x1b", "3": "\x1b", "\\": "\x1c", "4": "\x1c",
  "]": "\x1d", "5": "\x1d", "^": "\x1e", "6": "\x1e", "_": "\x1f", "-": "\x1f", "/": "\x1f", "7": "\x1f",
  "?": "\x7f", "8": "\x7f",
};

/** Translate a KeyboardEvent-like object to the byte string a terminal would send, or null. */
export function keyToSequence(e, { appCursor = false } = {}) {
  const { key, code = "", ctrlKey: ctrl, altKey: alt, shiftKey: shift, metaKey: meta } = e;
  if (meta) return null;
  const mod = 1 + (shift ? 1 : 0) + (alt ? 2 : 0) + (ctrl ? 4 : 0);
  if (CURSOR_FINALS[key]) {
    const c = CURSOR_FINALS[key];
    if (mod > 1) return `\x1b[1;${mod}${c}`;
    return appCursor ? `\x1bO${c}` : `\x1b[${c}`;
  }
  if (TILDE_KEYS[key]) return mod > 1 ? `\x1b[${TILDE_KEYS[key]};${mod}~` : `\x1b[${TILDE_KEYS[key]}~`;
  if (SS3_KEYS[key]) return mod > 1 ? `\x1b[1;${mod}${SS3_KEYS[key]}` : `\x1bO${SS3_KEYS[key]}`;
  switch (key) {
    case "Enter": return alt ? "\x1b\r" : "\r";
    case "Backspace": return ctrl ? "\x08" : alt ? "\x1b\x7f" : "\x7f";
    case "Tab": return shift ? "\x1b[Z" : "\t";
    case "Escape": return "\x1b";
    default: break;
  }
  const printable = typeof key === "string" && [...key].length === 1;
  if (ctrl && alt && printable && !/^Key[A-Z]$/.test(code)) return key; // AltGr on Windows
  if (ctrl) {
    let seq = null;
    if (/^Key[A-Z]$/.test(code)) seq = String.fromCharCode(code.charCodeAt(3) - 64);
    else if (printable && /^[a-z]$/i.test(key)) seq = String.fromCharCode(key.toUpperCase().charCodeAt(0) - 64);
    else if (code === "Space") seq = "\x00";
    else if (printable && CTRL_SYMBOLS[key] !== undefined) seq = CTRL_SYMBOLS[key];
    else if (/^Digit[2-8]$/.test(code)) seq = CTRL_SYMBOLS[code.slice(5)];
    if (seq === null) return null;
    return alt ? `\x1b${seq}` : seq;
  }
  if (printable) return alt ? `\x1b${key}` : key;
  return null;
}

function palette256(n) {
  if (n < 232) {
    const levels = [0, 95, 135, 175, 215, 255];
    const i = n - 16;
    const hex = (v) => v.toString(16).padStart(2, "0");
    return `#${hex(levels[Math.floor(i / 36)])}${hex(levels[Math.floor(i / 6) % 6])}${hex(levels[i % 6])}`;
  }
  const g = (8 + (n - 232) * 10).toString(16).padStart(2, "0");
  return `#${g}${g}${g}`;
}

function applyColor(el, color, prop, classPrefix) {
  if (color === null) return;
  if (color === "fg" || color === "bg") el.classList.add(`${classPrefix}-${color}`);
  else if (typeof color === "number" && color < 16) el.classList.add(`${classPrefix}${color}`);
  else el.style[prop] = typeof color === "number" ? palette256(color) : color;
}

function penNeedsSpan(pen) {
  return pen.fg !== null || pen.bg !== null || pen.bold || pen.dim || pen.italic || pen.underline || pen.inverse || pen.hidden || pen.strike;
}

function styledSpan(pen, text) {
  const span = document.createElement("span");
  span.textContent = text;
  let fg = pen.fg;
  let bg = pen.bg;
  if (pen.bold && typeof fg === "number" && fg < 8) fg += 8;
  if (pen.inverse) [fg, bg] = [bg ?? "bg", fg ?? "fg"];
  applyColor(span, fg, "color", "f");
  applyColor(span, bg, "backgroundColor", "b");
  if (pen.bold) span.classList.add("t-bold");
  if (pen.dim) span.classList.add("t-dim");
  if (pen.italic) span.classList.add("t-italic");
  if (pen.underline) span.classList.add("t-underline");
  if (pen.strike) span.classList.add("t-strike");
  if (pen.hidden) span.classList.add("t-hidden");
  return span;
}

/** DOM view over a TerminalEmulator; renders dirty rows on animation frames. */
export class TerminalView {
  constructor(host, { onData, onResize }) {
    this.onData = onData;
    this.onResize = onResize;
    this.emu = new TerminalEmulator(80, 24, { onResponse: (s) => this.onData(s), onBell: () => this.bell() });
    this.decoder = new TextDecoder("utf-8");
    this.viewOffset = 0;
    this.lastPushed = 0;
    this.slots = [];
    this.focused = false;
    this.rafPending = false;
    this.cell = { w: 8, h: 16 };

    this.screen = h("div", { class: "term-screen" });
    this.measure = h("span", { class: "term-measure", "aria-hidden": "true" }, "W".repeat(40));
    this.input = h("textarea", { class: "term-input", autocapitalize: "off", autocomplete: "off", spellcheck: false, "aria-label": "Terminal input" });
    this.scrollBadge = h("button", { class: "term-scroll-badge hidden", type: "button", onclick: () => this.scrollToBottom() }, "↓ Back to live output");
    this.root = h("div", { class: "term", tabindex: "-1" }, this.screen, this.measure, this.input, this.scrollBadge);
    host.append(this.root);

    this.bindEvents();
    this.resizeObserver = new ResizeObserver(() => this.scheduleFit());
    this.resizeObserver.observe(this.root);
    this.scheduleRender();
  }

  bindEvents() {
    this.root.addEventListener("mouseup", () => {
      const sel = window.getSelection()?.toString();
      if (sel) navigator.clipboard?.writeText(sel).catch(() => {});
      else this.focus();
    });
    this.root.addEventListener("wheel", (e) => this.onWheel(e), { passive: false });
    this.input.addEventListener("keydown", (e) => this.onKeyDown(e));
    this.input.addEventListener("input", (e) => {
      if (e.isComposing) return;
      this.flushInputValue();
    });
    this.input.addEventListener("compositionend", () => this.flushInputValue());
    this.input.addEventListener("paste", (e) => {
      e.preventDefault();
      this.paste(e.clipboardData?.getData("text/plain") ?? "");
    });
    this.input.addEventListener("focus", () => this.setFocused(true));
    this.input.addEventListener("blur", () => this.setFocused(false));
  }

  setFocused(focused) {
    this.focused = focused;
    this.root.classList.toggle("focused", focused);
    this.invalidateCursor();
  }

  flushInputValue() {
    const value = this.input.value;
    this.input.value = "";
    if (value) this.userInput(value.replace(/\n/g, "\r"));
  }

  userInput(data) {
    this.scrollToBottom();
    this.onData(data);
  }

  paste(text) {
    if (!text) return;
    const normalized = text.replace(/\r\n?/g, "\n").replace(/\n/g, "\r");
    this.userInput(this.emu.bracketedPaste ? `\x1b[200~${normalized}\x1b[201~` : normalized);
  }

  copySelection() {
    const sel = window.getSelection()?.toString();
    if (sel) navigator.clipboard?.writeText(sel).catch(() => {});
    return !!sel;
  }

  onKeyDown(e) {
    if (e.isComposing || e.keyCode === 229) return;
    const ctrlOrMeta = e.ctrlKey || e.metaKey;
    if ((e.ctrlKey && e.shiftKey && e.code === "KeyC") || (e.metaKey && e.code === "KeyC")) {
      e.preventDefault();
      this.copySelection();
      return;
    }
    if ((e.ctrlKey && e.shiftKey && e.code === "KeyV") || (e.metaKey && e.code === "KeyV")) return; // native paste event
    if (e.shiftKey && !ctrlOrMeta && (e.key === "PageUp" || e.key === "PageDown")) {
      e.preventDefault();
      this.scrollView(e.key === "PageUp" ? this.emu.rows - 1 : -(this.emu.rows - 1));
      return;
    }
    const seq = keyToSequence(e, { appCursor: this.emu.appCursorKeys });
    if (seq === null) return;
    e.preventDefault();
    this.userInput(seq);
  }

  onWheel(e) {
    e.preventDefault();
    const lines = e.deltaMode === 1 ? e.deltaY : e.deltaMode === 2 ? e.deltaY * this.emu.rows : e.deltaY / this.cell.h;
    this.wheelAccum = (this.wheelAccum || 0) + lines;
    const whole = Math.trunc(this.wheelAccum);
    if (!whole) return;
    this.wheelAccum -= whole;
    if (this.emu.altScreen) {
      const seq = this.emu.appCursorKeys ? (whole < 0 ? "\x1bOA" : "\x1bOB") : whole < 0 ? "\x1b[A" : "\x1b[B";
      this.onData(seq.repeat(Math.min(Math.abs(whole), 10)));
    } else {
      this.scrollView(-whole);
    }
  }

  scrollView(delta) {
    const max = this.emu.altScreen ? 0 : this.emu.scrollback.length;
    this.viewOffset = Math.max(0, Math.min(max, this.viewOffset + delta));
    this.scheduleRender();
  }

  scrollToBottom() {
    if (this.viewOffset !== 0) {
      this.viewOffset = 0;
      this.scheduleRender();
    }
  }

  focus() {
    this.input.focus({ preventScroll: true });
  }

  bell() {
    this.root.classList.remove("bell");
    void this.root.offsetWidth;
    this.root.classList.add("bell");
  }

  /** Feed raw terminal bytes from the remote PTY. */
  write(bytes) {
    this.emu.write(this.decoder.decode(bytes, { stream: true }));
    this.scheduleRender();
  }

  writeText(text) {
    this.emu.write(text);
    this.scheduleRender();
  }

  invalidateCursor() {
    for (const slot of this.slots) slot.cursor = -2;
    this.scheduleRender();
  }

  scheduleRender() {
    if (this.rafPending) return;
    this.rafPending = true;
    requestAnimationFrame(() => this.render());
  }

  scheduleFit() {
    clearTimeout(this.fitTimer);
    this.fitTimer = setTimeout(() => this.fit(), 120);
  }

  /** Recompute cols/rows from the container size; returns true if the grid changed. */
  fit() {
    const rect = this.root.getBoundingClientRect();
    if (rect.width < 20 || rect.height < 20) return false;
    const m = this.measure.getBoundingClientRect();
    if (m.width > 0) this.cell = { w: m.width / 40, h: m.height };
    const style = getComputedStyle(this.root);
    const padX = parseFloat(style.paddingLeft) + parseFloat(style.paddingRight);
    const padY = parseFloat(style.paddingTop) + parseFloat(style.paddingBottom);
    const cols = Math.max(10, Math.floor((rect.width - padX) / this.cell.w));
    const rows = Math.max(3, Math.floor((rect.height - padY) / this.cell.h));
    if (cols === this.emu.cols && rows === this.emu.rows) return false;
    this.emu.resize(cols, rows);
    this.viewOffset = 0;
    this.scheduleRender();
    this.onResize(cols, rows);
    return true;
  }

  get size() {
    return { cols: this.emu.cols, rows: this.emu.rows };
  }

  render() {
    this.rafPending = false;
    const emu = this.emu;
    while (this.slots.length < emu.rows) {
      const el = h("div", { class: "term-row" });
      this.screen.append(el);
      this.slots.push({ el, line: null, version: -1, cursor: -2 });
    }
    while (this.slots.length > emu.rows) this.slots.pop().el.remove();

    const pushed = emu.scrollbackPushed - this.lastPushed;
    this.lastPushed = emu.scrollbackPushed;
    const scrollback = emu.altScreen ? [] : emu.scrollback;
    if (this.viewOffset > 0) this.viewOffset = Math.min(scrollback.length, this.viewOffset + pushed);
    this.scrollBadge.classList.toggle("hidden", this.viewOffset === 0);

    const showCursor = emu.cursorVisible && this.viewOffset === 0;
    for (let i = 0; i < emu.rows; i++) {
      const idx = scrollback.length - this.viewOffset + i;
      const line = idx < scrollback.length ? scrollback[idx] : emu.lines[idx - scrollback.length];
      const cursor = showCursor && i === emu.cursorY ? emu.cursorX : -1;
      const slot = this.slots[i];
      if (!line || (slot.line === line && slot.version === line.version && slot.cursor === cursor)) continue;
      this.renderRow(slot.el, line, cursor);
      slot.line = line;
      slot.version = line.version;
      slot.cursor = cursor;
    }
  }

  renderRow(el, line, cursorX) {
    const frag = document.createDocumentFragment();
    const { chars, pens } = line;
    let runStart = 0;
    const flush = (end) => {
      if (end <= runStart) return;
      const text = chars.slice(runStart, end).join("");
      const pen = pens[runStart];
      frag.append(penNeedsSpan(pen) ? styledSpan(pen, text) : document.createTextNode(text));
    };
    for (let x = 0; x < chars.length; x++) {
      if (x === cursorX) {
        flush(x);
        const span = styledSpan(pens[x], chars[x] || " ");
        span.classList.add(this.focused ? "term-cursor" : "term-cursor-hollow");
        frag.append(span);
        runStart = x + 1;
      } else if (pens[x] !== pens[runStart]) {
        flush(x);
        runStart = x;
      }
    }
    flush(chars.length);
    el.replaceChildren(frag);
  }

  destroy() {
    this.resizeObserver.disconnect();
    clearTimeout(this.fitTimer);
    this.root.remove();
  }
}

/** Shell tab controller: owns one remote PTY per E2EE session. */
export class ShellPanel {
  constructor({ container, session, toast, agent = null }) {
    this.agent = agent;
    this.session = session;
    this.toast = toast;
    this.shellId = null;
    this.visible = false;
    this.wantShell = false;

    this.status = h("span", { class: "muted" }, "Not started");
    this.newShellBtn = h("button", { class: "btn btn-sm btn-primary hidden", type: "button", onclick: () => this.openShell(true) }, "New shell");
    const pasteBtn = h("button", { class: "btn btn-sm", type: "button", title: "Paste from clipboard (Ctrl+Shift+V)", onclick: () => this.pasteFromClipboard() }, "Paste");
    const copyBtn = h("button", { class: "btn btn-sm", type: "button", title: "Copy selection (Ctrl+Shift+C)", onclick: () => this.view.copySelection() }, "Copy");
    const toolbar = h("div", { class: "toolbar" }, h("span", { class: "toolbar-title" }, agent?.tool || "Shell"), this.status, h("span", { class: "spacer" }), copyBtn, pasteBtn, this.newShellBtn);
    const host = h("div", { class: "term-host" });
    const mobileKeys = h(
      "div",
      { class: "shell-dock", role: "toolbar", "aria-label": "Terminal quick keys" },
      ...[
        ["⌨", () => this.view.focus()],
        ["Esc", () => this.sendData("\x1b")],
        ["Tab", () => this.sendData("\t")],
        ["Ctrl+C", () => this.sendData("\x03")],
        ["Ctrl+D", () => this.sendData("\x04")],
        ["Ctrl+Z", () => this.sendData("\x1a")],
        ["Ctrl+L", () => this.sendData("\x0c")],
        ["↑", () => this.sendData(this.view.emu.appCursorKeys ? "\x1bOA" : "\x1b[A")],
        ["↓", () => this.sendData(this.view.emu.appCursorKeys ? "\x1bOB" : "\x1b[B")],
        ["←", () => this.sendData(this.view.emu.appCursorKeys ? "\x1bOD" : "\x1b[D")],
        ["→", () => this.sendData(this.view.emu.appCursorKeys ? "\x1bOC" : "\x1b[C")],
        ["|", () => this.sendData("|")],
        ["/", () => this.sendData("/")],
        ["~", () => this.sendData("~")],
        ["↵", () => this.sendData("\r")],
      ].map(([label, handler]) =>
        h("button", { class: "dock-pill", type: "button", onclick: () => { handler(); this.view.focus(); } }, label),
      ),
    );
    this.root = h("div", { class: "panel shell-panel" }, toolbar, host, mobileKeys);
    container.append(this.root);

    this.view = new TerminalView(host, {
      onData: (data) => this.sendData(data),
      onResize: (cols, rows) => this.sendResize(cols, rows),
    });
  }

  show() {
    this.visible = true;
    requestAnimationFrame(() => {
      this.view.fit();
      if (!this.agent && !this.shellId && this.session.ready && (this.wantShell || !this.started)) this.openShell(false);
      this.view.focus();
    });
  }

  hide() {
    this.visible = false;
  }

  onSessionReady() {
    if (this.agent) return;
    if (this.wantShell || (this.visible && !this.started)) {
      if (this.started) this.view.writeText("\r\n\x1b[2m[reconnected — starting a new shell]\x1b[0m\r\n");
      this.openShell(false);
    }
  }

  onSessionLost() {
    if (this.shellId) {
      this.view.writeText("\r\n\x1b[2m[connection lost]\x1b[0m\r\n");
      this.shellId = null;
      this.wantShell = true;
      this.setStatus("Disconnected");
    }
  }

  openShell(userRequested) {
    if (!this.session.ready) return;
    if (userRequested) this.view.writeText("\x1b[0m\r\n");
    this.view.fit();
    const { cols, rows } = this.view.size;
    this.shellId = `sh-${crypto.randomUUID()}`;
    this.started = true;
    this.wantShell = true;
    const kind = this.background ? Kind.JOB_START : this.agent ? Kind.AGENT_OPEN : Kind.SHELL_OPEN;
    this.session.send(Channel.Shell, kind, { shell_id: this.shellId, cols, rows, ...this.agent });
    this.newShellBtn.classList.add("hidden");
    this.setStatus(`${cols}×${rows}`);
    this.view.focus();
  }

  setStatus(text) {
    this.status.textContent = text;
  }

  sendData(data) {
    if (!this.shellId) return;
    this.session.send(Channel.Shell, this.background ? Kind.JOB_INPUT : Kind.SHELL_DATA, { shell_id: this.shellId }, textEncoder.encode(data));
  }

  sendResize(cols, rows) {
    if (!this.shellId || this.background) return;
    this.session.send(Channel.Shell, Kind.SHELL_RESIZE, { shell_id: this.shellId, cols, rows });
    this.setStatus(`${cols}×${rows}`);
  }

  async pasteFromClipboard() {
    try {
      this.view.paste(await navigator.clipboard.readText());
    } catch {
      this.toast?.("Clipboard access was denied — press Ctrl+Shift+V inside the terminal instead.", "info");
    }
    this.view.focus();
  }

  handlePacket(packet) {
    const { kind, meta, payload } = packet;
    if (meta?.shell_id !== this.shellId) return;
    if (kind === Kind.SHELL_DATA) {
      this.view.write(payload);
    } else if (kind === Kind.SHELL_EXIT) {
      const code = meta.code == null ? "" : ` with code ${meta.code}`;
      this.view.writeText(`\r\n\x1b[0m\x1b[2m[process exited${code}]\x1b[0m\r\n`);
      this.shellId = null;
      this.wantShell = false;
      if (!this.agent) this.newShellBtn.classList.remove("hidden");
      this.setStatus("Exited");
    }
  }

  destroy() {
    if (!this.background && this.shellId && this.session.ready) this.session.send(Channel.Shell, Kind.SHELL_CLOSE, { shell_id: this.shellId });
    this.shellId = null;
    this.view.destroy();
    this.root.remove();
  }
}

// Display hint only. A CLI, prompt or repository can print arbitrary text.
// Never act on these matches or infer a successful result from them.
export function taskHint(screen) {
  const visible = screen.slice(-4096).replace(/\s+/g," ");
  if (/do you trust (?:the|this|these)|yes,? i trust|trust (?:this|the) (?:project|folder|directory|workspace)|is this a project you created/i.test(visible)) {
    return "Possible project trust prompt · Review in Agents";
  }
  if (/sign in to continue|authentication required|please (?:log|sign) in|connect a provider/i.test(visible)) {
    return "Possible sign-in prompt · Review in Agents";
  }
  return "Live · Open agents for approvals";
}

// Host state is authoritative. Retries are restricted to read-only requests.
// The reader consumes byte offsets, including across UTF-8 and ANSI boundaries.
export class JobFeed {
  constructor(session, tools, receive, report) {
    this.session = session;
    this.tools = tools;
    this.receive = receive;
    this.report = report;
    this.jobs = new Map();
    this.synced = false;
  }

  poll() {
    if (!this.session.ready || this.session.observer || this.session.bufferedAmount > 65536) return;
    this.session.send(Channel.Shell, Kind.JOB_LIST);
  }

  read(job) {
    if (job.position >= job.offset || job.pending > Date.now()) return;
    const offset = job.position;
    job.pending = Date.now() + 5000;
    this.session.send(Channel.Shell, Kind.JOB_READ, {shell_id:job.shell_id, offset});
  }

  status(meta) {
    if (meta.error) this.report(meta.error);
    if (!Array.isArray(meta.jobs)) return;
    this.synced = true;
    const retained = new Set();
    const rows = meta.jobs.slice(-24).reverse();
    rows.sort((a,b)=>Number(b.state==="running")-Number(a.state==="running"));
    for (const row of rows) {
      if (!this.tools.includes(row.tool) || typeof row.shell_id !== "string" ||
          !Number.isSafeInteger(row.offset) || row.offset < 0) continue;
      const id = row.shell_id;
      retained.add(id);
      let job = this.jobs.get(id);
      const changed = !job || job.state !== row.state || job.code !== row.code;
      if (!job) {
        job = {shell_id:id, tool:row.tool, started_at:row.started_at, position:0, pending:0};
        this.jobs.set(id, job);
      }
      job.offset = Math.max(row.offset, job.position);
      job.state = row.state;
      job.code = row.code;
      if (changed) this.receive(job);
      this.read(job);
    }
    for (const [id, job] of this.jobs) if (!retained.has(id)) {
      this.jobs.delete(id);
      this.receive({...job,state:"expired"});
    }
  }

  output({meta, payload}) {
    const job = this.jobs.get(meta.shell_id);
    if (!job || ![meta.offset,meta.end,meta.next].every(Number.isSafeInteger) ||
        meta.offset < job.position || meta.next !== meta.offset + payload.length || meta.end < meta.next) return;
    job.pending = 0;
    if (meta.offset > job.position) job.truncated = true;
    job.position = meta.next;
    job.offset = Math.max(job.offset, meta.end);
    if (payload.length) {
      this.receive(job, payload);
      this.read(job);
    }
  }
}

// One interactive PTY per selected CLI. No automatic launches or retries.
export class AgentWorkspace {
  constructor(ctx, tools) {
    this.ctx = ctx;
    this.sessions = new Map();
    this.tools = tools;
    this.pending = new Map();
    this.picker = h("select", {class:"input", "aria-label":"Coding agent"},
      tools.map(tool => h("option", {value:tool}, labels[tool])));
    this.start = h("button", {class:"btn btn-sm btn-primary", onclick:()=>this.launch(false)}, "Start new");
    this.resume = h("button", {class:"btn btn-sm", onclick:()=>this.launch(true)}, "Resume latest");
    this.picker.onchange = () => this.update();
    this.switcher = h("div", {class:"agent-switcher", role:"group", "aria-label":"Open agents"});
    this.stage = h("div", {class:"panel-host"});
    this.empty = h("div", {class:"agent-empty"},
      h("strong", {}, "Choose a coding agent"),
      h("p", {}, "Start a conversation or resume the CLI’s latest saved session on this host."),
      h("p", {class:"muted"}, "Tools run as the host account. Disconnecting closes their terminals."));
    this.root = h("div", {class:"panel agent-workspace"},
      h("div", {class:"toolbar"}, this.picker, this.start, this.resume), this.switcher, this.empty, this.stage);
    ctx.container.append(this.root);
    this.update();
  }

  get syncing() { return !!this.feed && !this.feed.synced; }

  update() {
    const occupied = this.sessions.has(this.picker.value);
    this.start.disabled = this.resume.disabled = this.syncing || occupied || !this.ctx.session.ready;
    this.empty.hidden = this.sessions.size > 0;
    this.stage.classList.toggle("hidden", !this.sessions.size);
    this.switcher.replaceChildren(...Array.from(this.sessions, ([tool, panel]) =>
      h("button", {class:"btn btn-sm", "aria-pressed":String(tool === this.active),
        onclick:()=>this.select(tool)}, tool, panel.shellId ? "" : " · Exited")));
  }

  watchTasks() {
    if (this.feed) return;
    this.feed = new JobFeed(this.ctx.session, this.tools,
      (job,bytes)=>this.receiveJob(job,bytes), message=>this.ctx.toast(message));
    this.update();
    this.timer = setInterval(()=>this.feed.poll(), 1500);
    this.feed.poll();
  }

  receiveJob(job, bytes) {
    const {tool, shell_id:id, state} = job;
    const live = state === "running";
    this.pending.delete(id);
    // An authoritative running job wins over a rejected or expired local start.
    const previous = this.sessions.get(tool);
    if (live && previous?.background && previous.shellId !== id &&
        (!previous.shellId || this.pending.has(previous.jobId))) {
      this.pending.delete(previous.jobId);
      previous.destroy();
      this.sessions.delete(tool);
      if (previous.jobId !== id) {
        const old = this.feed.jobs.get(previous.jobId);
        this.ctx.onTaskOutput?.(tool, old ? previous.status.textContent : "Start rejected", old?.text,
          {...(old ?? {shell_id:previous.jobId,state:"expired"}),closed:true});
      }
    }
    if (live && !this.sessions.has(tool)) this.launch(false, null, job);
    const current = this.sessions.get(tool);
    const panel = current?.jobId === id ? current : null;
    // Replay must never send terminal query responses back to a running CLI.
    if (bytes) {
      if (!job.emu) {
        // Capture at the VT transition itself. A final frame and the escape
        // sequence that clears it may arrive together or in separate reads.
        job.emu = new TerminalEmulator(100, 32, {onAltExit:lines=>{
          const frame = lines.map(row=>row.chars.join("").trimEnd()).join("\n").trimEnd();
          if (frame.trim()) job.lastFrame = frame;
        }});
        job.decoder = new TextDecoder();
        this.ctx.onActivity?.(labels[tool]+" · terminal output received");
      }
      job.emu.write(job.decoder.decode(bytes,{stream:true}));
      panel?.view.write(bytes);
      const emu = job.emu;
      const rows = emu.altScreen ? emu.lines : emu.scrollback.slice(-160).concat(emu.lines);
      const text = rows.map(row=>row.chars.join("").trimEnd()).join("\n").trimEnd();
      const result = !emu.altScreen && job.lastFrame
        ? [job.lastFrame,text].filter(Boolean).join("\n\n") : text;
      if (result.trim()) job.text = result;
    } else {
      this.ctx.onActivity?.(labels[tool]+" · "+state);
    }
    const status = (live ? "Running · "+taskHint((job.text||"").split("\n").slice(-32).join("\n")) :
      state + (job.code == null ? "" : " · exit "+job.code)) +
      (job.truncated ? " · earlier output trimmed" : "");
    if (panel) {
      panel.setStatus(status);
      if (!live && panel.shellId) {
        panel.shellId = null;
        panel.closeButton.textContent = "Close session";
        for (const el of panel.root.querySelectorAll(".agent-compose input, [type=submit]")) el.disabled = true;
        this.update();
      }
    }
    this.ctx.onTaskOutput?.(tool, status, job.text, job);
    if (!live && job.position >= job.offset) {
      delete job.emu;
      delete job.decoder;
    }
  }

  launch(resume, prompt, restored) {
    const tool = restored?.tool ?? this.picker.value;
    if (!tool || this.syncing || !this.ctx.session.ready || this.sessions.has(tool)) return;
    const panel = new ShellPanel({...this.ctx, container:this.stage, agent:{tool, resume, prompt}});
    panel.background = !!(restored || (prompt && this.feed));
    if (panel.background) panel.view.emu.onResponse = () => {};
    if (prompt) {
      this.ctx.onActivity?.(labels[tool]+" · starting task");
      if (!panel.background) this.ctx.onTaskOutput?.(tool, "Starting…", "");
      panel.taskStarting = true;
    }
    const input = h("input", {class:"input", "aria-label":"Message " + tool,
      placeholder:"Message " + tool, autocomplete:"off", maxlength:4096});
    const send = h("button", {class:"btn btn-primary btn-sm", type:"submit"}, "Send");
    const close = panel.closeButton = h("button", {class:"btn btn-sm", type:"button", onclick:()=>this.close(tool)},
      panel.background ? "Stop task" : "Close session");
    panel.root.append(h("form", {class:"toolbar agent-compose", onsubmit:event=>{
      event.preventDefault();
      if (!panel.shellId || !input.value.trim()) return;
      if (/[\x00-\x1f\x7f]/.test(input.value)) return this.ctx.toast("Use a single line of plain text.");
      panel.sendData(input.value + "\r");
      input.value = "";
      input.focus();
    }}, input, send, close));
    this.sessions.set(tool, panel);
    if (restored) {
      panel.jobId = panel.shellId = restored.shell_id;
      panel.started = true;
      if (!this.active) this.active = tool;
      panel.root.classList.toggle("hidden", this.active !== tool);
      if (this.active === tool) this.picker.value = tool;
    } else {
      this.select(tool);
      panel.openShell(false);
      if (panel.background) {
        panel.jobId = panel.shellId;
        this.pending.set(panel.jobId, Date.now());
        panel.setStatus("Waiting for host…");
        this.ctx.onTaskOutput?.(tool, "Starting…", "", {shell_id:panel.jobId,tool,state:"starting"});
      }
    }
    this.update();
  }

  select(tool) {
    this.active = tool;
    this.picker.value = tool;
    for (const [name, panel] of this.sessions) {
      panel.root.classList.toggle("hidden", tool !== name);
      if (name === tool) panel.show();
      else panel.hide();
    }
    this.update();
  }

  close(tool) {
    const current = this.sessions.get(tool);
    if (current?.background && current.shellId) {
      this.ctx.session.send(Channel.Shell, Kind.JOB_STOP, {shell_id:current.shellId});
      current.setStatus("Stopping…");
      return;
    }
    if (!current?.background && current?.agent?.prompt) {
      this.ctx.onActivity?.(labels[tool]+" · session closed");
      this.ctx.onTaskOutput?.(tool, "Session closed");
    }
    if (current?.background) {
      const job=this.feed?.jobs.get(current.jobId);
      if (job) this.ctx.onTaskOutput?.(tool, current.status.textContent, job.text, {...job,closed:true});
    }
    current?.destroy();
    this.sessions.delete(tool);
    this.ctx.onSlotsChanged?.();
    if (this.sessions.size) this.select(this.sessions.keys().next().value);
    else { this.active = null; this.update(); }
  }

  handlePacket(packet) {
    if (packet.kind === Kind.JOB_STATUS && this.feed) {
      const syncing = this.syncing;
      this.feed.status(packet.meta);
      if (syncing && !this.syncing) {
        this.update();
        this.ctx.onSlotsChanged?.();
        this.onTasksReady?.();
        this.onTasksReady = null;
      }
      for (const [id, time] of this.pending) {
        if (!packet.meta.error && Date.now()-time < 10000) continue;
        this.pending.delete(id);
        const panel = Array.from(this.sessions.values()).find(p=>p.jobId===id);
        if (panel) this.receiveJob({shell_id:id, tool:panel.agent.tool, state:"start unconfirmed"}, null);
      }
      return;
    }
    if (packet.kind === Kind.JOB_OUTPUT) return this.feed?.output(packet);
    for (const panel of this.sessions.values()) {
      if (panel.background || !panel.shellId || panel.shellId !== packet.meta?.shell_id) continue;
      if (panel.agent?.prompt) {
        if (packet.kind === Kind.SHELL_EXIT) this.ctx.onActivity?.(labels[panel.agent.tool]+" · process exited" +
          (packet.meta.code == null ? " · check terminal" : " · code " + packet.meta.code));
        else if (packet.kind === Kind.SHELL_DATA && panel.taskStarting) {
          panel.taskStarting = false;
          this.ctx.onActivity?.(labels[panel.agent.tool]+" · terminal output received · open Agents for approvals");
        }
      }
      panel.handlePacket(packet);
      if (panel.agent?.prompt && [Kind.SHELL_DATA, Kind.SHELL_EXIT].includes(packet.kind)) {
        // Mirror the parsed terminal, never raw ANSI or another tool's output.
        const emu = panel.view.emu;
        const rows = emu.altScreen ? emu.lines : emu.scrollback.slice(-160).concat(emu.lines);
        const output = rows.map(row=>row.chars.join("").trimEnd()).join("\n").trimEnd();
        const status = panel.shellId ? taskHint(output.split("\n").slice(-emu.lines.length).join("\n")) :
          "Process exited · " + (packet.meta.code ?? "unknown status");
        this.ctx.onTaskOutput?.(panel.agent.tool, status, output || undefined);
      }
      if (!panel.shellId) {
        for (const el of panel.root.querySelectorAll(".agent-compose input, [type=submit]")) el.disabled = true;
        this.update();
      }
    }
  }

  show() { this.sessions.get(this.active)?.show(); }
  hide() { this.sessions.get(this.active)?.hide(); }
  onSessionReady() { this.update(); }
  onSessionLost() { this.destroy(); }
  destroy() {
    clearInterval(this.timer);
    this.feed = null;
    this.pending.clear();
    for (const panel of this.sessions.values()) panel.destroy();
    this.sessions.clear();
    this.root.remove();
  }
}
