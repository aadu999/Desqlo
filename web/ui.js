// Small DOM helpers: element builder, toasts, and promise-based modals.

export function h(tag, props = {}, ...children) {
  const el = document.createElement(tag);
  for (const [key, value] of Object.entries(props || {})) {
    if (value == null || value === false) continue;
    if (key === "class") el.className = value;
    else if (key === "dataset") Object.assign(el.dataset, value);
    else if (key.startsWith("on") && typeof value === "function") el.addEventListener(key.slice(2), value);
    else if (key in el && typeof value !== "string") el[key] = value;
    else el.setAttribute(key, value === true ? "" : value);
  }
  appendChildren(el, children);
  return el;
}

function appendChildren(el, children) {
  for (const child of children.flat(Infinity)) {
    if (child == null || child === false) continue;
    el.append(child instanceof Node ? child : document.createTextNode(String(child)));
  }
}

export function clear(el) {
  while (el.firstChild) el.firstChild.remove();
  return el;
}

let toastHost = null;
const notices = new Map();

export function toast(message, kind = "error", timeoutMs = 5000) {
  if (!toastHost) {
    toastHost = h("div", {class:"toast-host", "aria-label":"Notifications"});
    const mount = () => (document.fullscreenElement || document.body).append(toastHost);
    mount();
    document.addEventListener("fullscreenchange", mount);
  }
  const key = JSON.stringify([kind, String(message)]);
  if (notices.has(key)) return;
  const symbol = ({info:"i", success:"✓", warn:"!"})[kind] || "!";
  const close = h("button", {type:"button", class:"icon-btn", "aria-label":"Dismiss notification"}, "×");
  const item = h("div", {class:`toast toast-${kind}`},
    h("span", {class:"toast-symbol","aria-hidden":"true"}, symbol),
    h("span", {role:kind === "error" ? "alert" : "status"}, String(message)), close);
  let timer;
  const dismiss = () => {
    clearTimeout(timer);
    notices.delete(key);
    item.remove();
  };
  const resume = () => {
    clearTimeout(timer);
    if (!item.matches(":hover, :focus-within")) timer = setTimeout(dismiss, timeoutMs);
  };
  close.addEventListener("click", dismiss);
  for (const type of ["mouseenter", "focusin"]) item.addEventListener(type, () => clearTimeout(timer));
  for (const type of ["mouseleave", "focusout"]) item.addEventListener(type, resume);
  // Bound polling errors without taking focus away from someone reading a notice.
  if (notices.size >= 4) {
    const oldest = [...notices.values()].find(n => !n.item.matches(":focus-within"));
    oldest?.dismiss();
  }
  notices.set(key, {item, dismiss});
  toastHost.append(item);
  resume();
}

/**
 * Show a modal dialog. `actions` = [{label, value, kind}] — resolves with the clicked
 * action's value (or null on Escape / backdrop click when `dismissable`).
 */
export function modal({ title, body, actions = [{ label: "OK", value: true, kind: "primary" }], dismissable = true, className = "", signal }) {
  return new Promise((resolve) => {
    const previousFocus = document.activeElement;
    const cancel = () => close(null);
    const close = (value) => {
      signal?.removeEventListener("abort",cancel);
      backdrop.remove();
      document.removeEventListener("keydown", onKey, true);
      previousFocus?.focus?.();
      resolve(value);
    };
    const onKey = (e) => {
      const overlays = document.querySelectorAll(".modal-backdrop");
      if (overlays[overlays.length - 1] !== backdrop) return;
      if (e.key === "Tab") {
        const targets = [...dialog.querySelectorAll("button, input, textarea, select, a[href], [tabindex]")]
          .filter(el => el.tabIndex >= 0 && !el.matches(":disabled") && el.getClientRects().length);
        if (!targets.length) return;
        const edge = e.shiftKey ? targets[0] : targets.at(-1);
        if (document.activeElement === edge || !dialog.contains(document.activeElement)) {
          e.preventDefault();
          (e.shiftKey ? targets.at(-1) : targets[0]).focus();
        }
      }
      if (e.key === "Escape" && dismissable) {
        e.stopPropagation();
        close(null);
      }
    };
    const buttons = actions.map((a) =>
      h("button", { class: `btn ${a.kind ? `btn-${a.kind}` : ""}`, type: "button", onclick: () => close(typeof a.value === "function" ? a.value() : a.value) }, a.label),
    );
    const dialog = h(
      "div",
      { class: `modal ${className}`, role: "dialog", "aria-modal": "true", "aria-label": title || undefined },
      title ? h("h2", { class: "modal-title" }, title) : null,
      h("div", { class: "modal-body" }, body),
      h("div", { class: "modal-actions" }, buttons),
    );
    const backdrop = h("div", { class: "modal-backdrop" }, dialog);
    backdrop.addEventListener("mousedown", (e) => {
      if (e.target === backdrop && dismissable) close(null);
    });
    document.addEventListener("keydown", onKey, true);
    (document.fullscreenElement || document.body).append(backdrop);
    if (signal?.aborted) return cancel();
    signal?.addEventListener("abort",cancel,{once:true});
    const autofocus = dialog.querySelector("[autofocus]") || (actions.at(-1)?.kind === "danger" ? buttons[0] : buttons.at(-1));
    autofocus?.focus();
  });
}

export async function confirmModal(title, message, { confirmLabel = "Confirm", danger = false } = {}) {
  const result = await modal({
    title,
    body: h("p", {}, message),
    actions: [
      { label: "Cancel", value: false },
      { label: confirmLabel, value: true, kind: danger ? "danger" : "primary" },
    ],
  });
  return result === true;
}

export async function promptModal(title, { label = "", value = "", placeholder = "", multiline = false, confirmLabel = "OK" } = {}) {
  const input = multiline
    ? h("textarea", { class: "input textarea", placeholder, autofocus: true, rows: 8 })
    : h("input", { class: "input", type: "text", placeholder, autofocus: true });
  input.value = value;
  const body = h("label", { class: "field" }, label ? h("span", { class: "field-label" }, label) : null, input);
  let submit = null;
  if (!multiline) {
    input.addEventListener("keydown", (e) => {
      if (e.key === "Enter") {
        e.preventDefault();
        submit?.click();
      }
    });
  }
  const pending = modal({
    title,
    body,
    actions: [
      { label: "Cancel", value: null },
      { label: confirmLabel, value: () => input.value, kind: "primary" },
    ],
  });
  submit = input.closest(".modal")?.querySelector(".btn-primary") ?? null;
  input.select?.();
  return pending;
}

export function formatBytes(n) {
  if (n == null || Number.isNaN(n)) return "";
  const units = ["B", "KB", "MB", "GB", "TB"];
  let v = Number(n);
  let i = 0;
  while (v >= 1024 && i < units.length - 1) {
    v /= 1024;
    i++;
  }
  return `${i === 0 ? v : v.toFixed(v < 10 ? 1 : 0)} ${units[i]}`;
}

export function formatTime(unix) {
  if (unix == null) return "";
  const ms = unix > 1e12 ? unix : unix * 1000;
  return new Date(ms).toLocaleString();
}

export function formatRelative(unix) {
  if (unix == null) return "never";
  const ms = unix > 1e12 ? unix : unix * 1000;
  const diff = Math.round((Date.now() - ms) / 1000);
  if (diff < 10) return "just now";
  if (diff < 60) return `${diff}s ago`;
  if (diff < 3600) return `${Math.floor(diff / 60)}m ago`;
  if (diff < 86400) return `${Math.floor(diff / 3600)}h ago`;
  return `${Math.floor(diff / 86400)}d ago`;
}
