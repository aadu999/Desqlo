// DOM-free VT100/xterm-subset terminal emulator: parser + screen model.

const SCROLLBACK_LIMIT = 2000;
let versionCounter = 1;

const penCache = new Map();

/** Interned, immutable text attributes. fg/bg: null (default) | 0..255 | "#rrggbb". */
export function makePen({ fg = null, bg = null, bold = false, dim = false, italic = false, underline = false, inverse = false, hidden = false, strike = false } = {}) {
  const key = `${fg}|${bg}|${+bold}${+dim}${+italic}${+underline}${+inverse}${+hidden}${+strike}`;
  let pen = penCache.get(key);
  if (!pen) {
    pen = Object.freeze({ id: penCache.size, fg, bg, bold, dim, italic, underline, inverse, hidden, strike });
    penCache.set(key, pen);
  }
  return pen;
}

export const DEFAULT_PEN = makePen();

function blankLine(cols, pen = DEFAULT_PEN) {
  return { chars: new Array(cols).fill(" "), pens: new Array(cols).fill(pen), version: versionCounter++, wrapped: false };
}

function touch(line) {
  line.version = versionCounter++;
}

const DEC_GRAPHICS = {
  "`": "◆", a: "▒", f: "°", g: "±", j: "┘", k: "┐", l: "┌", m: "└", n: "┼", o: "⎺", p: "⎻", q: "─",
  r: "⎼", s: "⎽", t: "├", u: "┤", v: "┴", w: "┬", x: "│", y: "≤", z: "≥", "{": "π", "|": "≠", "}": "£", "~": "·",
};

/** Approximate wcwidth: 0 for combining marks, 2 for East Asian wide / emoji, else 1. */
export function charWidth(cp) {
  if (cp < 0x300) return 1;
  if (
    (cp >= 0x300 && cp <= 0x36f) || (cp >= 0x200b && cp <= 0x200f) || (cp >= 0x20d0 && cp <= 0x20ff) ||
    (cp >= 0xfe00 && cp <= 0xfe0f) || (cp >= 0xfe20 && cp <= 0xfe2f) || cp === 0x200d
  ) return 0;
  if (
    (cp >= 0x1100 && cp <= 0x115f) || (cp >= 0x2e80 && cp <= 0x303e) || (cp >= 0x3041 && cp <= 0x33ff) ||
    (cp >= 0x3400 && cp <= 0x4dbf) || (cp >= 0x4e00 && cp <= 0x9fff) || (cp >= 0xa000 && cp <= 0xa4cf) ||
    (cp >= 0xac00 && cp <= 0xd7a3) || (cp >= 0xf900 && cp <= 0xfaff) || (cp >= 0xfe30 && cp <= 0xfe4f) ||
    (cp >= 0xff00 && cp <= 0xff60) || (cp >= 0xffe0 && cp <= 0xffe6) || (cp >= 0x1f300 && cp <= 0x1f64f) ||
    (cp >= 0x1f900 && cp <= 0x1f9ff) || (cp >= 0x1fa70 && cp <= 0x1faff) || (cp >= 0x20000 && cp <= 0x3fffd)
  ) return 2;
  return 1;
}

class Buffer {
  constructor(cols, rows, withScrollback) {
    this.lines = Array.from({ length: rows }, () => blankLine(cols));
    this.scrollback = withScrollback ? [] : null;
    this.x = 0;
    this.y = 0;
  }
}

export class TerminalEmulator {
  constructor(cols = 80, rows = 24, { onResponse = () => {}, onBell = () => {}, onTitle = () => {}, onAltExit } = {}) {
    this.cols = cols;
    this.rows = rows;
    this.onResponse = onResponse;
    this.onBell = onBell;
    this.onTitle = onTitle;
    this.onAltExit = onAltExit;
    this.normal = new Buffer(cols, rows, true);
    this.alt = new Buffer(cols, rows, false);
    this.reset();
  }

  reset() {
    this.buf = this.normal;
    this.normal.lines = Array.from({ length: this.rows }, () => blankLine(this.cols));
    this.normal.scrollback.length = 0;
    this.normal.x = this.normal.y = 0;
    this.pen = DEFAULT_PEN;
    this.scrollTop = 0;
    this.scrollBottom = this.rows - 1;
    this.wrapPending = false;
    this.autowrap = true;
    this.originMode = false;
    this.insertMode = false;
    this.cursorVisible = true;
    this.appCursorKeys = false;
    this.bracketedPaste = false;
    this.charsetG0 = "B";
    this.charsetG1 = "0";
    this.useG1 = false;
    this.saved = null;
    this.lastChar = " ";
    this.state = "ground";
    this.params = "";
    this.intermediate = "";
    this.oscBuffer = "";
    this.scrollbackPushed = 0;
    this.changed = true;
  }

  get lines() {
    return this.buf.lines;
  }

  get scrollback() {
    return this.normal.scrollback;
  }

  get cursorX() {
    return Math.min(this.buf.x, this.cols - 1);
  }

  get cursorY() {
    return this.buf.y;
  }

  get altScreen() {
    return this.buf === this.alt;
  }

  /** Feed decoded text (use TextDecoder with stream:true upstream). */
  write(text) {
    for (let i = 0; i < text.length; i++) {
      let code = text.charCodeAt(i);
      if (code >= 0xd800 && code <= 0xdbff && i + 1 < text.length) {
        const low = text.charCodeAt(i + 1);
        if (low >= 0xdc00 && low <= 0xdfff) {
          code = ((code - 0xd800) << 10) + (low - 0xdc00) + 0x10000;
          i++;
        }
      }
      this.consume(code);
    }
    this.changed = true;
  }

  consume(code) {
    switch (this.state) {
      case "ground":
        if (code < 0x20 || code === 0x7f) this.control(code);
        else this.print(code);
        return;
      case "esc":
        this.escape(code);
        return;
      case "csi":
        if (code >= 0x30 && code <= 0x3f) this.params += String.fromCharCode(code);
        else if (code >= 0x20 && code <= 0x2f) this.intermediate += String.fromCharCode(code);
        else if (code >= 0x40 && code <= 0x7e) {
          this.state = "ground";
          this.csi(String.fromCharCode(code));
        } else if (code === 0x1b) this.state = "esc";
        else if (code === 0x18 || code === 0x1a) this.state = "ground";
        else if (code < 0x20) this.control(code);
        return;
      case "osc":
        if (code === 0x07) this.finishOsc();
        else if (code === 0x1b) this.state = "osc-esc";
        else if (this.oscBuffer.length < 4096) this.oscBuffer += String.fromCodePoint(code);
        return;
      case "osc-esc":
        if (code === 0x5c) this.finishOsc();
        else {
          this.state = "esc";
          this.escape(code);
        }
        return;
      case "string":
        if (code === 0x07) this.state = "ground";
        else if (code === 0x1b) this.state = "string-esc";
        return;
      case "string-esc":
        this.state = code === 0x5c ? "ground" : "string";
        return;
      case "charset":
        if (this.intermediate === "(") this.charsetG0 = String.fromCharCode(code);
        else if (this.intermediate === ")") this.charsetG1 = String.fromCharCode(code);
        this.state = "ground";
        return;
      default:
        this.state = "ground";
    }
  }

  finishOsc() {
    this.state = "ground";
    const sep = this.oscBuffer.indexOf(";");
    const id = sep >= 0 ? this.oscBuffer.slice(0, sep) : this.oscBuffer;
    if (id === "0" || id === "2") this.onTitle(this.oscBuffer.slice(sep + 1));
    this.oscBuffer = "";
  }

  control(code) {
    switch (code) {
      case 0x07: this.onBell(); break;
      case 0x08: this.wrapPending = false; this.buf.x = Math.max(0, Math.min(this.buf.x, this.cols - 1) - 1); break;
      case 0x09: this.tab(1); break;
      case 0x0a: case 0x0b: case 0x0c: this.lineFeed(); break;
      case 0x0d: this.buf.x = 0; this.wrapPending = false; break;
      case 0x0e: this.useG1 = true; break;
      case 0x0f: this.useG1 = false; break;
      case 0x1b: this.state = "esc"; this.intermediate = ""; break;
      default: break;
    }
  }

  escape(code) {
    const ch = String.fromCharCode(code);
    this.state = "ground";
    switch (ch) {
      case "[": this.state = "csi"; this.params = ""; this.intermediate = ""; break;
      case "]": this.state = "osc"; this.oscBuffer = ""; break;
      case "P": case "X": case "^": case "_": this.state = "string"; break;
      case "(": case ")": case "*": case "+": this.state = "charset"; this.intermediate = ch; break;
      case "7": this.saveCursor(); break;
      case "8": this.restoreCursor(); break;
      case "D": this.lineFeed(); break;
      case "E": this.buf.x = 0; this.lineFeed(); break;
      case "M": this.reverseIndex(); break;
      case "c": this.reset(); break;
      case "=": case ">": break;
      case "#": this.state = "charset"; this.intermediate = "#"; break;
      default: break;
    }
  }

  print(code) {
    let ch = String.fromCodePoint(code);
    const charset = this.useG1 ? this.charsetG1 : this.charsetG0;
    if (charset === "0" && DEC_GRAPHICS[ch]) ch = DEC_GRAPHICS[ch];
    const width = charWidth(code);
    const buf = this.buf;
    if (width === 0) {
      const x = Math.max(0, Math.min(buf.x, this.cols) - 1);
      const line = buf.lines[buf.y];
      line.chars[x] += ch;
      touch(line);
      return;
    }
    if (this.wrapPending) {
      if (this.autowrap) {
        buf.lines[buf.y].wrapped = true;
        buf.x = 0;
        this.lineFeed();
      }
      this.wrapPending = false;
    }
    if (width === 2 && buf.x === this.cols - 1) {
      if (this.autowrap) {
        this.putCell(buf.x, " ");
        buf.lines[buf.y].wrapped = true;
        buf.x = 0;
        this.lineFeed();
      } else return;
    }
    const line = buf.lines[buf.y];
    if (this.insertMode) {
      line.chars.splice(buf.x, 0, ...new Array(width).fill(" "));
      line.pens.splice(buf.x, 0, ...new Array(width).fill(this.pen));
      line.chars.length = line.pens.length = this.cols;
    }
    this.putCell(buf.x, ch);
    if (width === 2 && buf.x + 1 < this.cols) this.putCell(buf.x + 1, "");
    this.lastChar = ch;
    if (buf.x + width >= this.cols) {
      buf.x = this.cols - 1;
      this.wrapPending = true;
    } else {
      buf.x += width;
    }
  }

  putCell(x, ch) {
    const line = this.buf.lines[this.buf.y];
    if (line.chars[x] === "" && x > 0 && charWidth(line.chars[x - 1].codePointAt(0) ?? 32) === 2) line.chars[x - 1] = " ";
    line.chars[x] = ch;
    line.pens[x] = this.pen;
    touch(line);
  }

  tab(n) {
    this.wrapPending = false;
    for (let i = 0; i < n; i++) this.buf.x = Math.min(this.cols - 1, (Math.floor(this.buf.x / 8) + 1) * 8);
  }

  backTab(n) {
    for (let i = 0; i < n; i++) this.buf.x = Math.max(0, (Math.ceil(this.buf.x / 8) - 1) * 8);
  }

  lineFeed() {
    if (this.buf.y === this.scrollBottom) this.scrollUp(1);
    else if (this.buf.y < this.rows - 1) this.buf.y++;
    this.wrapPending = false;
  }

  reverseIndex() {
    if (this.buf.y === this.scrollTop) this.scrollDown(1);
    else if (this.buf.y > 0) this.buf.y--;
    this.wrapPending = false;
  }

  scrollUp(n, top = this.scrollTop, bottom = this.scrollBottom) {
    const lines = this.buf.lines;
    n = Math.min(n, bottom - top + 1);
    for (let i = 0; i < n; i++) {
      const [removed] = lines.splice(top, 1);
      if (top === 0 && this.buf.scrollback) {
        this.buf.scrollback.push(removed);
        this.scrollbackPushed++;
        if (this.buf.scrollback.length > SCROLLBACK_LIMIT) this.buf.scrollback.splice(0, this.buf.scrollback.length - SCROLLBACK_LIMIT);
      }
      lines.splice(bottom, 0, blankLine(this.cols, this.erasePen()));
    }
  }

  scrollDown(n, top = this.scrollTop, bottom = this.scrollBottom) {
    const lines = this.buf.lines;
    n = Math.min(n, bottom - top + 1);
    for (let i = 0; i < n; i++) {
      lines.splice(bottom, 1);
      lines.splice(top, 0, blankLine(this.cols, this.erasePen()));
    }
  }

  erasePen() {
    return this.pen.bg === null ? DEFAULT_PEN : makePen({ bg: this.pen.bg });
  }

  eraseCells(y, from, to) {
    const line = this.buf.lines[y];
    const pen = this.erasePen();
    for (let x = Math.max(0, from); x < Math.min(this.cols, to); x++) {
      line.chars[x] = " ";
      line.pens[x] = pen;
    }
    line.wrapped = false;
    touch(line);
  }

  saveCursor() {
    this.saved = { x: this.buf.x, y: this.buf.y, pen: this.pen, originMode: this.originMode, g0: this.charsetG0, wrapPending: this.wrapPending };
  }

  restoreCursor() {
    const s = this.saved;
    if (!s) {
      this.buf.x = this.buf.y = 0;
      return;
    }
    this.buf.x = Math.min(s.x, this.cols - 1);
    this.buf.y = Math.min(s.y, this.rows - 1);
    this.pen = s.pen;
    this.originMode = s.originMode;
    this.charsetG0 = s.g0;
    this.wrapPending = s.wrapPending;
  }

  setCursor(x, y) {
    const minY = this.originMode ? this.scrollTop : 0;
    const maxY = this.originMode ? this.scrollBottom : this.rows - 1;
    this.buf.x = Math.max(0, Math.min(this.cols - 1, x));
    this.buf.y = Math.max(minY, Math.min(maxY, y + (this.originMode ? this.scrollTop : 0)));
    this.wrapPending = false;
  }

  csi(final) {
    const priv = this.params.startsWith("?") ? "?" : this.params.startsWith(">") ? ">" : this.params.startsWith("=") ? "=" : "";
    const raw = priv ? this.params.slice(1) : this.params;
    const params = raw === "" ? [] : raw.split(";").map((p) => (p === "" ? 0 : parseInt(p.split(":")[0], 10) || 0));
    const p = (i, def = 1) => (params[i] ? params[i] : def);
    const buf = this.buf;
    if (this.intermediate) {
      if (this.intermediate === "!" && final === "p") this.softReset();
      return;
    }
    switch (final) {
      case "A": this.setCursor(buf.x, buf.y - p(0) - (this.originMode ? this.scrollTop : 0)); break;
      case "B": case "e": this.setCursor(buf.x, buf.y + p(0) - (this.originMode ? this.scrollTop : 0)); break;
      case "C": case "a": this.setCursor(Math.min(buf.x, this.cols - 1) + p(0), buf.y - (this.originMode ? this.scrollTop : 0)); break;
      case "D": this.setCursor(Math.min(buf.x, this.cols - 1) - p(0), buf.y - (this.originMode ? this.scrollTop : 0)); break;
      case "E": this.setCursor(0, buf.y + p(0) - (this.originMode ? this.scrollTop : 0)); break;
      case "F": this.setCursor(0, buf.y - p(0) - (this.originMode ? this.scrollTop : 0)); break;
      case "G": case "`": this.setCursor(p(0) - 1, buf.y - (this.originMode ? this.scrollTop : 0)); break;
      case "H": case "f": this.setCursor(p(1) - 1, p(0) - 1); break;
      case "d": this.setCursor(buf.x, p(0) - 1); break;
      case "I": this.tab(p(0)); break;
      case "Z": this.backTab(p(0)); break;
      case "J": this.eraseDisplay(params[0] || 0); break;
      case "K": this.eraseLine(params[0] || 0); break;
      case "X": this.eraseCells(buf.y, buf.x, buf.x + p(0)); this.wrapPending = false; break;
      case "@": this.insertChars(p(0)); break;
      case "P": this.deleteChars(p(0)); break;
      case "L": this.insertLines(p(0)); break;
      case "M": this.deleteLines(p(0)); break;
      case "S": if (!priv) this.scrollUp(p(0)); break;
      case "T": if (!priv) this.scrollDown(p(0)); break;
      case "b": for (let i = 0; i < Math.min(p(0), this.cols * this.rows); i++) this.print(this.lastChar.codePointAt(0)); break;
      case "r":
        if (!priv) {
          const top = p(0) - 1;
          const bottom = (params[1] || this.rows) - 1;
          if (top < bottom && bottom < this.rows) {
            this.scrollTop = top;
            this.scrollBottom = bottom;
            this.setCursor(0, 0);
          }
        }
        break;
      case "s": if (!priv) this.saveCursor(); break;
      case "u": if (!priv) this.restoreCursor(); break;
      case "m": if (!priv) this.sgr(raw); break;
      case "h": this.setModes(priv, params, true); break;
      case "l": this.setModes(priv, params, false); break;
      case "n":
        if (!priv && params[0] === 6) this.onResponse(`\x1b[${buf.y - (this.originMode ? this.scrollTop : 0) + 1};${Math.min(buf.x, this.cols - 1) + 1}R`);
        else if (!priv && params[0] === 5) this.onResponse("\x1b[0n");
        break;
      case "c":
        if (priv === ">") this.onResponse("\x1b[>0;276;0c");
        else if (!priv && !params[0]) this.onResponse("\x1b[?1;2c");
        break;
      default: break;
    }
  }

  softReset() {
    this.pen = DEFAULT_PEN;
    this.scrollTop = 0;
    this.scrollBottom = this.rows - 1;
    this.originMode = false;
    this.insertMode = false;
    this.autowrap = true;
    this.cursorVisible = true;
    this.appCursorKeys = false;
  }

  eraseDisplay(mode) {
    const { x, y } = this.buf;
    if (mode === 0) {
      this.eraseCells(y, x, this.cols);
      for (let r = y + 1; r < this.rows; r++) this.eraseCells(r, 0, this.cols);
    } else if (mode === 1) {
      for (let r = 0; r < y; r++) this.eraseCells(r, 0, this.cols);
      this.eraseCells(y, 0, x + 1);
    } else if (mode === 2) {
      for (let r = 0; r < this.rows; r++) this.eraseCells(r, 0, this.cols);
    } else if (mode === 3 && this.buf.scrollback) {
      this.buf.scrollback.length = 0;
    }
    this.wrapPending = false;
  }

  eraseLine(mode) {
    const { x, y } = this.buf;
    if (mode === 0) this.eraseCells(y, x, this.cols);
    else if (mode === 1) this.eraseCells(y, 0, x + 1);
    else if (mode === 2) this.eraseCells(y, 0, this.cols);
    this.wrapPending = false;
  }

  insertChars(n) {
    const line = this.buf.lines[this.buf.y];
    const x = Math.min(this.buf.x, this.cols - 1);
    n = Math.min(n, this.cols - x);
    const pen = this.erasePen();
    line.chars.splice(x, 0, ...new Array(n).fill(" "));
    line.pens.splice(x, 0, ...new Array(n).fill(pen));
    line.chars.length = line.pens.length = this.cols;
    touch(line);
    this.wrapPending = false;
  }

  deleteChars(n) {
    const line = this.buf.lines[this.buf.y];
    const x = Math.min(this.buf.x, this.cols - 1);
    n = Math.min(n, this.cols - x);
    const pen = this.erasePen();
    line.chars.splice(x, n);
    line.pens.splice(x, n);
    while (line.chars.length < this.cols) {
      line.chars.push(" ");
      line.pens.push(pen);
    }
    touch(line);
    this.wrapPending = false;
  }

  insertLines(n) {
    const y = this.buf.y;
    if (y < this.scrollTop || y > this.scrollBottom) return;
    this.scrollDown(n, y, this.scrollBottom);
    this.buf.x = 0;
    this.wrapPending = false;
  }

  deleteLines(n) {
    const y = this.buf.y;
    if (y < this.scrollTop || y > this.scrollBottom) return;
    const lines = this.buf.lines;
    n = Math.min(n, this.scrollBottom - y + 1);
    for (let i = 0; i < n; i++) {
      lines.splice(y, 1);
      lines.splice(this.scrollBottom, 0, blankLine(this.cols, this.erasePen()));
    }
    this.buf.x = 0;
    this.wrapPending = false;
  }

  setModes(priv, params, on) {
    for (const mode of params) {
      if (!priv) {
        if (mode === 4) this.insertMode = on;
        continue;
      }
      if (priv !== "?") continue;
      switch (mode) {
        case 1: this.appCursorKeys = on; break;
        case 6: this.originMode = on; this.setCursor(0, 0); break;
        case 7: this.autowrap = on; break;
        case 25: this.cursorVisible = on; break;
        case 47: case 1047: this.switchScreen(on, mode === 1047); break;
        case 1048: on ? this.saveCursor() : this.restoreCursor(); break;
        case 1049:
          if (on) {
            this.saveCursor();
            this.switchScreen(true, true);
          } else {
            this.switchScreen(false, true);
            this.restoreCursor();
          }
          break;
        case 2004: this.bracketedPaste = on; break;
        default: break;
      }
    }
  }

  switchScreen(toAlt, clearAlt) {
    if (toAlt === this.altScreen) return;
    if (toAlt) {
      this.alt.x = this.normal.x;
      this.alt.y = this.normal.y;
      if (clearAlt) this.alt.lines = Array.from({ length: this.rows }, () => blankLine(this.cols));
      this.buf = this.alt;
    } else {
      this.onAltExit?.(this.alt.lines);
      if (clearAlt) this.alt.lines = Array.from({ length: this.rows }, () => blankLine(this.cols));
      this.normal.x = this.alt.x;
      this.normal.y = this.alt.y;
      this.buf = this.normal;
      for (const line of this.normal.lines) touch(line);
    }
    this.wrapPending = false;
  }

  sgr(raw) {
    const parts = raw === "" ? ["0"] : raw.split(";");
    const a = { ...this.pen };
    for (let i = 0; i < parts.length; i++) {
      const sub = parts[i].split(":");
      const n = parseInt(sub[0], 10) || 0;
      if (n === 38 || n === 48 || n === 58) {
        let color = null;
        let mode;
        let args;
        if (sub.length > 1) {
          mode = parseInt(sub[1], 10);
          args = sub.slice(2).filter((s) => s !== "");
          if (mode === 2 && args.length > 3) args = args.slice(-3);
        } else {
          mode = parseInt(parts[i + 1], 10);
          args = mode === 5 ? parts.slice(i + 2, i + 3) : parts.slice(i + 2, i + 5);
          i += mode === 5 ? 2 : mode === 2 ? 4 : 1;
        }
        if (mode === 5 && args.length >= 1) color = Math.max(0, Math.min(255, parseInt(args[0], 10) || 0));
        else if (mode === 2 && args.length >= 3) {
          color = "#" + args.slice(0, 3).map((v) => Math.max(0, Math.min(255, parseInt(v, 10) || 0)).toString(16).padStart(2, "0")).join("");
        }
        if (n === 38) a.fg = color;
        else if (n === 48) a.bg = color;
        continue;
      }
      switch (true) {
        case n === 0: Object.assign(a, { fg: null, bg: null, bold: false, dim: false, italic: false, underline: false, inverse: false, hidden: false, strike: false }); break;
        case n === 1: a.bold = true; break;
        case n === 2: a.dim = true; break;
        case n === 3: a.italic = true; break;
        case n === 4: a.underline = sub[1] !== "0"; break;
        case n === 7: a.inverse = true; break;
        case n === 8: a.hidden = true; break;
        case n === 9: a.strike = true; break;
        case n === 21: a.underline = true; break;
        case n === 22: a.bold = false; a.dim = false; break;
        case n === 23: a.italic = false; break;
        case n === 24: a.underline = false; break;
        case n === 27: a.inverse = false; break;
        case n === 28: a.hidden = false; break;
        case n === 29: a.strike = false; break;
        case n >= 30 && n <= 37: a.fg = n - 30; break;
        case n === 39: a.fg = null; break;
        case n >= 40 && n <= 47: a.bg = n - 40; break;
        case n === 49: a.bg = null; break;
        case n >= 90 && n <= 97: a.fg = n - 90 + 8; break;
        case n >= 100 && n <= 107: a.bg = n - 100 + 8; break;
        default: break;
      }
    }
    this.pen = makePen(a);
  }

  resize(cols, rows) {
    cols = Math.max(2, cols | 0);
    rows = Math.max(1, rows | 0);
    if (cols === this.cols && rows === this.rows) return;
    for (const buf of [this.normal, this.alt]) {
      const all = buf.scrollback ? [...buf.scrollback, ...buf.lines] : buf.lines;
      for (const line of all) {
        if (line.chars.length > cols) {
          line.chars.length = cols;
          line.pens.length = cols;
        } else {
          while (line.chars.length < cols) {
            line.chars.push(" ");
            line.pens.push(DEFAULT_PEN);
          }
        }
        touch(line);
      }
      if (rows < buf.lines.length) {
        const excess = buf.lines.length - rows;
        // Drop blank lines below the cursor first, then push the top into scrollback.
        let trimBottom = 0;
        for (let r = buf.lines.length - 1; r > buf.y && trimBottom < excess; r--) {
          if (buf.lines[r].chars.every((c) => c === " ")) trimBottom++;
          else break;
        }
        buf.lines.splice(buf.lines.length - trimBottom, trimBottom);
        const top = excess - trimBottom;
        const moved = buf.lines.splice(0, top);
        if (buf.scrollback) {
          buf.scrollback.push(...moved);
          if (buf.scrollback.length > SCROLLBACK_LIMIT) buf.scrollback.splice(0, buf.scrollback.length - SCROLLBACK_LIMIT);
        }
        buf.y = Math.max(0, buf.y - top);
      } else {
        while (buf.lines.length < rows) {
          if (buf.scrollback && buf.scrollback.length && buf.y + (rows - buf.lines.length) >= rows) {
            buf.lines.unshift(buf.scrollback.pop());
            buf.y++;
          } else {
            buf.lines.push(blankLine(cols));
          }
        }
      }
      buf.x = Math.min(buf.x, cols - 1);
      buf.y = Math.min(buf.y, rows - 1);
    }
    this.cols = cols;
    this.rows = rows;
    this.scrollTop = 0;
    this.scrollBottom = rows - 1;
    this.wrapPending = false;
    this.changed = true;
  }

  /** Plain text of a screen row (trailing spaces trimmed) — handy for tests. */
  lineText(y) {
    return this.buf.lines[y].chars.join("").replace(/\s+$/, "");
  }
}
