// Dashboard guidance only. Connection authority stays in connectDevice and the host.
import { h } from "./ui.js";
import { pinStatus } from "./pins.js";

export function nextStep(devices, status = pinStatus) {
  if (!devices.length) return "setup";
  const allowed = devices.filter(d => !d.quarantined && status(d) !== "mismatch");
  if (!allowed.length) return "blocked";
  const online = allowed.filter(d => d.online);
  if (!online.length) return "offline";
  // Never choose a computer for someone with a fleet. Once they have a
  // verified host, leave the dashboard to their existing search and filters.
  if (devices.length > 1) return online.some(d => status(d) === "match") ? "fleet" : "choose";
  return status(online[0]) === "match" ? "ready" : "verify";
}

export function activationPanel({ guide, connect, jump }) {
  const root = h("section", {class:"activation hidden", "aria-label":"Connection guide"});
  let previous;
  function update(devices, stale = false) {
    const step = stale ? "retry" : nextStep(devices);
    const host = devices.length === 1 ? devices[0] : null;
    const key = JSON.stringify([step, host?.id, host?.label, host?.ed25519_pk_b64, host?.capabilities]);
    if (key === previous) return;
    previous = key;
    root.replaceChildren();
    root.classList.toggle("hidden", step === "fleet");
    if (step === "fleet") return;

    const open = () => {
      // A different tab may have cleared or changed this pin since polling.
      if (root.isConnected && nextStep(devices) === step) connect(host);
      else jump();
    };
    const view = (progress, title, hint, action, onclick) => {
      const heading = h("h2", {}, title);
      root.dataset.step = step;
      root.append(h("div", {class:"activation-copy"},
        h("div", {class:"activation-stage"}, progress), heading, h("p", {}, hint)),
        h("button", {type:"button", class:"btn btn-primary", onclick}, action));
    };
    switch (step) {
      case "setup":
        view("1 of 3 · Share", "No devices enrolled yet.",
          "On the computer running Server, choose This computer → Share view only. For another computer, install Agent there. This page updates automatically.",
          "Set up your first computer", guide);
        break;
      case "offline":
        view("Waiting for a computer", host ? host.label + " is offline" : "No available computers online",
          "Keep Server running. Resume sharing there, or open Agent → Session → View only on a separate computer. Keep your existing pairing.",
          "Show setup steps", guide);
        break;
      case "blocked":
        view("Access paused", "Check the device identity",
          "Review quarantine and key changes on each device. Compare fingerprints directly on the host before changing trust.",
          "Review devices", jump);
        break;
      case "choose":
        view("2 of 3 · Verify", "Choose your first computer",
          "Choose Connect on an online device and compare its fingerprint with the one on that computer.",
          "Choose a device", jump);
        break;
      case "verify":
        view("2 of 3 · Verify", "Verify " + host.label,
          "Compare the fingerprint with the one on the computer before trusting it. Cancel if they differ.",
          "Compare fingerprint", open);
        break;
      case "ready":
        view("3 of 3 · Ready", host.label,
          host.capabilities?.includes("operator-mfa:v1")
            ? "Verified in this browser. For control or tasks, use Unlock control on the device card."
            : "Verified in this browser. The host decides which tools you can use.",
          "Open session", open);
        break;
      case "retry":
        view("Reconnecting", "Device status unavailable",
          "Retrying automatically. Check your connection and confirm Server is running.",
          "Show setup steps", guide);
    }
  }
  return {root, update};
}
