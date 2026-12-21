// Desqlo wire protocol helpers (see docs/protocol.md).

export const Channel = Object.freeze({
  Screen: 1,
  Input: 2,
  Shell: 3,
  Files: 4,
  Control: 5,
  Semantic: 6,
  Action: 7,
  VisualCache: 8,
});

export const Kind = Object.freeze({
  // Screen
  TILE_UPDATE: 1,
  DISPLAY_LIST: 2,
  SELECT_DISPLAY: 3,
  REQUEST_KEYFRAME: 4,
  FRAME_ACK: 5,
  STREAM_STOP: 6,
  FRAME_END: 7,
  // Input
  MOUSE_MOVE: 1,
  MOUSE_BUTTON: 2,
  MOUSE_WHEEL: 3,
  KEY_EVENT: 4,
  CLIPBOARD_SET: 5,
  CLIPBOARD_TRANSFER: 6,
  // Shell
  SHELL_OPEN: 1,
  SHELL_DATA: 2,
  SHELL_RESIZE: 3,
  SHELL_CLOSE: 4,
  SHELL_EXIT: 5,
  AGENT_OPEN: 6,
  ENVIRONMENT: 7,
  JOB_START: 8,
  JOB_LIST: 9,
  JOB_READ: 10,
  JOB_INPUT: 11,
  JOB_STOP: 12,
  JOB_STATUS: 13,
  JOB_OUTPUT: 14,
  // Files
  FILE_LIST_DIR: 1,
  FILE_READ_CHUNK: 2,
  FILE_WRITE_CHUNK: 3,
  FILE_MKDIR: 4,
  FILE_DELETE: 5,
  FILE_RENAME: 6,
  FILE_RESPONSE: 7,
  FILE_ERROR: 8,
  // Control
  KEEPALIVE_PING: 1,
  KEEPALIVE_PONG: 2,
  HANDSHAKE_INIT: 3,
  HANDSHAKE_ACK: 4,
  SESSION_INFO: 5,
  DIRECT_BARRIER: 7,
  DIRECT_HEARTBEAT: 8,
  OPERATOR_PROOF: 9,
  AGENT_INVENTORY: 10,
  UDP_REQUEST: 200,
  UDP_OFFER: 201,
  UDP_ANSWER: 202,
  // Semantic (6)
  SEMANTIC_SNAPSHOT: 1,
  SEMANTIC_DELTA: 2,
  SEMANTIC_QUERY: 3,
  SEMANTIC_QUERY_RESULT: 4,
  SEMANTIC_SUBSCRIBE: 5,
  SEMANTIC_EVENT: 6,
  // Action (7)
  ACTION_REQUEST: 1,
  ACTION_RESULT: 2,
  LEASE_REQUEST: 3,
  LEASE_STATE: 4,
  HUMAN_TAKEOVER: 5,
  APPROVAL_REQUEST: 6,
  APPROVAL_DECISION: 7,
  TASK_UPDATE: 8,
  // VisualCache (8)
  CACHE_CAPS: 1,
  TILE_OP_BATCH: 2,
  VISUAL_REPAIR_REQUEST: 3,
});

export const MAX_FILE_CHUNK_BYTES = 262144;
export const BINARY_ENVELOPE_MAGIC = 0xe1;

const textEncoder = new TextEncoder();
const textDecoder = new TextDecoder();

export function toBytes(data) {
  if (data == null) return new Uint8Array(0);
  if (data instanceof Uint8Array) return data;
  if (data instanceof ArrayBuffer) return new Uint8Array(data);
  if (ArrayBuffer.isView(data)) return new Uint8Array(data.buffer, data.byteOffset, data.byteLength);
  if (typeof data === "string") return textEncoder.encode(data);
  throw new TypeError("unsupported payload type");
}

/** Encode `[channel][kind][meta_len u32 BE][meta JSON][payload]`. `meta` may be an object or a JSON string. */
export function encodePacket(channel, kind, meta = {}, payload = null) {
  const metaBytes = textEncoder.encode(typeof meta === "string" ? meta : JSON.stringify(meta));
  const body = toBytes(payload);
  const out = new Uint8Array(6 + metaBytes.length + body.length);
  out[0] = channel;
  out[1] = kind;
  new DataView(out.buffer).setUint32(2, metaBytes.length, false);
  out.set(metaBytes, 6);
  out.set(body, 6 + metaBytes.length);
  return out;
}

/** Decode an application packet. Returns `{channel, kind, meta, metaJson, payload}`. */
export function decodePacket(bytes) {
  const buf = toBytes(bytes);
  if (buf.length < 6) throw new Error(`packet too short (${buf.length} bytes)`);
  const channel = buf[0];
  if (channel < 1 || channel > 8) throw new Error(`invalid channel ${channel}`);
  const kind = buf[1];
  const metaLen = new DataView(buf.buffer, buf.byteOffset, buf.byteLength).getUint32(2, false);
  if (buf.length - 6 < metaLen) throw new Error("truncated packet metadata");
  const metaJson = textDecoder.decode(buf.subarray(6, 6 + metaLen));
  const meta = metaLen ? JSON.parse(metaJson) : {};
  const payload = buf.subarray(6 + metaLen);
  return { channel, kind, meta, metaJson, payload };
}

/** Encode `[0xE1][sid_len u8][session_id][seq u64 BE][ciphertext]`. */
export function encodeBinaryEnvelope(sessionId, seq, ciphertext) {
  const sid = textEncoder.encode(sessionId);
  if (sid.length > 255) throw new Error("session_id longer than 255 bytes");
  const ct = toBytes(ciphertext);
  const out = new Uint8Array(2 + sid.length + 8 + ct.length);
  out[0] = BINARY_ENVELOPE_MAGIC;
  out[1] = sid.length;
  out.set(sid, 2);
  new DataView(out.buffer).setBigUint64(2 + sid.length, BigInt(seq), false);
  out.set(ct, 2 + sid.length + 8);
  return out;
}

/** Decode a binary envelope frame. Returns `{sessionId, seq, ciphertext}`. */
export function decodeBinaryEnvelope(bytes) {
  const buf = toBytes(bytes);
  if (buf.length < 2 || buf[0] !== BINARY_ENVELOPE_MAGIC) throw new Error("not a binary envelope");
  const sidLen = buf[1];
  if (buf.length < 2 + sidLen + 8) throw new Error("truncated binary envelope");
  const sessionId = textDecoder.decode(buf.subarray(2, 2 + sidLen));
  const seqBig = new DataView(buf.buffer, buf.byteOffset, buf.byteLength).getBigUint64(2 + sidLen, false);
  if (seqBig > BigInt(Number.MAX_SAFE_INTEGER)) throw new Error("envelope seq out of range");
  return { sessionId, seq: Number(seqBig), ciphertext: buf.subarray(2 + sidLen + 8) };
}

const NAMED_KEYS_BY_KEY = {
  Enter: "Return",
  " ": "Space",
  Spacebar: "Space",
  Tab: "Tab",
  Backspace: "Backspace",
  Escape: "Escape",
  Esc: "Escape",
  Delete: "Delete",
  Del: "Delete",
  Insert: "Insert",
  Home: "Home",
  End: "End",
  PageUp: "PageUp",
  PageDown: "PageDown",
  ArrowUp: "UpArrow",
  ArrowDown: "DownArrow",
  ArrowLeft: "LeftArrow",
  ArrowRight: "RightArrow",
  Up: "UpArrow",
  Down: "DownArrow",
  Left: "LeftArrow",
  Right: "RightArrow",
  CapsLock: "CapsLock",
  ContextMenu: "Apps",
  Apps: "Apps",
};

const NAMED_KEYS_BY_CODE = {
  NumpadEnter: "NumpadEnter",
  ControlLeft: "Control",
  ControlRight: "RControl",
  ShiftLeft: "Shift",
  ShiftRight: "RShift",
  AltLeft: "Alt",
  AltRight: "RAlt",
  MetaLeft: "Meta",
  MetaRight: "RWin",
  OSLeft: "Meta",
  OSRight: "RWin",
  Space: "Space",
  ContextMenu: "Apps",
};

const MODIFIER_FALLBACK = { Control: "Control", Shift: "Shift", Alt: "Alt", Meta: "Meta", OS: "Meta", AltGraph: "RAlt" };

/**
 * Map a KeyboardEvent-like `{key, code}` to UnifiedKey JSON (`"Return"` or `{Char: "a"}`).
 * Returns null for keys that have no UnifiedKey equivalent.
 */
export function keyEventToUnifiedKey({ key, code } = {}) {
  if (code && NAMED_KEYS_BY_CODE[code]) return NAMED_KEYS_BY_CODE[code];
  if (key == null) return null;
  if (NAMED_KEYS_BY_KEY[key]) return NAMED_KEYS_BY_KEY[key];
  if (/^F([1-9]|1[0-2])$/.test(key)) return key;
  if (MODIFIER_FALLBACK[key]) return MODIFIER_FALLBACK[key];
  if ([...key].length === 1) return { Char: key };
  return null;
}
