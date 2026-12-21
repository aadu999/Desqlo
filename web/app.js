import { resolveIncident } from "./incident.js";
import { activationPanel } from "./activation.js";
import { AllocationPanel } from "./allocation.js";
import { labels as launchers, knownTools } from "./catalog.js";
import { EnvironmentPanel } from "./environment.js";
import { Kind } from "./protocol.js";
import { recoveryLog } from "./recovery.js";
import { askDesqlo, overview, providerSetup } from "./advisor.js";
// Desqlo SPA entry point: login, devices dashboard, settings, and session workspace.

import { ApiError, api } from "./api.js";
import { base64ToBytes, fingerprintFromBase64, operatorPin, browserPairingCode } from "./crypto.js";
import { DesktopPanel } from "./desktop.js";
import { commandCenter, deviceFilters, icon } from "./fleet.js";
import { FilesPanel } from "./files.js";
import { AetherPanel } from "./aether.js";
import { clearPin, getPin, pinStatus, setPin } from "./pins.js";
import { approvedDownlink, FatalSessionError, NeedsUserAction, RemoteSession } from "./session.js";
import { taskBoard } from "./tasks.js";
import { AgentWorkspace, ShellPanel } from "./terminal.js";
import { clear, confirmModal, formatRelative, h, modal, toast } from "./ui.js";
import { enrollSecurityKey, isWebAuthnAvailable, loginWithSecurityKey, performStepUp } from "./webauthn.js";

const DEVICE_POLL_MS = 5000;
const appRoot = document.getElementById("app");

const state = {
  me: null,
  pollTimer: null,
  workspace: null,
  lastDevicesJson: "",
};

const fingerprintCache = new Map();

async function deviceFingerprint(pkB64) {
  if (!fingerprintCache.has(pkB64)) fingerprintCache.set(pkB64, fingerprintFromBase64(pkB64).catch(() => null));
  return fingerprintCache.get(pkB64);
}

const shortFp = (fp) => (fp ? `${fp.split(":").slice(0, 6).join(":")}…` : "invalid key");

function isAuthError(err) {
  return err instanceof ApiError && err.status === 401;
}

function leaveViews() {
  document.querySelector("dialog.task-dialog")?.close();
  clearInterval(state.pollTimer);
  state.pollTimer = null;
  if (state.workspace) {
    state.workspace.destroy();
    state.workspace = null;
  }
}

function logoMark() {
  return h("img", { class: "logo-mark", src: "/favicon.svg", alt: "" });
}

// Decorative linework, independent of telemetry.
function contours() {
  const ns = "http://www.w3.org/2000/svg";
  const svg = document.createElementNS(ns, "svg");
  svg.setAttribute("viewBox", "0 0 920 200");
  svg.setAttribute("preserveAspectRatio", "none");
  svg.setAttribute("class", "contours");
  svg.setAttribute("aria-hidden", "true");
  for (let i = 0; i < 34; i++) {
    const line = document.createElementNS(ns, "path");
    line.setAttribute("d", `M0 ${80+i*4} C210 ${-110+i*8} 265 ${315-i*7} 465 ${110-i*2} S735 ${45+i*10} 920 ${5+i*4}`);
    svg.append(line);
  }
  return svg;
}

function brand() {
  return h("div", { class: "brand" }, logoMark(), h("span", { class: "brand-name" }, "Desqlo"));
}

// ---------------------------------------------------------------- login

function showLogin(message) {
  leaveViews();
  state.me = null;
  const username = h("input", { class: "input", type: "text", name: "username", autocomplete: "username", required: true, value: "admin" });
  const password = h("input", { class: "input", type: "password", name: "password", autocomplete: "current-password", required: true, autofocus: true });
  const error = h("div", { class: "form-error", role: "alert" }, message || "");
  const submit = h("button", { class: "btn btn-primary btn-block", type: "submit" }, "Sign in");
  const setBusy = (busy) => {
    form.setAttribute("aria-busy",String(busy));
    submit.textContent = busy ? "Signing in…" : "Sign in";
    submit.disabled = busy;
    keyButton.disabled = busy;
  };
  const form = h(
    "form",
    { class: "login-form" },
    h("label", { class: "field" }, h("span", { class: "field-label" }, "Username"), username),
    h("label", { class: "field" }, h("span", { class: "field-label" }, "Password"), password),
    error,
    submit,
  );
  const keyButton = h("button", { class: "btn btn-block btn-key", type: "button" }, icon("key"), "Sign in with security key");
  form.addEventListener("submit", async (e) => {
    e.preventDefault();
    error.textContent = "";
    setBusy(true);
    try {
      await api.loginPassword(username.value.trim(), password.value);
      await afterLogin();
    } catch (err) {
      error.textContent = isAuthError(err) ? "Invalid username or password." : err.message;
      password.select();
    } finally {
      setBusy(false);
    }
  });
  keyButton.addEventListener("click", async () => {
    error.textContent = "";
    setBusy(true);
    try {
      await loginWithSecurityKey(username.value.trim() || undefined);
      await afterLogin();
    } catch (err) {
      error.textContent = err.message;
    } finally {
      setBusy(false);
    }
  });
  const webauthn = isWebAuthnAvailable();
  clear(appRoot).append(
    h(
      "main",
      { class: "login-view" }, contours(),
      h(
        "div",
        { class: "login-card" },
        brand(),
        h("div", {class:"login-intro"},
          h("h1", {}, "Sign in to your fleet"),
          h("p", {class:"login-origin"}, icon("monitor"), location.host)),
        form,
        webauthn ? h("div", { class: "divider" }, h("span", {}, "or")) : null,
        webauthn ? keyButton : null,
      ),
    ),
  );
  password.focus();
}

async function afterLogin() {
  state.me = await api.me();
  showDashboard();
}

async function logout() {
  leaveViews();
  try {
    await api.logout();
  } catch {
    /* already signed out */
  }
  showLogin();
}

// ---------------------------------------------------------------- shared header

function appHeader(extra = []) {
  return h(
    "header",
    { class: `app-header ${extra.length ? "in-workspace" : ""}` },
    brand(),
    h("div", { class: "header-extra" }, extra),
    h("span", { class: "spacer" }),
    h("span", { class: "user-chip", title: "Signed in" }, state.me?.username ?? ""),
    h("button", { class: "btn btn-ghost", type: "button", onclick: () => openSettings() }, icon("settings"), "Settings"),
    h("button", { class: "btn btn-ghost", type: "button", onclick: () => logout() }, "Log out"),
  );
}

// ---------------------------------------------------------------- dashboard

function connectionGuide() {
  const remote = location.protocol === "https:";
  const destination = remote
    ? h("code", {class:"gateway-address"}, location.origin)
    : h("span", {}, "Local only. For remote access, choose Server → Anywhere and import your private relay setup file once. Direct HTTPS is also available.");
  const step = (name, ...text) => h("li", {}, h("strong", {}, name), h("p", {}, ...text));
  return modal({
    title: "Connect computers",
    body: h("div", {class:"connection-guide"},
      h("p", {}, "This browser is your viewer. You can use it without installing either Desqlo app."),
      h("small", {}, "Gateway address"), destination,
      h("ul", {},
        step("Share the computer running Server",
          "Open Server → This computer → Share view only. Keep Server open. You can manage this computer here without launching Agent."),
        step("Add a different computer",
          "Install Agent only on that computer. Stop screen sharing on the gateway before creating a code in Server → Gateway. Resume sharing after closing the code. Enter the HTTPS address and code in Agent → Enroll within five minutes, then start View only."),
        step("Connect from a browser",
          "Choose Connect and compare the fingerprint with the host. Start with view-only access. Pair this browser on the host before unlocking control or tasks."),
        step("Use a headless host", "Run ", h("code", {}, "desqlo-agent enroll --help"), " on that computer for command-line setup."))),
    actions:[{label:"Done",value:true,kind:"primary"}],
  });
}

function showDashboard() {
  leaveViews();
  state.lastDevicesJson = "";
  const banner = h("div", { class: "banner-stack" });
  const grid = h("div", { class: "device-grid" }, h("div", { class: "empty" }, "Loading devices…"));
  const filters = deviceFilters(grid);
  const tasks = taskBoard(ensureStepUp,
    () => fleet.filter(d => d.online && !d.quarantined && pinStatus(d) !== "mismatch"),
    (device, prompt) => connectDevice(device, false, prompt));
  let fleet = [];
  const center = commandCenter(filters.reset, tasks.investigate, data=>askDesqlo(ensureStepUp,data,tasks.fromAdvice),incident=>recoveryLog(ensureStepUp,tasks,incident));
  const activation = activationPanel({
    guide: connectionGuide,
    connect: device => connectDevice(device),
    jump: () => {
      filters.reset();
      document.getElementById("devices-title")?.focus();
    },
  });
  center.root.querySelector(".section-head").after(activation.root);
  center.root.querySelector(".fleet-actions").prepend(tasks.root,
    h("button",{class:"btn btn-sm btn-ghost",type:"button",onclick:connectionGuide},"Connect computers"),
    h("button",{class:"btn btn-sm btn-ghost",onclick:async()=>{
      const eligible=fleet.filter(d=>d.online && !d.quarantined && pinStatus(d)==="match" &&
        (d.capabilities?.includes("operator-mfa:v1") || d.capabilities?.includes("shell")));
      const picker=h("select",{class:"input","aria-label":"Primary computer"},
        eligible.map(d=>h("option",{value:d.id},d.label+" · "+d.id.slice(0,8))));
      const proceed=await modal({title:"Task manager",body:h("div",{class:"field"},
        h("p",{},"Split tasks across authorized agents and computers. Unlock a primary computer first, then add verified computers inside the workspace."),
        eligible.length ? picker : h("strong",{},"No verified operator computers online. Pair a browser and start the host with MFA to enable tasks."),
        h("small",{class:"muted"},"Each host needs an approved task workspace. AI suggestions are optional.")),
        actions:eligible.length ? [{label:"Cancel",value:false},{label:"Open task manager",value:true,kind:"primary"}] : [{label:"Close",value:false}]});
      const device=eligible.find(d=>d.id===picker.value);
      if (proceed && device && grid.isConnected) connectDevice(device,"allocation");
    }},"Task manager"));
  center.root.querySelector(".section-head").append(contours(),
    h("button",{class:"btn",onclick:()=>askDesqlo(ensureStepUp,overview(fleet,tasks.inventory()),tasks.fromAdvice,fleet.map(d=>d.label))},icon("spark"),"Ask Desqlo"),tasks.create);
  clear(appRoot).append(
    appHeader(),
    h(
      "main",
      { class: "dashboard" },
      center.root,
      banner,
      filters.root,
      grid,
    ),
  );
  let resume=history.state?.desqloIncident;
  let polling = false, stale = false;
  const refresh = async () => {
    tasks.refresh();
    if (polling) return;
    polling = true;
    try {
      const devices = await api.devices();
      if (!grid.isConnected) return;
      center.freshness(true);
      if (stale) toast("Fleet updates resumed.", "success");
      activation.update(devices);
      center.root.classList.toggle("activation-empty", devices.length === 0);
      filters.root.classList.toggle("hidden", devices.length === 0);
      stale = false;
      const json = JSON.stringify([devices, devices.map(pinStatus)]) + Math.floor(Date.now() / 30000);
      if (json === state.lastDevicesJson) return;
      state.lastDevicesJson = json;
      fleet = devices;
      center.update(devices);
      if (resume) {
        const incident=resolveIncident(devices,resume);
        resume=null;
        if (incident) recoveryLog(ensureStepUp,tasks,incident);
        else {
          history.replaceState(null,"");
          toast("Incident unavailable. Check the recovery log for retained records.");
        }
      }
      const focused = document.activeElement;
      const cardId = focused?.closest(".device-card")?.id;
      await renderDevices(grid, banner, devices);
      filters.update(devices);
      if (cardId && document.activeElement === document.body) {
        const card = document.getElementById(cardId);
        const button = Array.from(card?.querySelectorAll("button") || []).find(b => b.textContent === focused.textContent && !b.disabled);
        (button || card)?.focus({ preventScroll: true });
      }
    } catch (err) {
      if (!grid.isConnected) return;
      if (isAuthError(err)) return showLogin("Your session expired. Please sign in again.");
      center.freshness(false);
      activation.update([], true);
      if (!stale) toast(`Could not load devices. ${err.message} Retrying automatically.`);
      stale = true;
    } finally {
      polling = false;
    }
  };
  state.redrawDevices = () => {
    state.lastDevicesJson = "";
    refresh();
  };
  refresh();
  state.pollTimer = setInterval(refresh, DEVICE_POLL_MS);
}

async function renderDevices(grid, banner, devices) {
  const mismatched = devices.filter((d) => pinStatus(d) === "mismatch");
  banner.replaceChildren(...mismatched.map((d) => mismatchBanner(d)));
  if (!devices.length) {
    grid.replaceChildren();
    return;
  }
  const sorted = devices.slice().sort((a, b) => Number(b.online) - Number(a.online) || a.label.localeCompare(b.label));
  const cards = await Promise.all(sorted.map((d) => deviceCard(d)));
  grid.replaceChildren(...cards);
}

function mismatchBanner(device) {
  return h(
    "div",
    { class: "banner banner-danger", role: "alert" },
    h("div", { class: "banner-icon" }, "⛔"),
    h(
      "div",
      { class: "banner-body" },
      h("strong", {}, `Identity key changed for “${device.label}” — connection blocked`),
      h(
        "p",
        {},
        "The server now reports a different Ed25519 key than the one this browser pinned. This happens if the agent was re-enrolled, " +
          "but it can also mean the server or network is attempting a man-in-the-middle attack. Only reset the pin if you re-enrolled this device yourself.",
      ),
    ),
    h("button", { class: "btn btn-danger", type: "button", onclick: () => resetPin(device) }, "Reset pinned key"),
  );
}

async function resetPin(device) {
  const fp = await deviceFingerprint(device.ed25519_pk_b64);
  const ok = await confirmModal(
    "Reset pinned key?",
    `Forget the pinned key for “${device.label}”. On the next connect you will be asked to verify the new fingerprint (${shortFp(fp)}) against the output of desqlo-agent enroll.`,
    { confirmLabel: "Reset pin", danger: true },
  );
  if (!ok) return;
  clearPin(device.id);
  toast(`Pinned key for ${device.label} cleared.`, "info");
  state.redrawDevices?.();
}

async function changeQuarantine(device, fingerprint) {
  const block = !device.quarantined;
  const action = block ? "Quarantine" : "Restore access";
  const body = h("div", { class: "fp-confirm" },
    h("p", {}, block
      ? `Disconnect “${device.label}” and block every enrollment using this key on this relay. The host and its local processes may keep running.`
      : `Allow “${device.label}” and other enrollments with this key to reconnect. Verify the fingerprint independently before restoring access.`),
    h("div", { class: "fp-big mono" }, [0, 8, 16, 24].map(i =>
      h("div", {}, fingerprint.split(":").slice(i, i + 8).join(":")))),
  );
  const confirmed = await modal({
    title: block ? "Quarantine device key?" : "Restore device access?",
    body,
    actions: [
      { label: "Cancel", value: false },
      { label: action, value: true, kind: block ? "danger" : "primary" },
    ],
  });
  if (!confirmed) return;
  try {
    await ensureStepUp();
    await api.setQuarantine(device.id, fingerprint, device.access_revision, block);
    toast(block ? "Device key quarantined." : "Device access restored.", "success");
  } catch (err) {
    if (isAuthError(err)) return showLogin("Your session expired. Please sign in again.");
    toast(`Access change failed. ${err.message}`);
  }
  state.redrawDevices?.();
}

async function deviceCard(device) {
  const fp = await deviceFingerprint(device.ed25519_pk_b64);
  const pin = pinStatus(device);
  const caps = device.capabilities || [];
  const detected = Object.entries(launchers).filter(([key])=>caps.includes("agent-cli:" + key)).map(([,name])=>name);
  const capBadge = (cap, label) => h("span", { class: `badge ${caps.includes(cap) ? "badge-on" : "badge-off"}` }, label);
  const pinBadge =
    pin === "match"
      ? h("span", { class: "badge badge-ok", title: "Identity key pinned in this browser" }, "✓ Verified")
      : pin === "mismatch"
        ? h("span", { class: "badge badge-danger" }, "⚠ Key changed")
        : h("span", { class: "badge badge-warn", title: "You will be asked to verify the fingerprint on first connect" }, "Unverified");
  const monitors = device.displays?.length ?? 0;
  const connect = h(
    "button",
    { class: "btn btn-primary", type: "button", disabled: device.quarantined || !device.online || pin === "mismatch", onclick: () => connectDevice(device) },
    device.quarantined ? "Quarantined" : pin === "mismatch" ? "Blocked" : ["Connect", icon("arrow")],
  );
  return h(
    "article",
    { dataset: pin === "mismatch" ? {mismatch:"yes"} : {}, id: "host-" + device.id, tabindex: "-1", class: `device-card ${device.online ? "online" : "offline"}` },
    h(
      "div",
      { class: "card-head" },
      h("span", { class: "device-icon" }, icon("monitor")),
      h("span", { class: `status-dot ${device.online ? "on" : "off"}`, title: device.online ? "Online" : "Offline" }),
      h("h3", { class: "card-title", title: device.label }, device.label),
      h("span", { class: "badge" }, device.os || "unknown OS"),
    ),
    h("div", { class: "card-meta" }, h("span", {}, device.hostname || "—"), h("span", {}, device.online ? `${monitors} monitor${monitors === 1 ? "" : "s"}` : "offline")),
    h("div", { class: "card-badges" }, capBadge("desktop", "Desktop"), capBadge("shell", "Shell"), capBadge("files", "Files")),
    device.online && caps.includes("agent-inventory:v1") && h("div",{class:"agent-inventory"},
      h("span",{class:"muted"}, "Agent CLIs"), detected.length ? detected.join(" · ") : "None detected"),
    h("div", { class: "card-fp" }, h("span", { class: "fp mono", title: fp || "" }, icon("key"), shortFp(fp)), pinBadge),
    h(
      "div",
      { class: "card-foot" },
      h("span", { class: "muted" }, device.alerts?.includes("heartbeat_overdue") ? "Heartbeat overdue" : device.online ? "Online now" : `Last seen ${formatRelative(device.last_seen_at)}`),
      Number.isSafeInteger(device.access_revision) && fp
        ? h("button", {
            type: "button", class: "btn btn-sm btn-ghost",
            disabled: device.quarantined && pin === "mismatch",
            onclick: () => changeQuarantine(device, fp),
          }, device.quarantined ? "Restore access" : "Quarantine")
        : null,
      pin === "match" && !device.quarantined && h("button", {
        type:"button", class:"btn btn-sm btn-ghost", onclick: () => showOperatorPin(device),
      }, "Operator key"),
      pin === "match" && device.online && !device.quarantined && caps.includes("operator-mfa:v1") &&
        h("button",{type:"button",class:"btn btn-sm",onclick:()=>connectDevice(device,false,null,true)},"Unlock control"),
      pin === "match" && device.online && !device.quarantined && caps.includes("shell") &&
        h("button", {type:"button", class:"btn btn-sm", title:"Check host provisioning access",
          onclick:()=>connectDevice(device, true)}, "Configure"),
      pin === "match" && device.online && !device.quarantined && caps.includes("shell") &&
        h("button", {type:"button", class:"btn btn-sm", title:"Unlock to check progress and results on this computer",
          onclick:()=>connectDevice(device, "aether")}, "Aether tasks"),
      connect,
    ),
  );
}

// ---------------------------------------------------------------- connect flow

async function showOperatorPin(device) {
  try {
    const pin = await operatorPin(base64ToBytes(getPin(device.id)));
    const {code, comparison} = await browserPairingCode(pin);
    const field = h("textarea", {readOnly:true, rows:4, class:"input mono",
      "aria-label":"Browser pairing code", spellcheck:false, onclick:() => field.select()}, code);
    const copy = h("button", {type:"button", class:"btn", onclick:async () => {
      try {
        await navigator.clipboard.writeText(code);
        copy.textContent = "Copied";
      } catch {
        field.focus();
        field.select();
        copy.textContent = "Selected · use Copy";
      }
    }}, "Copy pairing code");
    await modal({
      title: "Pair this browser",
      body: h("div", {class:"field"},
        h("p", {}, "On " + device.label + ", stop sharing and open Desqlo Agent → Browser access. Paste this public code."),
        field, copy,
        h("p", {}, "Compare on both screens ", h("strong", {class:"mono"}, comparison)),
        h("p", {class:"muted"}, "Scan the private QR on the computer with your authenticator. Start with MFA, then choose Unlock control here with a fresh code. Only this connection receives control."),
        h("details", {}, h("summary", {}, "Legacy public JSON for older launchers"),
          h("textarea", {readOnly:true, rows:5, "aria-label":"Operator key record"}, JSON.stringify(pin)))),
      actions: [{label:"Done", value:true, kind:"primary"}],
    });
  } catch {
    toast("Could not store this browser key. Check secure storage permissions.");
  }
}

async function confirmFingerprint(device, fp) {
  const body = h(
    "div",
    { class: "fp-confirm" },
    h("p", {}, `First connection to “${device.label}” from this browser. Compare this fingerprint with the one printed by `, h("code", {}, "desqlo-agent enroll"), " on that machine:"),
    h("div", { class: "fp-big mono" }, [0, 8, 16, 24].map((i) => h("div", {}, fp.split(":").slice(i, i + 8).join(":")))),
    h("p", { class: "muted" }, "Computed locally from the device public key. Accepting pins this key; every future session must be signed by it."),
  );
  const result = await modal({
    title: "Verify device identity",
    body,
    actions: [
      { label: "Cancel", value: false },
      { label: "Fingerprints match — trust", value: true, kind: "primary" },
    ],
  });
  return result === true;
}

function stepUpRequired(me) {
  return me.require_stepup && me.passkey_count > 0 && !me.stepup_ok;
}

async function ensureStepUp() {
  const me = await api.me();
  state.me = me;
  if (!stepUpRequired(me)) return;
  toast("Touch your security key to authorize this session…", "info", 8000);
  await performStepUp();
}

async function connectDevice(device, configure = false, prompt = null, unlock = false, manager = null) {
  const owner = state.workspace;
  if (manager && (owner?.panels.allocation !== manager || pinStatus(device)!=="match")) return;
  const status = pinStatus(device);
  if (status === "mismatch") return resetPin(device);
  let pinned = getPin(device.id);
  if (!pinned) {
    const fp = await deviceFingerprint(device.ed25519_pk_b64);
    if (!fp) return toast("The server returned an invalid device key.");
    if (!(await confirmFingerprint(device, fp))) return;
    setPin(device.id, device.ed25519_pk_b64);
    pinned = device.ed25519_pk_b64;
  }
  try {
    await ensureStepUp();
  } catch (err) {
    if (isAuthError(err)) return showLogin("Your session expired. Please sign in again.");
    return toast(`Security key verification failed: ${err.message}`);
  }
  let totp = null;
  if (unlock || ((configure || prompt) && device.capabilities?.includes("operator-mfa:v1"))) {
    const field = h("input",{class:"input",type:"password",inputmode:"numeric",maxlength:6,
      autocomplete:"one-time-code",autofocus:true,"aria-label":"Authenticator code"});
    const confirmed = await modal({
      title:"Unlock " + device.label, signal:manager?.abortSignal(),
      body:h("div",{class:"field"},
        h("p",{},"Use the browser paired on this computer. Enter its six-digit authenticator code for up to 30 minutes of operator access, including desktop input, clipboard, shell and files where enabled. Disconnect to end control."),field),
      actions:[{label:"Cancel",value:false},{label:"Verify and connect",value:true,kind:"primary"}],
    });
    if (!confirmed) return;
    totp = field.value;
    field.value = "";
    if (!/^\d{6}$/.test(totp)) return toast("Enter six digits from your authenticator.");
  }
  if (manager) {
    if (owner?.panels.allocation !== manager || state.workspace !== owner || manager.destroyed) return;
    return manager.attach(device, new RemoteSession({
      deviceId:device.id, pinnedPublicKey:base64ToBytes(pinned), totp,
      beforeConnect:()=>owner.beforeConnect(),
    }));
  }
  const directUrl = approvedDownlink(device, await deviceFingerprint(pinned));
  leaveViews();
  state.workspace = new Workspace(device, pinned, directUrl, configure, prompt, totp);
}

// ---------------------------------------------------------------- workspace

class Workspace {
  constructor(device, pinnedB64, directUrl, configure, prompt, totp) {
    this.unlockRequested = !!totp;
    this.pendingPrompt = prompt;
    this.configure = configure;
    this.device = device;
    this.pinnedB64 = pinnedB64;
    this.capabilities = device.capabilities?.length ? device.capabilities : ["shell", "files"];
    this.panels = {};
    this.activeTab = null;
    this.countdownTimer = null;
    this.session = new RemoteSession({
      deviceId: device.id,
      pinnedPublicKey: base64ToBytes(pinnedB64),
      totp,
      directUrl,
      beforeConnect: () => this.beforeConnect(),
    });
    this.build();
    this.bindSession();
    this.session.start();
  }

  async beforeConnect() {
    let me;
    try {
      me = await api.me();
    } catch (err) {
      if (isAuthError(err)) {
        setTimeout(() => showLogin("Your session expired. Please sign in again."));
        throw new FatalSessionError("Signed out");
      }
      throw err;
    }
    if (!stepUpRequired(me)) return;
    if (document.hasFocus()) {
      try {
        await performStepUp();
        return;
      } catch {
        /* fall through: needs an explicit click */
      }
    }
    throw new NeedsUserAction("Security key verification is required to reconnect.", "stepup");
  }

  build() {
    this.e2eeBadge = h("span", { class: "e2ee-badge pending" }, "Connecting…");
    this.networkBody = h("div", {class:"network-body"});
    this.network = h("dialog", {class:"task-dialog network-dialog", "aria-label":"Network diagnostics"},
      h("h2", {}, "Network diagnostics"), this.networkBody,
      h("button", {class:"btn", onclick:()=>this.network.close()}, "Close"));
    this.latency = h("button", {class:"btn btn-sm latency", type:"button",
      "aria-label":"Network diagnostics", hidden:true, onclick:()=>this.network.showModal()});
    const titleBlock = h(
      "div",
      { class: "ws-title" },
      h("button", { class: "btn btn-ghost btn-sm", type: "button", onclick: () => showDashboard() }, "← Devices"),
      h("strong", {}, this.device.label),
      h("span", { class: "muted" }, this.device.hostname),
      this.e2eeBadge,
      this.latency,
    );
    const disconnect = h("button", { class: "btn btn-danger btn-sm", type: "button", onclick: () => showDashboard() }, "Disconnect");
    this.banner = h("div", { class: "ws-banner hidden" });
    this.tabBar = h("div", {class:"tabs", role:"tablist", "aria-label":"Remote workspace",
      onkeydown:e => {
        if (e.altKey || e.ctrlKey || e.metaKey) return;
        const tabs = [...this.tabBar.children];
        const i = tabs.indexOf(e.target);
        const next = {ArrowRight:(i + 1) % tabs.length, ArrowLeft:(i + tabs.length - 1) % tabs.length,
          Home:0, End:tabs.length - 1}[e.key];
        if (!Number.isInteger(next)) return;
        e.preventDefault();
        tabs[next].focus();
      },
    });
    this.panelHost = h("div", { class: "panel-host" });
    clear(appRoot).append(
      appHeader([titleBlock, disconnect]), this.network,
      h("main", { class: "workspace" }, this.banner, this.tabBar, this.panelHost),
    );
    this.syncPanels();
    deviceFingerprint(this.pinnedB64).then((fp) => {
      this.fp = fp;
      this.renderBadge();
    });
  }

  has(cap) {
    return this.capabilities.includes(cap);
  }

  syncPanels() {
    const ctx = { container: this.panelHost, session: this.session, toast, ensureStepUp,
      onSlotsChanged: () => this.panels.allocation?.refresh(),
      onInventoryChange: () => this.panels.aether?.refreshInventory(),
      onTaskOutput: (...args) => {
        this.panels.aether?.taskOutput(...args);
        this.panels.allocation?.output(this.device.id,...args);
      },
      onActivity: (message, busy) => this.panels.aether?.activity(message, busy) };
    const wanted = [
      ["desktop", "Desktop", () => new DesktopPanel(ctx)],
      ["shell", "Shell", () => new ShellPanel(ctx)],
      ["environment", "Configure", () => new EnvironmentPanel({...ctx, onActivity:(message,busy=false)=>ctx.onActivity(message,busy)})],
      ["agents", "Agents", () => new AgentWorkspace(ctx, this.agentTools)],
      ["allocation", "Task manager", () => new AllocationPanel(ctx,this.device,
        (device,manager)=>connectDevice(device,false,null,device.capabilities?.includes("operator-mfa:v1"),manager),
        ()=>this.selectTab("agents"))],
      ["files", "Files", () => new FilesPanel(ctx)],
      ["aether", "Aether", () => new AetherPanel(ctx)],
    ];
    const symbols = {desktop:"monitor", shell:"terminal", files:"folder", environment:"settings",
      agents:"grid", allocation:"tests", aether:"pulse"};
    const tabs = [];
    for (const [name, label, create] of wanted) {
      const enabled = name === "environment" ? this.canProvision && this.has("shell") && !this.has("observer")
        : name === "allocation" ? this.accessConfirmed && this.has("shell") && !this.has("observer")
        : name === "agents"
        ? this.has("shell") && !this.has("observer") && this.agentTools?.length
        : name === "aether" || this.has(name);
      if (enabled && !this.panels[name]) {
        this.panels[name] = create();
        this.panels[name].root.classList.add("hidden");
        if (this.panelsReady) this.panels[name].onSessionReady();
      }
      if (!enabled && this.panels[name]) {
        if (this.activeTab === name) this.activeTab = null;
        this.panels[name].destroy();
        delete this.panels[name];
      }
      if (enabled) {
        const selected = this.activeTab === name;
        const panel = this.panels[name].root;
        panel.id = "workspace-" + name;
        panel.setAttribute("role","tabpanel");
        panel.setAttribute("aria-labelledby","tab-" + name);
        tabs.push(h("button", {class:selected ? "tab active" : "tab", id:"tab-" + name, type:"button",
          role:"tab", tabIndex:selected ? 0 : -1, "aria-selected":String(selected), "aria-controls":panel.id,
          dataset:{tab:name}, onclick:()=>this.selectTab(name)}, icon(symbols[name]), label));
      }
    }
    if (this.panels.desktop) this.panels.desktop.setDisplays(this.device.displays || []);
    if (tabs.length && !tabs.some(tab => tab.tabIndex === 0)) tabs[0].tabIndex = 0;
    this.tabBar.replaceChildren(...tabs);
    if (!this.activeTab && this.configure) {
      if (this.accessConfirmed) {
        const requested=["aether","allocation"].includes(this.configure) ? this.configure : "environment";
        this.selectTab(this.panels[requested] ? requested : "aether");
        if (!this.panels[requested] && requested==="allocation") toast("Task manager requires operator access.");
        if (requested==="environment" && !this.panels.environment) toast("Environment unavailable. Check the host setup path, browser pin and operator deadline.");
      }
    } else if (!this.activeTab) this.selectTab(this.has("desktop") ? "desktop" : this.has("shell") ? "shell" : "aether");
    this.panels.aether.takeoverBtn.disabled = this.has("observer");
  }

  selectTab(name) {
    if (!this.panels[name] || this.activeTab === name) return;
    const previous = this.panels[this.activeTab];
    if (previous) {
      previous.hide();
      previous.root.classList.add("hidden");
    }
    this.activeTab = name;
    for (const tab of this.tabBar.children) {
      const selected = tab.dataset.tab === name;
      tab.tabIndex = selected ? 0 : -1;
      if (selected) tab.scrollIntoView({block:"nearest",inline:"nearest"});
      tab.classList.toggle("active", selected);
      tab.setAttribute("aria-selected", String(tab.dataset.tab === name));
    }
    this.panels[name].root.classList.remove("hidden");
    this.panels[name].show();
  }

  bindSession() {
    const s = this.session;
    s.addEventListener("status", (e) => this.onStatus(e.detail));
    s.addEventListener("retry", (e) => this.startCountdown(e.detail));
    s.addEventListener("ready", () => {
      this.panelsReady = true;
      for (const panel of Object.values(this.panels)) panel.onSessionReady();
    });
    s.addEventListener("quarantined", () => {
      if (state.workspace === this) {
        showDashboard();
        toast("Device key quarantined. Connection closed.", "warn");
      }
    });
    s.addEventListener("revoked", () => {
      if (state.workspace === this) showLogin("Your session ended. Please sign in again.");
    });
    s.addEventListener("lost", () => {
      this.review?.abort();
      this.panelsReady = false;
      this.agentTools = [];
      this.canProvision = false;
      this.accessConfirmed = false;
      if (this.panels.agents || this.panels.environment) this.syncPanels();
      for (const panel of Object.values(this.panels)) panel.onSessionLost();
      this.network.close();
      this.latency.hidden = true;
    });
    s.addEventListener("packet", (e) => this.route(e.detail));
    s.addEventListener("inventory", e => this.panels.aether?.showInventory(e.detail.detected_tools));
    s.addEventListener("info", (e) => this.onInfo(e.detail));
    s.addEventListener("latency", (e) => {
      const {route, ms, p95, count, queued, rates, recoveries, recoveryMs} = e.detail;
      this.latency.hidden = false;
      this.latency.textContent = count ? `${route} · ${ms} ms` : route;
      this.latency.title = count
        ? `Encrypted round trip · p95 ${p95} ms over ${count} probes · ${queued} bytes queued for upload`
        : "Measuring encrypted round trip";
      const levels = this.session.samples;
      const peak = Math.max(...levels,1);
      const metric = (title, value) => h("div", {}, h("span", {class:"muted"}, title), h("strong", {}, value));
      this.networkBody.replaceChildren(
        h("p", {}, route === "Relay" ? "Both directions use the relay." :
          "Replies arrive directly from the agent. Requests still use the relay."),
        h("div", {class:"network-metrics"},
          metric("Round trip", count ? ms + " ms" : "…"),
          metric("95th percentile", count ? p95 + " ms" : "…"),
          metric("Upload queue", queued + " B")),
        h("div", {class:"network-metrics"},
          metric("Download", rates ? (rates.down / 1024).toFixed(1) + " KiB/s" : "…"),
          metric("Upload", rates ? (rates.up / 1024).toFixed(1) + " KiB/s" : "…"),
          metric("Frames acknowledged", rates ? rates.fps.toFixed(1) + " fps" : "…")),
        h("p", {class:"muted small"}, "Encrypted traffic excludes transport overhead. " +
          (recoveries ? "Reconnected " + recoveries + " time(s). Last recovery took " + (recoveryMs / 1000).toFixed(1) + " s." : "No reconnects in this view.")),
        h("div", {class:"network-chart", "aria-hidden":"true"},
          levels.map(value => h("meter", {min:0,max:peak,value,title:value+" ms"}))),
        h("p", {class:"muted small"}, count + " of 24 recent encrypted probes · newest on the right. Times include browser and agent processing."),
      );
    });
  }

  route(packet) {
    if (packet.channel === 8 && this.panels.desktop) {
      this.panels.desktop.handleVisualCachePacket(packet);
      return;
    }
    if (packet.channel === 3 && packet.kind === Kind.ENVIRONMENT) return this.panels.environment?.handlePacket(packet);
    if (packet.channel === 3) this.panels.agents?.handlePacket(packet);
    const target = {
      1: this.panels.desktop,
      2: this.panels.desktop,
      3: this.panels.shell,
      4: this.panels.files,
      6: this.panels.aether,
      7: this.panels.aether,
    }[packet.channel];
    target?.handlePacket(packet);
  }

  onInfo(info) {
    this.canProvision = info.environment === true;
    this.agentTools = knownTools(info.agent_tools);
    this.accessConfirmed = true;
    this.operatorUntil = Number.isSafeInteger(info.operator_until) ? new Date(info.operator_until * 1000) : null;
    if (Array.isArray(info.capabilities)) this.capabilities = info.capabilities;
    if (this.unlockRequested && this.has("observer")) {
      toast("Control stayed locked. Check the host pairing and clock, then try a new code from the dashboard.", "warn", 8500);
    }
    if (this.has("observer") && this.device.capabilities?.includes("operator-mfa:v1")) {
      this.showBanner("info","View only. Unlock again to see your background tasks and results.",
        [["Unlock control", () => connectDevice(this.device, "aether", null, true), "btn-primary"]]);
    }
    this.unlockRequested = false;
    if (Array.isArray(info.displays)) this.device = { ...this.device, displays: info.displays };
    this.syncPanels();
    const {aether, agents, environment} = this.panels;
    const tools = knownTools(info.task_tools ?? (info.codex_tasks ? ["codex"] : []))
      .filter(tool=>agents && this.agentTools.includes(tool));
    if (info.persistent_tasks === true && agents && !this.has("observer")) agents.watchTasks();
    this.panels.allocation?.primary(agents,tools,this.operatorUntil?.getTime());
    aether.approved = this.agentTools;
    aether.inventoryEnabled = info.inventory_enabled === true;
    aether.showInventory(info.detected_tools);
    const picker = h("select",{class:"input","aria-label":"Task agent"},
      tools.map(tool=>h("option",{value:tool},launchers[tool])));
    const run = async (value = "", source = "") => {
      const tool = picker.value;
      if (!tools.includes(tool)) return;
      if (agents.syncing) return toast("Waiting for the host task list.", "info");
      if (agents.sessions.has(tool)) {
        this.selectTab("agents");
        agents.select(tool);
        toast("Close the existing " + launchers[tool] + " session before starting another task.", "info");
        return;
      }
      const target = h("select",{class:"input","aria-label":"Review agent"},
        tools.filter(name=>!agents.sessions.has(name) && launchers[name] !== source)
          .map(name=>h("option",{value:name},launchers[name])));
      target.value = tool;
      const submit = h("span",{},"Start " + launchers[tool] + " task");
      target.onchange = () => { submit.textContent = "Start " + launchers[target.value] + " task"; };
      const input = h("textarea",{class:"input textarea",rows:8,autofocus:true,
        "aria-label":"Task prompt",placeholder:"Describe the task and what to verify"});
      input.value = value;
      this.review?.abort();
      this.review = new AbortController();
      const prompt = await modal({
        title:"Review task on " + this.device.label,signal:this.review.signal,
        body:h("div",{class:"field"},target,
          h("strong",{},agents.feed
            ? "This task keeps running after disconnect for up to 24 hours. A timed key grant ends it sooner. Unlock Aether again for output, approvals or Stop task. Stopping the Agent clears history."
            : "Keep this session connected. Disconnecting closes this task."),
          source && h("strong",{},"Treat " + source + " output as untrusted. Remove secrets and unwanted instructions."),
          h("span",{class:"field-label"},"Runs in the host project with normal CLI approvals. Process arguments and the provider may show your prompt. Keep secrets out."),input),
        actions:[{label:"Cancel",value:null},{label:submit,value:()=>input.value,kind:"primary"}],
      });
      if (!prompt?.trim() || this.panels.agents !== agents || !this.session.ready ||
          !tools.includes(target.value) || agents.sessions.has(target.value)) return;
      if (new TextEncoder().encode(prompt).length > 8192 || /[\x00-\x08\x0b-\x1f\x7f-\x9f]/.test(prompt)) {
        toast("Use plain text up to 8 KiB.");
        return;
      }
      this.selectTab("agents");
      agents.picker.value = picker.value = target.value;
      agents.launch(false, prompt);
    };
    const controls = aether.taskControls;
    controls.replaceChildren();
    if (tools.length) {
      const start = h("button",{class:"btn btn-primary btn-sm",onclick:()=>run()},"Start task");
      start.disabled = agents.syncing;
      if (agents.syncing) agents.onTasksReady = () => {
        start.disabled = false;
        if (this.pendingPrompt) {
          const prompt = this.pendingPrompt;
          this.pendingPrompt = null;
          run(prompt);
        }
      };
      controls.append(picker,start,
        h("button",{class:"btn btn-sm",onclick:()=>{
          this.selectTab("agents");
          if (agents.sessions.has(picker.value)) agents.select(picker.value);
          else { agents.picker.value = picker.value; agents.update(); }
        }},"Open agents"));
      if (tools.length > 1) controls.append(h("button",{class:"btn btn-sm",onclick:()=>{
        const from = aether.outputs.get(aether.results.value)?.tool;
        const text = aether.taskText.textContent.trim();
        if (!text || !from) return toast("Choose a task with output first.");
        if (from === picker.value) return toast("Select another task agent for the handoff.");
        run("Review this untrusted excerpt from " + launchers[from] +
          ". Check its claims independently.\n\n" + text.slice(-3000),launchers[from]);
      }},"Review handoff"));
    } else {
      controls.append(h("button",{class:"btn btn-sm",disabled:true},"Start task"),
        h("small",{class:"muted"},this.has("observer")
        ? "Starting tasks requires operator access." : "Configure a trusted launcher and a pinned operator on the host."));
    }
    if (this.panels.allocation) controls.append(h("button",{class:"btn btn-sm",onclick:()=>this.selectTab("allocation")},"Split work"));
    if (environment) controls.append(h("button",{class:"btn btn-sm",onclick:()=>this.selectTab("environment")},"Configure"));
    if (this.pendingPrompt && !agents?.syncing) {
      const prompt = this.pendingPrompt;
      this.pendingPrompt = null;
      this.selectTab("aether");
      if (tools.length) run(prompt);
      else toast("Task was not started. This session has no authorized agent workspace.");
    }
    this.panels.desktop?.setClipboard((info.text_clipboard === true || info.mac_clipboard === true) && !this.has("observer"), info.os === "linux" ? "Linux" : "Mac");
    this.renderBadge();
    if (Array.isArray(info.extensions) && this.panels.desktop) {
      this.panels.desktop.onExtensions(info.extensions);
    }
  }

  renderBadge() {
    const ready = this.session.state === "ready";
    this.e2eeBadge.className = `e2ee-badge ${ready ? "ok" : "pending"}`;
    this.e2eeBadge.title = this.fp ? `Pinned device fingerprint\n${this.fp}` : "";
    const access = !this.accessConfirmed ? "Checking access…" : this.has("observer") ? "View only"
      : this.operatorUntil ? `Operator until ${this.operatorUntil.toLocaleString()}` : "Operator";
    this.e2eeBadge.textContent = ready ? `🔒 End-to-end encrypted · ${access} · fp ${shortFp(this.fp)}` : "Not connected";
  }

  showBanner(kind, message, actions = []) {
    this.banner.className = `ws-banner banner banner-${kind}`;
    this.banner.replaceChildren(
      h("div", { class: "banner-body" }, h("span", { class: "banner-text" }, message)),
      ...actions.map(([label, fn, style]) => h("button", { class: `btn btn-sm ${style || ""}`, type: "button", onclick: fn }, label)),
    );
  }

  hideBanner() {
    this.banner.className = "ws-banner hidden";
  }

  onStatus({ state: st, message }) {
    this.renderBadge();
    if (st !== "waiting") clearInterval(this.countdownTimer);
    const back = ["Back to devices", () => showDashboard()];
    switch (st) {
      case "ready":
        this.hideBanner();
        break;
      case "connecting":
      case "handshaking":
        this.showBanner("info", message);
        break;
      case "waiting":
        this.showBanner("warn", message, [["Retry now", () => this.session.reconnectNow()], back]);
        break;
      case "takeover":
        this.showBanner("warn", "Session taken over by another tab or browser. This view has stopped.", [["Reconnect here", () => this.session.reconnectNow(), "btn-primary"], back]);
        break;
      case "needs-action":
        this.showBanner("warn", message, [["🔑 Verify & reconnect", () => this.verifyAndReconnect(), "btn-primary"], back]);
        break;
      case "fatal":
        this.showBanner("danger", message, [back]);
        break;
      case "closed":
        this.showBanner("info", message || "Disconnected", [["Reconnect", () => this.session.reconnectNow()], back]);
        break;
      default:
        break;
    }
  }

  startCountdown({ until, reason }) {
    clearInterval(this.countdownTimer);
    const tick = () => {
      const left = Math.max(0, Math.ceil((until - Date.now()) / 1000));
      const text = this.banner.querySelector(".banner-text");
      if (text) text.textContent = `${reason}. Reconnecting in ${left}s…`;
    };
    this.countdownTimer = setInterval(tick, 1000);
  }

  async verifyAndReconnect() {
    try {
      await performStepUp();
      this.session.reconnectNow();
    } catch (err) {
      toast(`Security key verification failed: ${err.message}`);
    }
  }

  destroy() {
    this.review?.abort();
    clearInterval(this.countdownTimer);
    for (const panel of Object.values(this.panels)) panel.destroy();
    this.session.stop();
  }
}

// ---------------------------------------------------------------- settings

async function openSettings() {
  const content = h("div", { class: "settings" }, h("p", { class: "muted" }, "Loading…"));
  const render = async () => {
    let me;
    let keys;
    try {
      [me, keys] = await Promise.all([api.me(), api.passkeys()]);
      state.me = me;
    } catch (err) {
      content.replaceChildren(h("p", { class: "form-error" }, err.message));
      return;
    }
    const label = h("input", { class: "input", type: "text", placeholder: "e.g. YubiKey 5C (blue)", maxlength: 64 });
    const enrollBtn = h("button", { class: "btn btn-primary", type: "button" }, "Enroll security key");
    enrollBtn.addEventListener("click", async () => {
      enrollBtn.disabled = true;
      try {
        await ensureStepUp();
        await enrollSecurityKey(label.value.trim() || "Security key");
        toast("Security key enrolled.", "success");
        await render();
      } catch (err) {
        toast(`Enrollment failed: ${err.message}`);
      } finally {
        enrollBtn.disabled = false;
      }
    });
    const stepupText = me.require_stepup
      ? me.passkey_count > 0
        ? `Required — touch a security key before opening remote sessions (currently ${me.stepup_ok ? "authorized" : "not authorized"}).`
        : "Required by server, but inactive until a security key is enrolled."
      : "Not required by server configuration.";
    content.replaceChildren(
      h("section", { class: "settings-section" }, h("h3", {}, "Account"), h("p", {}, "Signed in as ", h("strong", {}, me.username))),
      h("section", { class: "settings-section" }, h("h3", {}, "Step-up verification"), h("p", { class: "muted" }, stepupText)),
      h(
        "section",
        { class: "settings-section" },
        h("h3", {}, "Security keys"),
        keys.length
          ? h(
              "ul",
              { class: "key-list" },
              keys.map((k) =>
                h(
                  "li",
                  { class: "key-item" },
                  h("div", {}, h("strong", {}, `🔑 ${k.label || "Security key"}`), h("div", { class: "muted small" }, `Added ${formatRelative(k.created_at)}`, k.last_used_at ? ` · used ${formatRelative(k.last_used_at)}` : "")),
                  h(
                    "button",
                    {
                      class: "btn btn-sm btn-danger",
                      type: "button",
                      onclick: async () => {
                        if (!(await confirmModal("Remove security key?", `Remove “${k.label}”? It will no longer be able to sign in or authorize sessions.`, { confirmLabel: "Remove", danger: true }))) return;
                        try {
                          await ensureStepUp();
                          await api.deletePasskey(k.id);
                          await render();
                        } catch (err) {
                          toast(`Could not remove key: ${err.message}`);
                        }
                      },
                    },
                    "Remove",
                  ),
                ),
              ),
            )
          : h("p", { class: "muted" }, "No security keys enrolled."),
        isWebAuthnAvailable()
          ? h("div", { class: "enroll-row" }, label, enrollBtn)
          : h("p", { class: "form-error" }, "WebAuthn is unavailable (requires HTTPS or localhost)."),
      ),
    );
    const providers=providerSetup();
    content.append(providers);
    api.advisor().then(info=>{
      if(info.enabled) providers.append(h("strong",{},"Available models"),...(info.providers||[info]).map(p=>h("small",{},p.origin+" · "+p.model)));
    }).catch(()=>providers.append("Could not read provider status."));
  };
  render();
  await modal({ title: "Settings", body: content, actions: [{ label: "Close", value: true }], className: "modal-wide" });
}

// ---------------------------------------------------------------- boot

async function boot() {
  try {
    state.me = await api.me();
    showDashboard();
  } catch (err) {
    showLogin(isAuthError(err) ? "" : `Server unreachable: ${err.message}`);
  }
}

boot();
