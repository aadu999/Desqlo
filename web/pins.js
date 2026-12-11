// Trust-on-first-use pinning of device Ed25519 identity keys in localStorage.

const PREFIX = "desqlo.pin.";

export function getPin(deviceId) {
  try {
    return localStorage.getItem(PREFIX + deviceId);
  } catch {
    return null;
  }
}

export function setPin(deviceId, publicKeyB64) {
  localStorage.setItem(PREFIX + deviceId, publicKeyB64);
}

export function clearPin(deviceId) {
  localStorage.removeItem(PREFIX + deviceId);
}

/** "unpinned" | "match" | "mismatch" for the server-reported key. */
export function pinStatus(device) {
  const pinned = getPin(device.id);
  if (!pinned) return "unpinned";
  return pinned.trim() === String(device.ed25519_pk_b64 || "").trim() ? "match" : "mismatch";
}
