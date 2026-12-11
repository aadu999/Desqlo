// WebAuthn ceremonies bridging webauthn-rs JSON (base64url fields) and navigator.credentials.

import { api } from "./api.js";

export function b64urlToBuffer(value) {
  const b64 = value.replace(/-/g, "+").replace(/_/g, "/").replace(/=+$/, "");
  const padded = b64 + "=".repeat((4 - (b64.length % 4)) % 4);
  const bin = atob(padded);
  const out = new Uint8Array(bin.length);
  for (let i = 0; i < bin.length; i++) out[i] = bin.charCodeAt(i);
  return out.buffer;
}

export function bufferToB64url(buffer) {
  const bytes = new Uint8Array(buffer);
  let bin = "";
  for (const b of bytes) bin += String.fromCharCode(b);
  return btoa(bin).replace(/\+/g, "-").replace(/\//g, "_").replace(/=+$/, "");
}

function stripNulls(value) {
  if (Array.isArray(value)) return value.map(stripNulls);
  if (value && typeof value === "object") {
    const out = {};
    for (const [k, v] of Object.entries(value)) if (v !== null && v !== undefined) out[k] = stripNulls(v);
    return out;
  }
  return value;
}

const decodeDescriptors = (list) => (list || []).map((c) => ({ ...c, id: b64urlToBuffer(c.id) }));

export function isWebAuthnAvailable() {
  return typeof window !== "undefined" && !!window.PublicKeyCredential && !!navigator.credentials;
}

function describeError(err) {
  if (err?.name === "NotAllowedError") return new Error("Security key request was cancelled or timed out.");
  if (err?.name === "InvalidStateError") return new Error("This security key is already registered.");
  if (err?.name === "SecurityError") return new Error("WebAuthn is not allowed on this origin (check rp_id / HTTPS).");
  return err instanceof Error ? err : new Error(String(err));
}

/** Run navigator.credentials.get for a webauthn-rs RequestChallengeResponse; returns PublicKeyCredential JSON. */
export async function getAssertion(options) {
  if (!isWebAuthnAvailable()) throw new Error("WebAuthn is not supported in this browser.");
  const pk = stripNulls(options.publicKey);
  pk.challenge = b64urlToBuffer(pk.challenge);
  if (pk.allowCredentials) pk.allowCredentials = decodeDescriptors(pk.allowCredentials);
  let cred;
  try {
    cred = await navigator.credentials.get({ publicKey: pk });
  } catch (err) {
    throw describeError(err);
  }
  if (!cred) throw new Error("No credential returned.");
  const r = cred.response;
  return {
    id: cred.id,
    rawId: bufferToB64url(cred.rawId),
    type: cred.type,
    response: {
      authenticatorData: bufferToB64url(r.authenticatorData),
      clientDataJSON: bufferToB64url(r.clientDataJSON),
      signature: bufferToB64url(r.signature),
      userHandle: r.userHandle ? bufferToB64url(r.userHandle) : null,
    },
    extensions: {},
  };
}

/** Run navigator.credentials.create for a webauthn-rs CreationChallengeResponse; returns RegisterPublicKeyCredential JSON. */
export async function createCredential(options) {
  if (!isWebAuthnAvailable()) throw new Error("WebAuthn is not supported in this browser.");
  const pk = stripNulls(options.publicKey);
  pk.challenge = b64urlToBuffer(pk.challenge);
  pk.user = { ...pk.user, id: b64urlToBuffer(pk.user.id) };
  if (pk.excludeCredentials) pk.excludeCredentials = decodeDescriptors(pk.excludeCredentials);
  let cred;
  try {
    cred = await navigator.credentials.create({ publicKey: pk });
  } catch (err) {
    throw describeError(err);
  }
  if (!cred) throw new Error("No credential returned.");
  return {
    id: cred.id,
    rawId: bufferToB64url(cred.rawId),
    type: cred.type,
    response: {
      attestationObject: bufferToB64url(cred.response.attestationObject),
      clientDataJSON: bufferToB64url(cred.response.clientDataJSON),
    },
    extensions: {},
  };
}

export async function loginWithSecurityKey(username) {
  const { ceremony_id, options } = await api.webauthnLoginStart(username);
  const credential = await getAssertion(options);
  return api.webauthnLoginFinish(ceremony_id, credential);
}

export async function performStepUp() {
  const { ceremony_id, options } = await api.stepupStart();
  const credential = await getAssertion(options);
  return api.stepupFinish(ceremony_id, credential);
}

export async function enrollSecurityKey(label) {
  const { ceremony_id, options } = await api.registerStart(label);
  const credential = await createCredential(options);
  return api.registerFinish(ceremony_id, label, credential);
}
