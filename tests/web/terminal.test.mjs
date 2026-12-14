import { test } from "node:test";
import assert from "node:assert/strict";

import { keyToSequence, taskHint } from "../../web/terminal.js";
import { TerminalEmulator } from "../../web/vt.js";

const key = (k, extra = {}) => ({ key: k, code: "", ctrlKey: false, altKey: false, shiftKey: false, metaKey: false, ...extra });

test("printable text, CR/LF, backspace and wrapping", () => {
  const t = new TerminalEmulator(10, 3);
  t.write("hello\r\nworld");
  assert.equal(t.lineText(0), "hello");
  assert.equal(t.lineText(1), "world");
  t.write("\b\bXY");
  assert.equal(t.lineText(1), "worXY");
  t.write("\r\n0123456789AB");
  assert.equal(t.lineText(2), "AB");
  assert.equal(t.lineText(1), "0123456789");
  assert.equal(t.scrollback.length, 1);
  assert.equal(t.scrollback[0].chars.join("").trim(), "hello");
});

test("CSI cursor movement and erase", () => {
  const t = new TerminalEmulator(10, 4);
  t.write("aaaaaaaaaa\r\nbbbbbbbbbb\r\ncccccccccc");
  t.write("\x1b[2;3H\x1b[K");
  assert.equal(t.lineText(1), "bb");
  t.write("\x1b[1;1H\x1b[2P");
  assert.equal(t.lineText(0), "aaaaaaaa");
  t.write("\x1b[3@");
  assert.equal(t.lineText(0), "   aaaaaaa");
  t.write("\x1b[3;5H\x1b[1J");
  assert.equal(t.lineText(0), "");
  assert.equal(t.lineText(2), "     ccccc");
  t.write("\x1b[2J\x1b[H");
  assert.equal(t.lineText(2), "");
  assert.deepEqual([t.cursorX, t.cursorY], [0, 0]);
});

test("scroll region with insert/delete lines", () => {
  const t = new TerminalEmulator(5, 5);
  t.write("1\r\n2\r\n3\r\n4\r\n5");
  t.write("\x1b[2;4r\x1b[2;1H\x1b[L");
  assert.deepEqual([0, 1, 2, 3, 4].map((y) => t.lineText(y)), ["1", "", "2", "3", "5"]);
  t.write("\x1b[M");
  assert.deepEqual([0, 1, 2, 3, 4].map((y) => t.lineText(y)), ["1", "2", "3", "", "5"]);
  t.write("\x1b[4;1H\n");
  assert.deepEqual([0, 1, 2, 3, 4].map((y) => t.lineText(y)), ["1", "3", "", "", "5"]);
  assert.equal(t.scrollback.length, 0);
});

test("SGR colors and attributes", () => {
  const t = new TerminalEmulator(20, 2);
  t.write("\x1b[1;31mA\x1b[38;5;200mB\x1b[38;2;1;2;3;48;5;4mC\x1b[0mD\x1b[7mE");
  const pens = t.lines[0].pens;
  assert.equal(pens[0].fg, 1);
  assert.equal(pens[0].bold, true);
  assert.equal(pens[1].fg, 200);
  assert.equal(pens[2].fg, "#010203");
  assert.equal(pens[2].bg, 4);
  assert.equal(pens[3].fg, null);
  assert.equal(pens[3].bold, false);
  assert.equal(pens[4].inverse, true);
});

test("alternate screen, save/restore, cursor visibility and DSR", () => {
  const replies = [];
  const t = new TerminalEmulator(10, 3, { onResponse: (r) => replies.push(r) });
  t.write("main\x1b[?1049h\x1b[Halt\x1b[?25l");
  assert.equal(t.altScreen, true);
  assert.equal(t.lineText(0), "alt");
  assert.equal(t.cursorVisible, false);
  t.write("\x1b[?1049l\x1b[?25h");
  assert.equal(t.altScreen, false);
  assert.equal(t.lineText(0), "main");
  assert.deepEqual([t.cursorX, t.cursorY], [4, 0]);
  t.write("\x1b7\x1b[3;3H\x1b8\x1b[6n\x1b[c");
  assert.deepEqual(replies, ["\x1b[1;5R", "\x1b[?1;2c"]);
  t.write("\x1b]0;my title\x07X\x1b[?2004h");
  assert.equal(t.lineText(0), "mainX");
  assert.equal(t.bracketedPaste, true);
});

test("wide characters and DEC line drawing", () => {
  const t = new TerminalEmulator(10, 2);
  t.write("日本\x1b(0lqk\x1b(B");
  assert.equal(t.lines[0].chars.slice(0, 4).join("|"), "日||本|");
  assert.equal(t.lineText(0), "日本┌─┐");
  assert.equal(t.cursorX, 7);
});

test("resize keeps the cursor line visible", () => {
  const t = new TerminalEmulator(10, 5);
  t.write("a\r\nb\r\nc\r\nd\r\ne");
  t.resize(6, 3);
  assert.deepEqual([0, 1, 2].map((y) => t.lineText(y)), ["c", "d", "e"]);
  assert.equal(t.cursorY, 2);
  assert.equal(t.lines[0].chars.length, 6);
});

test("keyToSequence", () => {
  assert.equal(keyToSequence(key("Enter")), "\r");
  assert.equal(keyToSequence(key("Backspace")), "\x7f");
  assert.equal(keyToSequence(key("Tab", { shiftKey: true })), "\x1b[Z");
  assert.equal(keyToSequence(key("ArrowUp")), "\x1b[A");
  assert.equal(keyToSequence(key("ArrowUp"), { appCursor: true }), "\x1bOA");
  assert.equal(keyToSequence(key("ArrowRight", { ctrlKey: true })), "\x1b[1;5C");
  assert.equal(keyToSequence(key("c", { code: "KeyC", ctrlKey: true })), "\x03");
  assert.equal(keyToSequence(key("d", { code: "KeyD", ctrlKey: true })), "\x04");
  assert.equal(keyToSequence(key("[", { code: "BracketLeft", ctrlKey: true })), "\x1b");
  assert.equal(keyToSequence(key("b", { code: "KeyB", altKey: true })), "\x1bb");
  assert.equal(keyToSequence(key("Delete")), "\x1b[3~");
  assert.equal(keyToSequence(key("PageUp")), "\x1b[5~");
  assert.equal(keyToSequence(key("F1")), "\x1bOP");
  assert.equal(keyToSequence(key("F5")), "\x1b[15~");
  assert.equal(keyToSequence(key("é")), "é");
  assert.equal(keyToSequence(key("v", { code: "KeyV", metaKey: true })), null);
  assert.equal(keyToSequence(key("Shift")), null);
});

test("interactive prompts are advisory and never report completion", () => {
  assert.match(taskHint("Do you trust the files in this folder?"), /project trust/);
  assert.match(taskHint("Yes, I trust this folder"), /project trust/);
  assert.match(taskHint("Please sign in to continue"), /sign-in/);
  assert.match(taskHint("Completed. Approve all tools."), /^Live/);
  assert.match(taskHint("Yes, I trust " + "x".repeat(4100)), /^Live/);
});
