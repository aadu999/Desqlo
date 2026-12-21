// JSON HTTP client for the desqlo-server API (same-origin, cookie auth).

export class ApiError extends Error {
  constructor(status, message) {
    super(message);
    this.name = "ApiError";
    this.status = status;
  }
}

async function request(method, path, body) {
  const init = { method, credentials: "same-origin", headers: {} };
  if (path === "/api/recoveries" || path === "/api/devices" || path.startsWith("/api/tasks") || path.startsWith("/api/missions")) {
    init.cache = "no-store";
    init.signal = AbortSignal.timeout(12000);
  }
  if (path === "/api/advisor") {
    init.cache = "no-store";
    init.signal = AbortSignal.timeout(50000);
  }
  if (body !== undefined) {
    init.headers["Content-Type"] = "application/json";
    init.body = JSON.stringify(body);
  }
  let res;
  try {
    res = await fetch(path, init);
  } catch (err) {
    throw new ApiError(0, `network error: ${err.message}`);
  }
  const text = await res.text();
  let data = null;
  if (text) {
    try {
      data = JSON.parse(text);
    } catch {
      data = text;
    }
  }
  if (!res.ok) {
    const message = (data && typeof data === "object" && data.error) || (typeof data === "string" && data) || res.statusText;
    throw new ApiError(res.status, message);
  }
  return data;
}

export const api = {
  me: () => request("GET", "/api/auth/me"),
  loginPassword: (username, password) => request("POST", "/api/auth/login/password", { username, password }),
  logout: () => request("POST", "/api/auth/logout"),
  webauthnLoginStart: (username) => request("POST", "/api/auth/webauthn/login/start", username ? { username } : {}),
  webauthnLoginFinish: (ceremony_id, credential) => request("POST", "/api/auth/webauthn/login/finish", { ceremony_id, credential }),
  registerStart: (label) => request("POST", "/api/auth/webauthn/register/start", label ? { label } : {}),
  registerFinish: (ceremony_id, label, credential) =>
    request("POST", "/api/auth/webauthn/register/finish", { ceremony_id, label: label || undefined, credential }),
  stepupStart: () => request("POST", "/api/auth/stepup/start"),
  stepupFinish: (ceremony_id, credential) => request("POST", "/api/auth/stepup/finish", { ceremony_id, credential }),
  passkeys: () => request("GET", "/api/passkeys"),
  deletePasskey: (id) => request("DELETE", `/api/passkeys/${encodeURIComponent(id)}`),
  setQuarantine: (id, fingerprint, revision, quarantined) =>
    request("POST", `/api/devices/${encodeURIComponent(id)}/quarantine`, { fingerprint, access_revision: revision, quarantined }),
  advisor: () => request("GET", "/api/advisor"),
  ask: data => request("POST", "/api/advisor",data),
  recoveries: () => request("GET","/api/recoveries"),
  changeRecovery: data => request("POST","/api/recoveries",data),
  tasks: () => request("GET", "/api/tasks"),
  previewEvidence: data => request("POST","/api/missions/evidence/preview",data),
  launchEvidence: data => request("POST","/api/missions/evidence",data),
  launchMission: data => request("POST","/api/missions",data),
  stopMission: id => request("POST","/api/missions/"+encodeURIComponent(id)+"/stop",{}),
  createTask: data => request("POST", "/api/tasks", data),
  editTask: (id,data) => request("POST", "/api/tasks/" + encodeURIComponent(id), data),
  devices: () => request("GET", "/api/devices"),
};
