import { labels, knownTools } from "./catalog.js";
// Aether supervision tab: semantic environment inspection, control lease status,
// immediate human takeover (`HUMAN_TAKEOVER`), and bounded host audit log.

import { Channel, Kind } from "./protocol.js";
import { h } from "./ui.js";


const PROCESS_STATE = {R:"Running", S:"Sleeping", I:"Idle", T:"Stopped", U:"Waiting", Z:"Zombie", D:"Waiting"};
const PAGE_SIZE = 50;

// A display filter only. Names and parent PIDs never establish authority.
const codingTool = /^(?:codex(?:-cli)?|claude(?:-code)?|opencode|copilot|github-copilot|gemini(?:-cli)?|freehand(?:-ai)?|agy|antigravity(?: ide)?|claude code|cursor(?:-agent)?|aether-mcp|desqlo-worker|ollama|aider)(?:\.exe)?$/i;
export function agenticProcesses(rows) {
  const children = new Map();
  const included = new Set();
  for (const {name, pid, parent} of rows) {
    if (codingTool.test(name)) included.add(pid);
    if (!children.has(parent)) children.set(parent, []);
    children.get(parent).push(pid);
  }
  // Set iteration visits newly added descendants and terminates even for cycles.
  for (const pid of included) {
    for (const child of children.get(pid) || []) included.add(child);
  }
  return rows.filter(p=>included.has(p.pid) || /^desqlo-agent(?:\.exe)?$/i.test(p.name));
}

export class AetherPanel {
  constructor({ container, session, toast }) {
    this.session = session;
    this.toast = toast;
    this.visible = false;
    this.reqId = 1;
    this.snapshot = null;
    this.nodes = [];
    this.lease = null;
    this.auditLog = [];
    this.pendingApprovals = [];
    this.activeTasks = [];
    this.semanticSubscribed = false;

    this.processPage = 0;
    this.processes = null;
    this.build(container);
  }

  build(container) {
    this.revBadge = h("span", { class: "badge mono" }, "rev —");
    this.provBadge = h("span", { class: "badge" }, "unqueried");
    this.leaseBadge = h("span", { class: "badge badge-ok" }, "HumanOnly");
    this.filterInput = h("input", {
      class: "input input-sm aether-filter",
      type: "search",
      placeholder: "Filter accessibility elements (role or name)…",
      oninput: () => this.onFilterInput(),
    });
    const refreshBtn = h(
      "button",
      { class: "btn btn-sm", type: "button", title: "Query Channel::Semantic", onclick: () => this.refresh() },
      "🔄 Refresh",
    );
    this.takeoverBtn = h(
      "button",
      {
        class: "btn btn-sm btn-danger",
        type: "button",
        title: "Send HUMAN_TAKEOVER on Channel::Action (immediately revokes agent input lease)",
        onclick: () => this.takeOver(),
      },
      "✋ Take Over Control",
    );
    const toolbar = h(
      "div",
      { class: "toolbar" },
      h("span", { class: "toolbar-title" }, "Aether State & Leases"),
      this.revBadge,
      this.provBadge,
      this.leaseBadge,
      h("span", { class: "spacer" }),
      this.filterInput,
      refreshBtn,
      this.takeoverBtn,
    );

    this.metaLine = h("div", { class: "aether-meta muted small" }, "Open this tab when connected to inspect host windows, accessibility elements, and agent leases without streaming full-screen pixels.");
    this.windowsList = h("div", { class: "aether-section-body" });
    this.nodesBody = h("tbody");
    this.auditList = h("div", { class: "aether-section-body" });
    this.approvalsBody = h("div", { class: "aether-section-body" });
    this.tasksBody = h("div", { class: "aether-section-body" });
    this.processFilter = h("input", {class:"input input-sm aether-filter", type:"search",
      placeholder:"Find process or PID", "aria-label":"Find process or PID",
      oninput:()=>{this.processPage=0;this.renderProcesses();}});
    this.processScope = h("select", {class:"input input-sm", "aria-label":"Process scope",
      title:"Agentic shows Desqlo, recognized AI tools and their child processes",
      onchange:()=>{this.processPage=0;this.processScroll.scrollTop=0;this.renderProcesses();}},
      h("option",{value:"agentic"},"Agentic"),h("option",{value:"all"},"All processes"));
    this.processSort = h("select", {class:"input input-sm", "aria-label":"Sort processes",
      onchange:()=>{this.processPage=0;this.renderProcesses();}},
      ["CPU", "Memory", "Name", "PID"].map(s=>h("option",{value:s},s)));
    this.processCount = h("span", {class:"muted small"});
    this.processRows = h("tbody");
    const step = (label, delta) => h("button",{type:"button",class:"btn btn-sm",
      onclick:()=>{this.processPage+=delta;this.renderProcesses();this.processScroll.scrollTop=0;}},label);
    this.previous = step("Previous",-1);
    this.next = step("Next",1);
    this.processScroll = h("div",{class:"aether-table-wrap"},
      h("table",{class:"file-table","aria-label":"Host processes"},
        h("thead",{},h("tr",{},["Process","PID","Parent PID","Status","CPU","Memory","Elapsed"].map(s=>h("th",{},s)))),
        this.processRows));
    this.processCard = h("section",{class:"aether-card process-card hidden"},
      h("div",{class:"env-line"},h("h3",{class:"aether-card-title"},"Processes"),
        this.processScope,this.processFilter,this.processSort),
      this.processScroll,
      h("div",{class:"env-line"},this.processCount,h("div",{class:"env-line"},this.previous,this.next)));

    this.inventory = h("section",{class:"aether-card","aria-label":"Coding tools"});
    this.outputs = new Map();
    this.results = h("select",{class:"input","aria-label":"Task output",onchange:()=>this.renderOutput()});
    this.taskControls = h("div", {class:"env-line task-controls",role:"group","aria-label":"Task actions"});
    this.taskStatus = h("span",{class:"muted small",role:"status"});
    this.taskText = h("pre",{class:"codex-output",tabindex:"0","aria-label":"Codex output"});
    this.taskCard = h("section",{class:"aether-card task-output hidden"},
      h("div",{class:"env-line"},h("h3",{class:"aether-card-title"},"Task output"),this.results,this.taskStatus),
      this.taskText);
    this.activityList = h("div", {class:"host-activity",role:"log","aria-label":"Host activity"});
    this.activityCard = h("section", {class:"aether-card hidden"},
      h("h3",{class:"aether-card-title"},"Host activity"),this.activityList);
    const body = h(
      "div",
      { class: "aether-scroll" },
      this.taskControls,
      this.metaLine,
      this.taskCard,
      this.activityCard,
      this.inventory,
      this.processCard,
      h(
        "div",
        { class: "aether-grid" },
        h("section", { class: "aether-card" }, h("h3", { class: "aether-card-title" }, "Observed Windows"), this.windowsList),
        h("section", { class: "aether-card" }, h("h3", { class: "aether-card-title" }, "Action Audit Trail"), this.auditList),
        h("section", { class: "aether-card" }, h("h3", { class: "aether-card-title" }, "Active Tasks & Budgets"), this.tasksBody),
        h("section", { class: "aether-card" }, h("h3", { class: "aether-card-title" }, "Pending Approvals"), this.approvalsBody),
      ),
      h(
        "section",
        { class: "aether-card aether-nodes-card" },
        h("h3", { class: "aether-card-title" }, "Accessibility Elements (Bounded <= 256)"),
        h(
          "div",
          { class: "aether-table-wrap" },
          h(
            "table",
            { class: "file-table aether-table" },
            h(
              "thead",
              {},
              h("tr", {}, h("th", {}, "Role"), h("th", {}, "Name"), h("th", {}, "Window"), h("th", {}, "Bounds"), h("th", {}, "State")),
            ),
            this.nodesBody,
          ),
        ),
      ),
    );

    this.root = h("div", { class: "panel aether-panel" }, toolbar, body);
    container.append(this.root);
    this.render();
  }

  show() {
    this.visible = true;
    if (this.followOutput) this.taskText.scrollTop = this.taskText.scrollHeight;
    clearInterval(this.poll);
    this.poll = setInterval(() => {
      if (!document.hidden && this.visible && this.session.ready && this.processes) this.refresh();
    }, 5000);
    if (this.session.ready) {
      this.ensureSubscribed();
      this.refresh();
    }
  }

  hide() {
    this.visible = false;
    clearInterval(this.poll);
  }

  onSessionReady() {
    if (this.visible) {
      this.ensureSubscribed();
      this.refresh();
    }
  }

  refreshInventory() {
    if (!this.inventoryEnabled || !this.session.ready) return;
    // Coalesce rapid Configure scans and manual refreshes within the host limit.
    clearTimeout(this.queuedRefresh);
    this.refreshButton.disabled = true;
    this.refreshButton.textContent = "Checking…";
    const delay = Math.max(0,(this.nextScan || 0) - performance.now());
    this.queuedRefresh = setTimeout(()=>{
      this.nextScan = performance.now() + 3200;
      clearTimeout(this.refreshTimeout);
      this.refreshTimeout = setTimeout(()=>this.showInventory(null),5500);
      this.session.send(Channel.Control,Kind.AGENT_INVENTORY,{});
    },delay);
  }

  showInventory(names) {
    clearTimeout(this.refreshTimeout);
    const refresh = this.refreshButton = h("button",{class:"btn btn-sm",
      onclick:()=>this.refreshInventory()},"Refresh agents");
    const header = h("div",{class:"env-line"},h("h3",{class:"aether-card-title"},"Coding tools"),
      this.inventoryEnabled && refresh);
    this.inventory.replaceChildren(header);
    if (!this.inventoryEnabled) {
      this.inventory.append(h("small",{class:"muted"},"Inventory is private. The host can enable encrypted discovery with DESQLO_DISCOVER_AGENTS=encrypted."));
      return;
    }
    if (!Array.isArray(names)) {
      this.inventory.append("Inventory unavailable. Try refreshing in a few seconds.");
      return;
    }
    const detected = knownTools(names);
    const rows = h("div",{class:"env-line"});
    for (const name of knownTools([...detected,...this.approved])) {
      const approved = this.approved.includes(name);
      rows.append(h("span",{class:"badge"},labels[name] +
        (approved ? " · Authorized" : " · Detected")));
    }
    this.inventory.append(rows,h("small",{class:"muted",role:"status"},detected.length +
      " launchers detected · " + this.approved.length + " authorized. Reconnect after changing host permissions."));
  }

  taskOutput(tool, status, text, job) {
    const key = job?.shell_id ?? tool;
    let entry = this.outputs.get(key);
    if (job?.state === "expired") {
      this.outputs.delete(key);
      entry?.option.remove();
      if (this.outputs.size) this.renderOutput();
      else {
        this.taskText.textContent = this.taskStatus.textContent = "";
        this.taskCard.classList.add("hidden");
      }
      return;
    }
    if (!entry) {
      entry = {option:h("option",{value:key}),tool,text:""};
      this.outputs.set(key, entry);
      this.results.append(entry.option);
    }
    const when = job?.started_at ? " · "+new Date(job.started_at*1000).toLocaleString() : "";
    entry.option.textContent = labels[tool] + when + (job ? " · "+job.state : "");
    entry.status = status;
    if (text !== undefined) entry.text = text;
    if (text === "") this.results.value = key;
    if (key === this.results.value) this.renderOutput();
  }

  renderOutput() {
    const {tool,status,text} = this.outputs.get(this.results.value);
    this.taskCard.classList.remove("hidden");
    this.taskStatus.textContent = status;
    const el = this.taskText;
    el.setAttribute("aria-label",labels[tool] + " output");
    const follow = el.scrollHeight - el.scrollTop <= el.clientHeight + 8;
    el.textContent = text;
    this.followOutput = follow;
    if (follow) el.scrollTop = el.scrollHeight;
  }

  activity(message, busy) {
    this.activityCard.classList.remove("hidden");
    if (busy !== undefined) this.activityList.querySelector("progress")?.remove();
    this.activityList.prepend(h("div",{class:"env-line"},
      h("time",{class:"muted"},new Date().toLocaleTimeString()),message,
      busy && h("progress",{"aria-label":"Host working"})));
    while (this.activityList.childElementCount > 100) this.activityList.lastChild.remove();
    this.activityList.scrollTop = 0;
  }

  onSessionLost() {
    this.processScope.value = "agentic";
    this.processFilter.value = "";
    this.processPage = 0;
    this.taskCard.classList.add("hidden");
    this.taskText.textContent = this.taskStatus.textContent = "";
    this.activityList.replaceChildren();
    clearTimeout(this.refreshTimeout);
    clearTimeout(this.queuedRefresh);
    this.nextScan = 0;
    this.inventoryEnabled = false;
    this.inventory.replaceChildren();
    this.outputs.clear();
    this.results.replaceChildren();
    this.taskControls.replaceChildren();
    this.activityCard.classList.add("hidden");
    this.processes = null;
    this.snapshot = this.lease = null;
    this.nodes = [];
    this.auditLog = [];
    this.pendingApprovals = [];
    this.activeTasks = [];
    this.metaLine.textContent = "";
    this.render();
    this.renderTasks();
    this.renderApprovals();
    this.leaseBadge.className = "badge";
    this.leaseBadge.textContent = "Disconnected";
    this.semanticSubscribed = false;
  }

  ensureSubscribed() {
    if (this.semanticSubscribed || !this.session.ready) return;
    this.session.send(Channel.Semantic, Kind.SEMANTIC_SUBSCRIBE, { subscribe: true });
    this.semanticSubscribed = true;
  }

  onFilterInput() {
    this.render();
  }

  refresh() {
    if (!this.session.ready) return;
    const query = { max_nodes: 256 };
    this.session.send(Channel.Semantic, Kind.SEMANTIC_QUERY, {
      req_id: this.reqId++,
      include_processes: !this.session.observer,
      query,
    });
  }

  takeOver() {
    if (!this.session.ready) {
      this.toast("Connect to the device first.");
      return;
    }
    this.session.send(Channel.Action, Kind.HUMAN_TAKEOVER, { owner_id: "human" });
    this.toast("Human takeover sent; agent input lease revoked.", "success");
  }

  handlePacket(packet) {
    const { channel, kind, meta } = packet;
    if (channel === Channel.Semantic && kind === Kind.SEMANTIC_QUERY_RESULT) {
      this.processes = Array.isArray(meta.processes?.rows) ? meta.processes : null;
      this.updated = new Date().toLocaleTimeString();
      this.snapshot = meta.snapshot || null;
      this.nodes = Array.isArray(meta.nodes) ? meta.nodes : [];
      if (meta.lease) this.lease = meta.lease;
      if (Array.isArray(meta.audit_log)) this.auditLog = meta.audit_log;
      if (Array.isArray(meta.approvals)) this.pendingApprovals = meta.approvals;
      if (Array.isArray(meta.tasks)) this.activeTasks = meta.tasks;
      this.render();
    } else if (channel === Channel.Action && kind === Kind.LEASE_STATE) {
      if (meta.lease) {
        this.lease = meta.lease;
        this.renderLease();
      }
      if (meta.ok === false && meta.error) {
        this.toast(`Lease update denied: ${meta.error}`);
      }
    } else if (channel === Channel.Action && kind === Kind.ACTION_RESULT) {
      if (this.visible && this.session.ready) this.refresh();
    } else if (channel === Channel.Semantic && kind === Kind.SEMANTIC_DELTA) {
      if (this.snapshot && meta.to_revision != null) {
        this.snapshot.revision = meta.to_revision;
        if (meta.active_app != null) this.snapshot.active_app = meta.active_app;
        if (meta.focused_window_changed != null) this.snapshot.focused_window_id = meta.focused_window_changed;
        if (Array.isArray(meta.windows_upsert)) {
          for (const w of meta.windows_upsert) {
            const idx = this.snapshot.windows?.findIndex(e => e.id === w.id) ?? -1;
            if (idx >= 0) this.snapshot.windows[idx] = w; else this.snapshot.windows?.push(w);
          }
        }
        if (Array.isArray(meta.windows_removed)) {
          this.snapshot.windows = this.snapshot.windows?.filter(w => !meta.windows_removed.includes(w.id)) ?? [];
        }
        this.render();
      }
    } else if (channel === Channel.Semantic && kind === Kind.SEMANTIC_EVENT) {
      if (this.visible && this.session.ready) this.refresh();
    } else if (channel === Channel.Action && kind === Kind.TASK_UPDATE) {
      if (meta.ok === false) this.toast(meta.error || "Task update rejected.", "warn");
      if (meta && meta.task && meta.task.task_id) {
        const t = meta.task;
        const idx = this.activeTasks.findIndex(e => e.task_id === t.task_id);
        if (idx >= 0) this.activeTasks[idx] = t; else this.activeTasks.push(t);
        this.renderTasks();
      }
      if (this.visible && this.session.ready) this.refresh();
    } else if (channel === Channel.Action && kind === Kind.APPROVAL_DECISION) {
      if (meta.ok && meta.approval) {
        this.pendingApprovals = this.pendingApprovals.filter(a => a.approval_id !== meta.approval.approval_id);
        this.renderApprovals();
        this.toast(meta.approval.decision ? "Task resumed." : "Task denied.", meta.approval.decision ? "success" : "warn");
      } else {
        this.toast(meta.error || "Decision rejected.", "warn");
      }
      this.refresh();
    } else if (channel === Channel.Action && kind === Kind.APPROVAL_REQUEST) {
      const req = meta;
      if (req && req.approval_id && req.decision == null) {
        this.pendingApprovals = this.pendingApprovals.filter(a => a.approval_id !== req.approval_id);
        this.pendingApprovals.push(req);
        this.renderApprovals();
      }
    }
  }

  renderProcesses() {
    this.processCard.classList.toggle("hidden", !this.processes);
    if (!this.processes) { this.processRows.replaceChildren(); return; }
    const term = this.processFilter.value.trim().toLowerCase();
    const agentic = this.processScope.value === "agentic";
    const source = agentic ? agenticProcesses(this.processes.rows) : this.processes.rows;
    const rows = source.filter(p=>p.name.toLowerCase().includes(term) || String(p.pid).includes(term));
    const compare = {
      CPU:(a,b)=>b.cpu-a.cpu, Memory:(a,b)=>b.rss-a.rss,
      Name:(a,b)=>a.name.localeCompare(b.name), PID:(a,b)=>a.pid-b.pid,
    }[this.processSort.value];
    rows.sort((a,b)=>compare(a,b)||a.pid-b.pid);
    this.processPage = Math.max(0,Math.min(this.processPage,Math.ceil(rows.length/PAGE_SIZE)-1));
    const start=this.processPage*PAGE_SIZE;
    const page=rows.slice(start,start+PAGE_SIZE);
    this.previous.disabled = !start;
    this.next.disabled = start+page.length>=rows.length;
    const range = page.length ? `${start+1}–${start+page.length} of ${rows.length}` : agentic && !term ? "No recognized agents · select All processes to see other programs" : "No matches";
    const limit = this.processes.total > this.processes.rows.length ? ` · ${this.processes.total} on host (list limited)` : "";
    this.processCount.textContent = `${range}${limit} · Updated ${this.updated} · Every 5s`;
    this.processRows.replaceChildren(...page.map(p=>h("tr",{},
      [p.name,p.pid,p.parent,PROCESS_STATE[p.state] || p.state,`${p.cpu.toFixed(1)}%`,
        `${(p.rss/1024).toFixed(1)} MiB`,p.elapsed].map(v=>h("td",{},String(v))))));
  }

  render() {
    this.renderProcesses();
    const snap = this.snapshot;
    if (!snap) {
      this.revBadge.textContent = "rev —";
      this.provBadge.className = "badge";
      this.provBadge.textContent = "waiting";
      this.windowsList.replaceChildren(h("div", { class: "muted small" }, "No semantic snapshot received yet."));
      this.auditList.replaceChildren(h("div", { class: "muted small" }, "No action audit records in this session."));
      this.nodesBody.replaceChildren();
      this.renderLease();
      return;
    }

    const rev = typeof snap.revision === "number" ? snap.revision : snap.revision?.[0] ?? "—";
    this.revBadge.textContent = `rev #${rev}`;
    const prov = String(snap.provenance || "unknown");
    this.provBadge.className = `badge ${prov === "degraded" ? "badge-warn" : "badge-on"}`;
    this.provBadge.textContent = prov;
    const app = snap.active_app || "none";
    const win = snap.focused_window_id || "none";
    const needle = this.filterInput.value.trim().toLowerCase();
    const matched = this.nodes.filter(n=>[n.name,n.role].some(s=>s?.toLowerCase().includes(needle)));
    this.metaLine.textContent = `Active app: ${app} · Focused window: ${win} · ${snap.windows?.length ?? 0} window(s), ${matched.length} matched element(s)`;

    this.renderLease();

    const wins = Array.isArray(snap.windows) ? snap.windows : [];
    if (!wins.length) {
      this.windowsList.replaceChildren(h("div", { class: "muted small" }, prov === "degraded" ? "Window inspection unavailable. Check desktop permissions and session access." : "No windows reported."));
    } else {
      this.windowsList.replaceChildren(
        ...wins.map((w) =>
          h(
            "div",
            { class: `aether-row ${w.focused ? "is-focused" : ""}` },
            h("div", { class: "aether-row-main" }, h("strong", {}, w.title || "(untitled)"), h("span", { class: "muted small mono" }, w.app_id || "")),
            h("span", { class: "badge mono small" }, `${w.bounds.width}×${w.bounds.height}@(${w.bounds.x},${w.bounds.y})`),
          ),
        ),
      );
    }

    if (!this.auditLog.length) {
      this.auditList.replaceChildren(h("div", { class: "muted small" }, "No actions executed in this session yet."));
    } else {
      this.auditList.replaceChildren(
        ...this.auditLog.map((rec) =>
          h(
            "div",
            { class: "aether-row" },
            h("div", { class: "aether-row-main" }, h("span", { class: "mono small" }, rec.principal_id), h("span", { class: "muted small mono" }, rec.target)),
            h("span", { class: `badge small ${rec.allowed && rec.status === "succeeded" ? "badge-ok" : "badge-warn"}` }, rec.status),
          ),
        ),
      );
    }

    this.nodesBody.replaceChildren(
      ...matched.map((n) =>
        h(
          "tr",
          {},
          h("td", { class: "mono small" }, n.role),
          h("td", {}, n.name || "—"),
          h("td", { class: "muted mono small" }, n.window_id),
          h("td", { class: "muted mono small" }, n.bounds ? `${n.bounds.x},${n.bounds.y} ${n.bounds.width}×${n.bounds.height}` : "—"),
          h("td", { class: "small" }, [n.focused ? "focused" : null, n.enabled ? "enabled" : "disabled"].filter(Boolean).join(", ")),
        ),
      ),
    );

    if (!matched.length) this.nodesBody.append(h("tr", {}, h("td", {colSpan:5},
      needle ? "No matching elements." : "No accessible controls reported by the focused app.")));
    this.renderTasks();
    this.renderApprovals();
  }

  renderTasks() {
    const tasks = this.activeTasks.filter(t => t.state === "running" || t.state === "queued" || t.state === "waiting_approval");
    if (!tasks.length) {
      this.tasksBody.replaceChildren(h("div", { class: "muted small" }, "No active tasks."));
      return;
    }
    this.tasksBody.replaceChildren(
      ...tasks.map((t) => {
        const b = t.budget || {};
        const actionsLabel = `${b.actions_used ?? 0}/${b.max_actions ?? "∞"}`;
        const obsLabel = `${b.observations_used ?? 0}/${b.max_region_observations ?? "∞"}`;
        return h(
          "div",
          { class: "aether-row" },
          h("div", { class: "aether-row-main" },
            h("strong", {}, t.description || t.task_id),
            h("span", { class: "muted small mono" }, `${t.principal_id} · ${t.state}`),
          ),
          h("span", { class: "badge mono small" }, `acts: ${actionsLabel}`),
          h("span", { class: "badge mono small" }, `obs: ${obsLabel}`),
          h("button", {
            class: "btn btn-sm btn-danger", type: "button",
            title: "Block future task actions. Running processes continue.",
            onclick: () => this.session.send(Channel.Action, Kind.TASK_UPDATE, { task_id: t.task_id, new_state: "cancelled" }),
          }, "Cancel task"),
        );
      }),
    );
  }

  renderApprovals() {
    const pending = this.pendingApprovals.filter(a => a.decision == null);
    if (!pending.length) {
      this.approvalsBody.replaceChildren(h("div", { class: "muted small" }, "No pending approvals."));
      return;
    }
    this.approvalsBody.replaceChildren(
      ...pending.map((a) =>
        h(
          "div",
          { class: "aether-row" },
          h("div", { class: "aether-row-main" },
            h("strong", {}, a.summary || a.action_id),
            h("span", { class: "muted small mono" }, `task: ${a.task_id}`),
          ),
          h("button", { class: "btn btn-sm btn-ok", type: "button", disabled: this.session.observer, onclick: () => this.sendApprovalDecision(a.approval_id, true) }, "✅ Approve"),
          h("button", { class: "btn btn-sm btn-danger", type: "button", disabled: this.session.observer, onclick: () => this.sendApprovalDecision(a.approval_id, false) }, "❌ Deny"),
        ),
      ),
    );
  }

  sendApprovalDecision(approvalId, approved) {
    if (!this.session.ready) return;
    this.session.send(Channel.Action, Kind.APPROVAL_DECISION, { approval_id: approvalId, approved });
  }

  renderLease() {
    const lease = this.lease;
    if (!lease) {
      this.leaseBadge.className = "badge badge-ok";
      this.leaseBadge.textContent = "Lease: HumanOnly";
      return;
    }
    const mode = String(lease.mode || "human_only");
    const owner = lease.owner_id ? ` (${lease.owner_id})` : "";
    const isAgent = mode !== "human_only";
    this.leaseBadge.className = `badge ${isAgent ? "badge-warn" : "badge-ok"}`;
    this.leaseBadge.textContent = `Lease: ${mode}${owner}`;
  }

  destroy() {
    clearInterval(this.poll);
    clearTimeout(this.queuedRefresh);
    clearTimeout(this.refreshTimeout);
  }
}
