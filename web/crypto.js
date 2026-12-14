// E2EE session crypto (docs/protocol.md §2) using WebCrypto only.

const subtle = globalThis.crypto.subtle;
const textEncoder = new TextEncoder();

export const TRANSCRIPT_LABEL = "desqlo-e2ee-v1";
export const DIR_VIEWER_TO_AGENT = 0x01;
export const DIR_AGENT_TO_VIEWER = 0x02;

export class ReplayError extends Error {
  constructor(seq, expected) {
    super(`replayed or out-of-order envelope (seq ${seq}, expected >= ${expected})`);
    this.name = "ReplayError";
  }
}

export function bytesToHex(bytes) {
  return Array.from(bytes, (b) => b.toString(16).padStart(2, "0")).join("");
}

export function hexToBytes(hex) {
  const clean = hex.replace(/[^0-9a-f]/gi, "");
  if (clean.length % 2) throw new Error("odd-length hex");
  const out = new Uint8Array(clean.length / 2);
  for (let i = 0; i < out.length; i++) out[i] = parseInt(clean.substr(i * 2, 2), 16);
  return out;
}

export function base64ToBytes(b64) {
  const bin = atob(b64.trim());
  const out = new Uint8Array(bin.length);
  for (let i = 0; i < bin.length; i++) out[i] = bin.charCodeAt(i);
  return out;
}

export function bytesToBase64(bytes) {
  let bin = "";
  for (const b of bytes) bin += String.fromCharCode(b);
  return btoa(bin);
}

function concatBytes(...parts) {
  const total = parts.reduce((n, p) => n + p.length, 0);
  const out = new Uint8Array(total);
  let off = 0;
  for (const p of parts) {
    out.set(p, off);
    off += p.length;
  }
  return out;
}

export function randomBytes(n) {
  return globalThis.crypto.getRandomValues(new Uint8Array(n));
}

/** Lowercase colon-separated SHA-256 hex of a 32-byte public key. */
export async function fingerprint(pk) {
  const digest = new Uint8Array(await subtle.digest("SHA-256", pk));
  return Array.from(digest, (b) => b.toString(16).padStart(2, "0")).join(":");
}

export async function fingerprintFromBase64(pkB64) {
  const pk = base64ToBytes(pkB64);
  if (pk.length !== 32) throw new Error("device public key must be 32 bytes");
  return fingerprint(pk);
}

export function buildTranscript(sessionId, viewerPk, agentPk, nonce) {
  return concatBytes(textEncoder.encode(TRANSCRIPT_LABEL), textEncoder.encode(sessionId), viewerPk, agentPk, nonce);
}

/** Verify the agent's Ed25519 signature over the handshake transcript. */
export async function verifyHandshakeSignature(ed25519Pk, sessionId, viewerPk, agentPk, nonce, signature) {
  if (ed25519Pk.length !== 32 || signature.length !== 64) return false;
  const key = await subtle.importKey("raw", ed25519Pk, { name: "Ed25519" }, false, ["verify"]);
  return subtle.verify({ name: "Ed25519" }, key, signature, buildTranscript(sessionId, viewerPk, agentPk, nonce));
}

function makeNonce(dir, seq) {
  const nonce = new Uint8Array(12);
  nonce[0] = dir;
  new DataView(nonce.buffer).setBigUint64(4, BigInt(seq), false);
  return nonce;
}

async function hkdfAesKey(baseKey, salt, info) {
  return subtle.deriveKey(
    { name: "HKDF", hash: "SHA-256", salt, info: textEncoder.encode(info) },
    baseKey,
    { name: "AES-GCM", length: 256 },
    false,
    ["encrypt", "decrypt"],
  );
}

/**
 * Directional AES-256-GCM cipher. Encryption and decryption are each serialized
 * through promise chains so seq numbers are assigned and consumed in call order.
 */
export class SessionCipher {
  constructor(sendKey, recvKey, sendDir, recvDir) {
    this.sendKey = sendKey;
    this.recvKey = recvKey;
    this.sendDir = sendDir;
    this.recvDir = recvDir;
    this.sendSeq = 0;
    this.recvSeq = 0;
    this.sendChain = Promise.resolve();
    this.recvChain = Promise.resolve();
  }

  /** Encrypt plaintext; resolves to `{seq, ciphertext}` in strict call order. */
  encrypt(plaintext) {
    const seq = this.sendSeq++;
    const run = this.sendChain.then(async () => {
      const ct = await subtle.encrypt({ name: "AES-GCM", iv: makeNonce(this.sendDir, seq) }, this.sendKey, plaintext);
      return { seq, ciphertext: new Uint8Array(ct) };
    });
    this.sendChain = run.catch(() => {});
    return run;
  }

  /** Decrypt an envelope; calls are processed sequentially. Rejects on replay or tag failure. */
  decrypt(seq, ciphertext) {
    const run = this.recvChain.then(async () => {
      if (seq < this.recvSeq) throw new ReplayError(seq, this.recvSeq);
      const pt = await subtle.decrypt({ name: "AES-GCM", iv: makeNonce(this.recvDir, seq) }, this.recvKey, ciphertext);
      this.recvSeq = seq + 1;
      return new Uint8Array(pt);
    });
    this.recvChain = run.catch(() => {});
    return run;
  }
}

/** Build a cipher from a raw shared secret. `role` is "viewer" (initiator) or "agent". */
export async function cipherFromSharedSecret(sharedSecret, sessionNonce, role = "viewer") {
  if (sharedSecret.every((b) => b === 0)) throw new Error("all-zero X25519 shared secret");
  const base = await subtle.importKey("raw", sharedSecret, "HKDF", false, ["deriveKey"]);
  const c2a = await hkdfAesKey(base, sessionNonce, "desqlo-c2a");
  const a2c = await hkdfAesKey(base, sessionNonce, "desqlo-a2c");
  return role === "viewer"
    ? new SessionCipher(c2a, a2c, DIR_VIEWER_TO_AGENT, DIR_AGENT_TO_VIEWER)
    : new SessionCipher(a2c, c2a, DIR_AGENT_TO_VIEWER, DIR_VIEWER_TO_AGENT);
}

/** Viewer-side handshake state: ephemeral X25519 key pair plus session nonce. */
export class ViewerHandshake {
  static async create(sessionId) {
    const hs = new ViewerHandshake();
    hs.sessionId = sessionId;
    hs.keyPair = await subtle.generateKey({ name: "X25519" }, false, ["deriveBits"]);
    hs.publicKey = new Uint8Array(await subtle.exportKey("raw", hs.keyPair.publicKey));
    hs.nonce = randomBytes(16);
    return hs;
  }

  /** Verify the HandshakeAck against the pinned key and derive the session cipher. */
  async complete(pinnedPk, agentEphPk, signature) {
    const agentPk = Uint8Array.from(agentEphPk);
    const sig = Uint8Array.from(signature);
    if (agentPk.length !== 32) throw new Error("agent ephemeral key must be 32 bytes");
    const ok = await verifyHandshakeSignature(pinnedPk, this.sessionId, this.publicKey, agentPk, this.nonce, sig);
    if (!ok) throw new Error("handshake signature does not match the pinned device key");
    const peer = await subtle.importKey("raw", agentPk, { name: "X25519" }, false, []);
    const shared = new Uint8Array(await subtle.deriveBits({ name: "X25519", public: peer }, this.keyPair.privateKey, 256));
    return cipherFromSharedSecret(shared, this.nonce, "viewer");
  }
}

// Origin-local, per-device signing keys. Never export the private CryptoKey.
async function operatorKey(device, create) {
  if (!globalThis.indexedDB) throw new Error("IndexedDB unavailable");
  const db = await new Promise((resolve, reject) => {
    const request = indexedDB.open("desqlo-operator", 1);
    request.onupgradeneeded = () => request.result.createObjectStore("keys");
    request.onsuccess = () => resolve(request.result);
    request.onerror = () => reject(request.error);
  });
  try {
    const name = bytesToBase64(device);
    const pair = await new Promise((resolve, reject) => {
      const request = db.transaction("keys").objectStore("keys").get(name);
      request.onsuccess = () => resolve(request.result);
      request.onerror = () => reject(request.error);
    });
    if (pair || !create) return pair;
    const fresh = await subtle.generateKey({name:"Ed25519"}, false, ["sign", "verify"]);
    await new Promise((resolve, reject) => {
      const tx = db.transaction("keys", "readwrite");
      tx.oncomplete = resolve;
      tx.onabort = () => reject(tx.error);
      tx.objectStore("keys").add(fresh, name);
    });
    return fresh;
  } finally {
    db.close();
  }
}

// Public pairing envelope: version, two Ed25519 public keys, 64-bit check value.
// The check value catches transcription errors. Host approval and signed proof authorize access.
export async function browserPairingCode({device, operator}) {
  const keys = [device, operator].map(base64ToBytes);
  if (keys.some(key => key.length !== 32)) throw new Error("Invalid pairing key");
  const data = new Uint8Array([1, ...keys[0], ...keys[1]]);
  const check = new Uint8Array(await subtle.digest("SHA-256", data)).slice(0, 8);
  const code = bytesToBase64(new Uint8Array([...data, ...check]))
    .replaceAll("+", "-").replaceAll("/", "_").replace(/=+$/, "");
  return {code, comparison: bytesToHex(check).match(/.{4}/g).join(" ")};
}

export async function operatorPin(device) {
  const pair = await operatorKey(device, true);
  const raw = await subtle.exportKey("raw", pair.publicKey);
  return {device: bytesToBase64(device), operator: bytesToBase64(new Uint8Array(raw))};
}

// Called only after verifying this exact acknowledgement against the local pin.
export async function operatorProof(device, ack) {
  const pair = await operatorKey(device, false);
  if (!pair) return null;
  const message = concatBytes(textEncoder.encode("desqlo-operator-v1"), device, Uint8Array.from(ack));
  return new Uint8Array(await subtle.sign("Ed25519", pair.privateKey, message));
}
