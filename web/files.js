// Files tab: remote directory browser with chunked upload/download over the Files channel.

import { Channel, Kind, MAX_FILE_CHUNK_BYTES } from "./protocol.js";
import { confirmModal, formatBytes, formatTime, h, promptModal } from "./ui.js";

const REQUEST_TIMEOUT_MS = 30000;
const CHUNK_TIMEOUT_MS = 60000;
const PIPELINE_DEPTH = 4;

const ICONS = [
  [/\.(png|jpe?g|gif|webp|svg|bmp|ico|heic)$/i, "🖼️"],
  [/\.(mp4|mkv|mov|avi|webm)$/i, "🎞️"],
  [/\.(mp3|wav|flac|ogg|m4a)$/i, "🎵"],
  [/\.(zip|tar|gz|tgz|xz|bz2|7z|rar|zst)$/i, "🗜️"],
  [/\.(pdf)$/i, "📕"],
  [/\.(rs|js|mjs|ts|py|go|c|h|cpp|java|sh|rb|toml|json|ya?ml|html|css)$/i, "📜"],
  [/\.(txt|md|log|csv|conf|ini)$/i, "📝"],
];

function iconFor(entry) {
  if (entry.is_dir) return entry.is_symlink ? "🔗" : "📁";
  for (const [re, icon] of ICONS) if (re.test(entry.name)) return icon;
  return entry.is_symlink ? "🔗" : "📄";
}

export class FileError extends Error {
  constructor(code, message) {
    super(message || code);
    this.name = "FileError";
    this.code = code;
  }
}

export class FilesPanel {
  constructor({ container, session, toast }) {
    this.session = session;
    this.toast = toast;
    this.nextReqId = 1;
    this.pending = new Map();
    this.path = null;
    this.parent = null;
    this.entries = [];
    this.visible = false;
    this.loading = false;
    this.build(container);
  }

  build(container) {
    const button = (label, title, onclick, extra = "") => h("button", { class: `btn btn-sm ${extra}`, type: "button", title, onclick }, label);
    this.pathInput = h("input", { class: "input input-sm mono path-input", type: "text", spellcheck: false, "aria-label": "Path" });
    this.pathInput.addEventListener("keydown", (e) => {
      if (e.key === "Enter") this.navigate(this.pathInput.value.trim());
    });
    this.fileInput = h("input", { type: "file", multiple: true, class: "hidden", onchange: () => this.uploadFiles(this.fileInput.files) });
    const toolbar = h(
      "div",
      { class: "toolbar" },
      h("span", { class: "toolbar-title" }, "Files"),
      button("⬆", "Parent directory", () => this.parent && this.navigate(this.parent)),
      button("⟳", "Refresh", () => this.refresh()),
      button("🏠", "Home directory", () => this.navigate("")),
      this.pathInput,
      button("＋ Folder", "New folder", () => this.mkdir()),
      button("⤒ Upload", "Upload files (or drag and drop)", () => this.fileInput.click(), "btn-primary"),
      this.fileInput,
    );
    this.breadcrumbs = h("nav", { class: "breadcrumbs", "aria-label": "Path" });
    this.tbody = h("tbody");
    this.table = h(
      "table",
      { class: "file-table" },
      h("thead", {}, h("tr", {}, h("th", { class: "col-name" }, "Name"), h("th", { class: "col-size" }, "Size"), h("th", { class: "col-mtime" }, "Modified"), h("th", { class: "col-actions" }, ""))),
      this.tbody,
    );
    this.empty = h("div", { class: "empty hidden" }, "This folder is empty.");
    this.transfers = h("div", { class: "transfers" });
    this.dropHint = h("div", { class: "drop-hint" }, "Drop files to upload here");
    this.listing = h("div", { class: "file-listing" }, this.table, this.empty, this.dropHint);
    this.root = h("div", { class: "panel files-panel" }, toolbar, this.breadcrumbs, this.listing, this.transfers);
    container.append(this.root);
    this.bindDragAndDrop();
  }

  bindDragAndDrop() {
    let depth = 0;
    const hasFiles = (e) => Array.from(e.dataTransfer?.types || []).includes("Files");
    this.root.addEventListener("dragenter", (e) => {
      if (!hasFiles(e)) return;
      e.preventDefault();
      depth++;
      this.root.classList.add("dragging");
    });
    this.root.addEventListener("dragover", (e) => {
      if (!hasFiles(e)) return;
      e.preventDefault();
      e.dataTransfer.dropEffect = "copy";
    });
    this.root.addEventListener("dragleave", () => {
      depth = Math.max(0, depth - 1);
      if (!depth) this.root.classList.remove("dragging");
    });
    this.root.addEventListener("drop", (e) => {
      if (!hasFiles(e)) return;
      e.preventDefault();
      depth = 0;
      this.root.classList.remove("dragging");
      this.uploadFiles(e.dataTransfer.files);
    });
  }

  /** Send a Files request; resolves with `{meta, payload}` of FILE_RESPONSE or rejects with FileError. */
  request(kind, meta, payload = null, timeoutMs = REQUEST_TIMEOUT_MS) {
    return new Promise((resolve, reject) => {
      const reqId = this.nextReqId++;
      if (!this.session.send(Channel.Files, kind, { ...meta, req_id: reqId }, payload)) {
        reject(new FileError("disconnected", "Not connected"));
        return;
      }
      const timer = setTimeout(() => {
        this.pending.delete(reqId);
        reject(new FileError("timeout", "The device did not respond in time"));
      }, timeoutMs);
      this.pending.set(reqId, { resolve, reject, timer });
    });
  }

  handlePacket(packet) {
    const { kind, meta, payload } = packet;
    const entry = this.pending.get(Number(meta?.req_id));
    if (!entry) return;
    this.pending.delete(Number(meta.req_id));
    clearTimeout(entry.timer);
    if (kind === Kind.FILE_RESPONSE) entry.resolve({ meta, payload });
    else if (kind === Kind.FILE_ERROR) entry.reject(new FileError(meta.code, meta.message));
  }

  rejectAll(message) {
    for (const { reject, timer } of this.pending.values()) {
      clearTimeout(timer);
      reject(new FileError("disconnected", message));
    }
    this.pending.clear();
  }

  show() {
    this.visible = true;
    if (this.path === null && this.session.ready && !this.loading) this.navigate("");
  }

  hide() {
    this.visible = false;
  }

  onSessionReady() {
    if (this.path !== null || this.visible) this.navigate(this.path ?? "");
  }

  onSessionLost() {
    this.rejectAll("Connection lost");
  }

  get separator() {
    return this.path && this.path.includes("\\") && !this.path.includes("/") ? "\\" : "/";
  }

  join(name) {
    const sep = this.separator;
    return this.path.endsWith(sep) ? this.path + name : this.path + sep + name;
  }

  async navigate(path) {
    this.loading = true;
    this.listing.classList.add("loading");
    try {
      const { meta } = await this.request(Kind.FILE_LIST_DIR, path ? { path } : {});
      this.path = meta.path;
      this.parent = meta.parent ?? null;
      this.entries = (meta.entries || []).slice().sort((a, b) => (a.is_dir !== b.is_dir ? (a.is_dir ? -1 : 1) : a.name.localeCompare(b.name, undefined, { numeric: true, sensitivity: "base" })));
      this.render();
    } catch (err) {
      this.toast(`Cannot open ${path || "home directory"}: ${err.message}`);
      if (this.path !== null) this.pathInput.value = this.path;
    } finally {
      this.loading = false;
      this.listing.classList.remove("loading");
    }
  }

  refresh() {
    return this.navigate(this.path ?? "");
  }

  render() {
    this.pathInput.value = this.path;
    this.renderBreadcrumbs();
    this.tbody.replaceChildren(...this.entries.map((entry) => this.renderRow(entry)));
    this.empty.classList.toggle("hidden", this.entries.length > 0);
  }

  renderBreadcrumbs() {
    const sep = this.separator;
    const parts = this.path.split(/[\\/]/).filter(Boolean);
    const crumbs = [];
    let acc = this.path.startsWith("/") ? "/" : "";
    if (this.path.startsWith("/")) crumbs.push(this.crumb("/", "/"));
    parts.forEach((part, i) => {
      acc = acc === "" ? part + (i === 0 && /^[A-Za-z]:$/.test(part) ? sep : "") : acc.endsWith(sep) ? acc + part : acc + sep + part;
      if (crumbs.length) crumbs.push(h("span", { class: "crumb-sep" }, "›"));
      crumbs.push(this.crumb(part, acc));
    });
    this.breadcrumbs.replaceChildren(...crumbs);
  }

  crumb(label, path) {
    return h("button", { class: "crumb", type: "button", onclick: () => this.navigate(path) }, label);
  }

  renderRow(entry) {
    const open = () => (entry.is_dir ? this.navigate(this.join(entry.name)) : this.download(entry));
    const action = (label, title, fn, extra = "") =>
      h("button", { class: `icon-btn ${extra}`, type: "button", title, "aria-label": title, onclick: (e) => (e.stopPropagation(), fn()) }, label);
    return h(
      "tr",
      { class: entry.is_dir ? "is-dir" : "", ondblclick: open },
      h("td", { class: "col-name" }, h("button", { class: "file-name", type: "button", onclick: open, title: entry.name }, h("span", { class: "file-icon" }, iconFor(entry)), entry.name)),
      h("td", { class: "col-size mono" }, entry.is_dir ? "—" : formatBytes(entry.size)),
      h("td", { class: "col-mtime" }, formatTime(entry.modified)),
      h(
        "td",
        { class: "col-actions" },
        entry.is_dir ? null : action("⬇", "Download", () => this.download(entry)),
        action("✎", "Rename", () => this.rename(entry)),
        action("🗑", "Delete", () => this.remove(entry), "danger"),
      ),
    );
  }

  async mkdir() {
    if (this.path === null) return;
    const name = await promptModal("New folder", { label: "Folder name", placeholder: "new-folder", confirmLabel: "Create" });
    if (!name) return;
    try {
      await this.request(Kind.FILE_MKDIR, { path: this.join(name.trim()) });
      await this.refresh();
    } catch (err) {
      this.toast(`Could not create folder: ${err.message}`);
    }
  }

  async rename(entry) {
    const name = await promptModal(`Rename ${entry.is_dir ? "folder" : "file"}`, { label: "New name", value: entry.name, confirmLabel: "Rename" });
    if (!name || name === entry.name) return;
    try {
      await this.request(Kind.FILE_RENAME, { from: this.join(entry.name), to: this.join(name.trim()) });
      await this.refresh();
    } catch (err) {
      this.toast(`Rename failed: ${err.message}`);
    }
  }

  async remove(entry) {
    const what = entry.is_dir ? `the folder “${entry.name}” and everything inside it` : `“${entry.name}”`;
    if (!(await confirmModal("Delete", `Permanently delete ${what}?`, { confirmLabel: "Delete", danger: true }))) return;
    try {
      await this.request(Kind.FILE_DELETE, { path: this.join(entry.name), recursive: !!entry.is_dir });
      await this.refresh();
    } catch (err) {
      this.toast(`Delete failed: ${err.message}`);
    }
  }

  addTransfer(label) {
    const bar = h("div", { class: "progress-bar" });
    const status = h("span", { class: "muted mono" }, "0%");
    const item = h("div", { class: "transfer" }, h("div", { class: "transfer-head" }, h("span", { class: "transfer-name" }, label), status), h("div", { class: "progress" }, bar));
    this.transfers.prepend(item);
    return {
      update(done, total) {
        const pct = total ? Math.min(100, (done / total) * 100) : 100;
        bar.style.width = `${pct}%`;
        status.textContent = `${formatBytes(done)} / ${formatBytes(total)} · ${Math.floor(pct)}%`;
      },
      finish(message, ok = true) {
        item.classList.add(ok ? "done" : "failed");
        status.textContent = message;
        if (ok) bar.style.width = "100%";
        setTimeout(() => item.remove(), ok ? 4000 : 10000);
      },
    };
  }

  async download(entry) {
    const path = this.join(entry.name);
    const transfer = this.addTransfer(`⬇ ${entry.name}`);
    try {
      const parts = [];
      const first = await this.request(Kind.FILE_READ_CHUNK, { path, offset: 0, len: MAX_FILE_CHUNK_BYTES }, null, CHUNK_TIMEOUT_MS);
      parts.push(first.payload);
      let received = first.payload.byteLength;
      let size = first.meta.size;
      let eof = first.meta.eof || first.payload.byteLength === 0;
      transfer.update(received, size);
      const queue = [];
      let issueOffset = received;
      const issue = () => {
        while (!eof && queue.length < PIPELINE_DEPTH && issueOffset < size) {
          const req = this.request(Kind.FILE_READ_CHUNK, { path, offset: issueOffset, len: MAX_FILE_CHUNK_BYTES }, null, CHUNK_TIMEOUT_MS);
          req.catch(() => {});
          queue.push({ offset: issueOffset, req });
          issueOffset += MAX_FILE_CHUNK_BYTES;
        }
      };
      issue();
      while (!eof && queue.length) {
        const { offset, req } = queue.shift();
        const { meta, payload } = await req;
        if (offset !== received) throw new Error("file changed during download");
        parts.push(payload);
        received += payload.byteLength;
        size = meta.size;
        eof = meta.eof || payload.byteLength === 0;
        if (!eof && payload.byteLength < MAX_FILE_CHUNK_BYTES) throw new Error("short read; file changed during download");
        transfer.update(received, size);
        issue();
      }
      saveBlob(new Blob(parts, { type: "application/octet-stream" }), entry.name);
      transfer.finish(`${formatBytes(received)} · done`);
    } catch (err) {
      transfer.finish(`failed: ${err.message}`, false);
      this.toast(`Download of ${entry.name} failed: ${err.message}`);
    }
  }

  async uploadFiles(fileList) {
    const files = Array.from(fileList || []);
    this.fileInput.value = "";
    if (this.path === null || !files.length) return;
    const dir = this.path;
    for (const file of files) await this.uploadFile(file, dir);
    if (this.path === dir) await this.refresh();
  }

  async uploadFile(file, dir) {
    const sep = this.separator;
    const path = dir.endsWith(sep) ? dir + file.name : dir + sep + file.name;
    const transfer = this.addTransfer(`⤒ ${file.name}`);
    const readChunk = async (offset) => new Uint8Array(await file.slice(offset, offset + MAX_FILE_CHUNK_BYTES).arrayBuffer());
    try {
      await this.request(Kind.FILE_WRITE_CHUNK, { path, offset: 0, truncate: true }, await readChunk(0), CHUNK_TIMEOUT_MS);
      let sent = Math.min(file.size, MAX_FILE_CHUNK_BYTES);
      let acked = sent;
      transfer.update(acked, file.size);
      const inflight = [];
      while (sent < file.size || inflight.length) {
        while (sent < file.size && inflight.length < PIPELINE_DEPTH) {
          const offset = sent;
          const chunk = await readChunk(offset);
          const req = this.request(Kind.FILE_WRITE_CHUNK, { path, offset, truncate: false }, chunk, CHUNK_TIMEOUT_MS);
          req.catch(() => {});
          inflight.push({ req, length: chunk.byteLength });
          sent += chunk.byteLength;
        }
        const { req, length } = inflight.shift();
        await req;
        acked += length;
        transfer.update(acked, file.size);
      }
      transfer.finish(`${formatBytes(file.size)} · uploaded`);
    } catch (err) {
      transfer.finish(`failed: ${err.message}`, false);
      this.toast(`Upload of ${file.name} failed: ${err.message}`);
    }
  }

  destroy() {
    this.rejectAll("Closed");
    this.root.remove();
  }
}

function saveBlob(blob, filename) {
  const url = URL.createObjectURL(blob);
  const a = h("a", { href: url, download: filename, class: "hidden" });
  document.body.append(a);
  a.click();
  a.remove();
  setTimeout(() => URL.revokeObjectURL(url), 60000);
}
