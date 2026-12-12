import { test } from "node:test";
import assert from "node:assert/strict";

import { Channel, Kind, decodePacket, encodePacket } from "../../web/protocol.js";
import { TileLRU, decodeVisualFrame, VisualCacheClient } from "../../web/desktop.js";

// ---- protocol.js: channel / kind constants ----

test("Channel includes Semantic, Action, and VisualCache", () => {
  assert.equal(Channel.Semantic, 6);
  assert.equal(Channel.Action, 7);
  assert.equal(Channel.VisualCache, 8);
});

test("Kind includes VisualCache constants", () => {
  assert.equal(Kind.CACHE_CAPS, 1);
  assert.equal(Kind.TILE_OP_BATCH, 2);
  assert.equal(Kind.VISUAL_REPAIR_REQUEST, 3);
});

test("decodePacket accepts channels 1 through 8", () => {
  for (let ch = 1; ch <= 8; ch++) {
    const pkt = encodePacket(ch, 1, {});
    const decoded = decodePacket(pkt);
    assert.equal(decoded.channel, ch);
    assert.equal(decoded.kind, 1);
  }
});

test("decodePacket rejects channel 0 and 9", () => {
  assert.throws(() => decodePacket(encodePacket(0, 1, {})), /invalid channel/);
  assert.throws(() => decodePacket(encodePacket(9, 1, {})), /invalid channel/);
});

test("VisualCache packet roundtrip through encodePacket/decodePacket", () => {
  const meta = { version: 1, max_entries: 2048, max_bytes: 33554432 };
  const pkt = encodePacket(Channel.VisualCache, Kind.CACHE_CAPS, meta);
  const decoded = decodePacket(pkt);
  assert.equal(decoded.channel, 8);
  assert.equal(decoded.kind, Kind.CACHE_CAPS);
  assert.deepEqual(decoded.meta, meta);
});

// ---- TileLRU ----

test("TileLRU get/set/remove basics", () => {
  const lru = new TileLRU(4, 1024 * 1024);
  const rgba = new Uint8Array(64 * 64 * 4);
  lru.set("aaa", 64, 64, rgba);
  assert.equal(lru.size, 1);
  const entry = lru.get("aaa");
  assert.ok(entry);
  assert.equal(entry.w, 64);
  assert.equal(entry.h, 64);

  lru.remove("aaa");
  assert.equal(lru.size, 0);
  assert.equal(lru.get("aaa"), null);
});

test("TileLRU evicts LRU entries when full", () => {
  const lru = new TileLRU(3, 1024 * 1024);
  const rgba = new Uint8Array(16);
  lru.set("a", 2, 2, rgba);
  lru.set("b", 2, 2, rgba);
  lru.set("c", 2, 2, rgba);
  assert.equal(lru.size, 3);

  // Touch "a" to make it recently used
  lru.get("a");

  // Adding "d" should evict "b" (the LRU)
  lru.set("d", 2, 2, rgba);
  assert.equal(lru.size, 3);
  assert.equal(lru.get("b"), null);
  assert.ok(lru.get("a"));
  assert.ok(lru.get("c"));
  assert.ok(lru.get("d"));
});

test("TileLRU evicts by byte budget", () => {
  const lru = new TileLRU(100, 48); // 48 bytes max
  const small = new Uint8Array(16);
  lru.set("a", 2, 2, small);
  lru.set("b", 2, 2, small);
  lru.set("c", 2, 2, small);
  assert.equal(lru.size, 3);
  assert.equal(lru.bytes, 48);

  // Adding another should evict oldest
  lru.set("d", 2, 2, small);
  assert.equal(lru.size, 3);
  assert.equal(lru.bytes, 48);
});

test("TileLRU rejects tile larger than max_bytes", () => {
  const lru = new TileLRU(100, 32);
  const big = new Uint8Array(64);
  lru.set("big", 4, 4, big);
  assert.equal(lru.size, 0);
});

test("TileLRU clear resets everything", () => {
  const lru = new TileLRU(10, 1024);
  lru.set("x", 1, 1, new Uint8Array(4));
  lru.clear();
  assert.equal(lru.size, 0);
  assert.equal(lru.bytes, 0);
});

// ---- decodeVisualFrame ----

function buildFrame(ops, seq = 1) {
  const parts = [];
  for (const op of ops) {
    switch (op.tag) {
      case 1: { // PutTile
        const hdr = new Uint8Array(1 + 8 + 1 + 4);
        hdr[0] = 1;
        writeU16(hdr, 1, op.x); writeU16(hdr, 3, op.y);
        writeU16(hdr, 5, op.w); writeU16(hdr, 7, op.h);
        hdr[9] = op.codec;
        writeU32(hdr, 10, op.payload.length);
        parts.push(hdr, new Uint8Array(op.payload));
        break;
      }
      case 2: { // DefineTile
        const hdr = new Uint8Array(1 + 8 + 32 + 1 + 4);
        hdr[0] = 2;
        writeU16(hdr, 1, op.x); writeU16(hdr, 3, op.y);
        writeU16(hdr, 5, op.w); writeU16(hdr, 7, op.h);
        for (let i = 0; i < 32; i++) hdr[9 + i] = parseInt(op.id.slice(i * 2, i * 2 + 2), 16);
        hdr[41] = op.codec;
        writeU32(hdr, 42, op.payload.length);
        parts.push(hdr, new Uint8Array(op.payload));
        break;
      }
      case 3: { // RefTile
        const hdr = new Uint8Array(1 + 4 + 32);
        hdr[0] = 3;
        writeU16(hdr, 1, op.x); writeU16(hdr, 3, op.y);
        for (let i = 0; i < 32; i++) hdr[5 + i] = parseInt(op.id.slice(i * 2, i * 2 + 2), 16);
        parts.push(hdr);
        break;
      }
      case 4: { // CopyRect
        const hdr = new Uint8Array(1 + 12);
        hdr[0] = 4;
        writeU16(hdr, 1, op.srcX); writeU16(hdr, 3, op.srcY);
        writeU16(hdr, 5, op.dstX); writeU16(hdr, 7, op.dstY);
        writeU16(hdr, 9, op.w); writeU16(hdr, 11, op.h);
        parts.push(hdr);
        break;
      }
      case 5: { // Evict
        const hdr = new Uint8Array(1 + 32);
        hdr[0] = 5;
        for (let i = 0; i < 32; i++) hdr[1 + i] = parseInt(op.id.slice(i * 2, i * 2 + 2), 16);
        parts.push(hdr);
        break;
      }
    }
  }
  // FRAME_END: tag 0xF0, seq u64 LE, op_count u32 LE
  const end = new Uint8Array(13);
  end[0] = 0xf0;
  writeU64(end, 1, seq);
  writeU32(end, 9, ops.length);
  parts.push(end);
  return concat(parts);
}

function writeU16(buf, off, v) {
  buf[off] = v & 0xff;
  buf[off + 1] = (v >> 8) & 0xff;
}
function writeU32(buf, off, v) {
  buf[off] = v & 0xff;
  buf[off + 1] = (v >> 8) & 0xff;
  buf[off + 2] = (v >> 16) & 0xff;
  buf[off + 3] = (v >> 24) & 0xff;
}
function writeU64(buf, off, v) {
  writeU32(buf, off, v & 0xffffffff);
  writeU32(buf, off + 4, Math.floor(v / 0x100000000));
}
function concat(arrays) {
  const len = arrays.reduce((s, a) => s + a.length, 0);
  const out = new Uint8Array(len);
  let pos = 0;
  for (const a of arrays) { out.set(a, pos); pos += a.length; }
  return out;
}

const FAKE_ID = "aa".repeat(32);

test("decodeVisualFrame parses PutTile + FrameEnd", () => {
  const payload = new Uint8Array([1, 2, 3, 4]);
  const buf = buildFrame([{ tag: 1, x: 10, y: 20, w: 1, h: 1, codec: 0, payload }], 42);
  const result = decodeVisualFrame(buf);
  assert.ok(result);
  assert.equal(result.seq, 42);
  assert.equal(result.ops.length, 1);
  assert.equal(result.ops[0].tag, 1);
  assert.equal(result.ops[0].x, 10);
  assert.equal(result.ops[0].y, 20);
  assert.equal(result.ops[0].w, 1);
  assert.equal(result.ops[0].h, 1);
  assert.equal(result.ops[0].codec, 0);
  assert.deepEqual([...result.ops[0].payload], [1, 2, 3, 4]);
});

test("decodeVisualFrame parses DefineTile", () => {
  const payload = new Uint8Array([9, 9, 9, 255]);
  const buf = buildFrame([{ tag: 2, x: 0, y: 0, w: 1, h: 1, id: FAKE_ID, codec: 0, payload }]);
  const result = decodeVisualFrame(buf);
  assert.ok(result);
  assert.equal(result.ops.length, 1);
  assert.equal(result.ops[0].tag, 2);
  assert.equal(result.ops[0].id, FAKE_ID);
});

test("decodeVisualFrame parses RefTile", () => {
  const buf = buildFrame([{ tag: 3, x: 64, y: 128, id: FAKE_ID }]);
  const result = decodeVisualFrame(buf);
  assert.ok(result);
  assert.equal(result.ops[0].tag, 3);
  assert.equal(result.ops[0].x, 64);
  assert.equal(result.ops[0].y, 128);
  assert.equal(result.ops[0].id, FAKE_ID);
});

test("decodeVisualFrame parses CopyRect", () => {
  const buf = buildFrame([{ tag: 4, srcX: 0, srcY: 16, dstX: 0, dstY: 0, w: 640, h: 464 }]);
  const result = decodeVisualFrame(buf);
  assert.ok(result);
  assert.equal(result.ops[0].tag, 4);
  assert.equal(result.ops[0].srcY, 16);
  assert.equal(result.ops[0].dstY, 0);
  assert.equal(result.ops[0].w, 640);
});

test("decodeVisualFrame parses Evict", () => {
  const buf = buildFrame([{ tag: 5, id: FAKE_ID }]);
  const result = decodeVisualFrame(buf);
  assert.ok(result);
  assert.equal(result.ops[0].tag, 5);
  assert.equal(result.ops[0].id, FAKE_ID);
});

test("decodeVisualFrame handles mixed ops", () => {
  const pixel = new Uint8Array([0, 0, 0, 255]);
  const ops = [
    { tag: 4, srcX: 0, srcY: 16, dstX: 0, dstY: 0, w: 640, h: 464 },
    { tag: 5, id: FAKE_ID },
    { tag: 2, x: 64, y: 128, w: 1, h: 1, id: FAKE_ID, codec: 0, payload: pixel },
    { tag: 3, x: 0, y: 64, id: FAKE_ID },
    { tag: 1, x: 1, y: 2, w: 1, h: 1, codec: 0, payload: pixel },
  ];
  const buf = buildFrame(ops, 7);
  const result = decodeVisualFrame(buf);
  assert.ok(result);
  assert.equal(result.seq, 7);
  assert.equal(result.ops.length, 5);
  assert.deepEqual(result.ops.map((o) => o.tag), [4, 5, 2, 3, 1]);
});

test("decodeVisualFrame returns null for truncated input", () => {
  const pixel = new Uint8Array([0, 0, 0, 255]);
  const buf = buildFrame([{ tag: 1, x: 0, y: 0, w: 1, h: 1, codec: 0, payload: pixel }]);
  for (let cut = 0; cut < buf.length; cut++) {
    assert.equal(decodeVisualFrame(buf.subarray(0, cut)), null, `should fail at cut=${cut}`);
  }
});

test("decodeVisualFrame returns null for unknown tag", () => {
  const buf = new Uint8Array([0x77, 0xf0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0]);
  assert.equal(decodeVisualFrame(buf), null);
});

test("decodeVisualFrame returns null for mismatched op count", () => {
  const pixel = new Uint8Array([0, 0, 0, 255]);
  const buf = buildFrame([{ tag: 1, x: 0, y: 0, w: 1, h: 1, codec: 0, payload: pixel }]);
  // Corrupt the op count to 2
  buf[buf.length - 4] = 2;
  assert.equal(decodeVisualFrame(buf), null);
});

test("decodeVisualFrame returns null for empty input", () => {
  assert.equal(decodeVisualFrame(new Uint8Array(0)), null);
});

test("VisualCacheClient resolves intra-frame DefineTile->RefTile and fires onFramePainted", async () => {
  const sent = [];
  const puts = [];
  const prevImageData = globalThis.ImageData;
  globalThis.ImageData = class {
    constructor(data, width, height) {
      this.data = data;
      this.width = width;
      this.height = height;
    }
  };
  try {
    const fakeCtx = {
      canvas: { width: 4, height: 2 },
      putImageData: (_img, x, y) => puts.push([x, y]),
      getImageData: () => ({ data: new Uint8ClampedArray(4), width: 1, height: 1 }),
    };
    let chain = Promise.resolve();
    let acks = 0;
    const client = new VisualCacheClient(
      { ready: true, send: (ch, kind, meta) => sent.push({ ch, kind, meta }) },
      fakeCtx,
      (step) => {
        chain = chain.then(step);
      },
      { onFramePainted: () => { acks++; } },
    );
    const px = new Uint8Array([10, 20, 30, 255]);
    const payload = buildFrame(
      [
        { tag: 2, x: 0, y: 0, w: 1, h: 1, id: FAKE_ID, codec: 0, payload: px },
        { tag: 3, x: 2, y: 0, id: FAKE_ID },
      ],
      1,
    );
    client.handlePacket({
      kind: Kind.TILE_OP_BATCH,
      meta: { display_idx: 0, width: 4, height: 2, part: 0, parts: 1, frame_id: 42 },
      payload,
    });
    await chain;
    assert.deepEqual(puts, [[0, 0], [2, 0]]);
    assert.equal(acks, 1);
    assert.equal(sent.filter((s) => s.kind === Kind.VISUAL_REPAIR_REQUEST).length, 0);
  } finally {
    if (prevImageData === undefined) delete globalThis.ImageData;
    else globalThis.ImageData = prevImageData;
  }
});

test("TileLRU closes GPU ImageBitmaps on eviction and clear, and sendCacheCaps includes jpeg", async () => {
  let closed = 0;
  const fakeBmp = () => ({ close: () => { closed++; } });
  const lru = new TileLRU(2, 64 * 64 * 4 * 2);
  lru.set("t1", 64, 64, { bmp: fakeBmp() });
  lru.set("t2", 64, 64, { bmp: fakeBmp() });
  lru.set("t3", 64, 64, { bmp: fakeBmp() });
  assert.equal(lru.size, 2);
  assert.equal(closed, 1);
  lru.clear();
  assert.equal(closed, 3);

  const sent = [];
  const draws = [];
  const prevOffscreen = globalThis.OffscreenCanvas;
  globalThis.OffscreenCanvas = class {
    constructor(w, h) { this.width = w; this.height = h; }
    getContext() { return { drawImage: () => {} }; }
  };
  try {
    const fakeCtx = {
      canvas: { width: 64, height: 64 },
      drawImage: (...args) => draws.push(args.length),
    };
    let chain = Promise.resolve();
    const vc = new VisualCacheClient(
      { ready: true, send: (ch, kind, meta) => sent.push({ ch, kind, meta }) },
      fakeCtx,
      (step) => { chain = chain.then(step); },
    );
    vc.sendCacheCaps();
    const capsMsg = sent.find((m) => m.kind === Kind.CACHE_CAPS);
    assert.ok(capsMsg);
    assert.deepEqual(capsMsg.meta.codecs, ["webp_lossless", "jpeg", "raw"]);

    const bmp = fakeBmp();
    vc.cache.set(FAKE_ID, 32, 32, { bmp });
    const payload = buildFrame([
      { tag: 4, srcX: 0, srcY: 0, dstX: 16, dstY: 16, w: 32, h: 32 },
      { tag: 3, x: 32, y: 0, id: FAKE_ID },
    ], 9);
    vc.handlePacket({
      kind: Kind.TILE_OP_BATCH,
      meta: { display_idx: 0, width: 64, height: 64, part: 0, parts: 1, frame_id: 9 },
      payload,
    });
    await chain;
    // 9-arg GPU drawImage for CopyRect + 3-arg GPU drawImage for RefTile
    assert.deepEqual(draws, [9, 3]);
    vc.reset();
  } finally {
    if (prevOffscreen === undefined) delete globalThis.OffscreenCanvas;
    else globalThis.OffscreenCanvas = prevOffscreen;
  }
});
