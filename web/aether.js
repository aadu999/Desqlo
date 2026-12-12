// Aether supervision tab: semantic environment inspection, control lease status,
// immediate human takeover (`HUMAN_TAKEOVER`), and bounded host audit log.

import { Channel, Kind } from "./protocol.js";
import { h } from "./ui.js";

const QUERY_DEBOUNCE_MS = 180;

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
    this.filterTimer = 0;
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

    const body = h(
      "div",
      { class: "aether-scroll" },
      this.metaLine,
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
    if (this.session.ready) {
      this.ensureSubscribed();
      this.refresh();
    }
  }

  hide() {
    this.visible = false;
  }

  onSessionReady() {
    if (this.visible) {
      this.ensureSubscribed();
      this.refresh();
    }
  }

  onSessionLost() {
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
    clearTimeout(this.filterTimer);
    this.filterTimer = setTimeout(() => {
      if (this.session.ready) this.refresh();
      else this.render();
    }, QUERY_DEBOUNCE_MS);
  }

  refresh() {
    if (!this.session.ready) return;
    const text = this.filterInput.value.trim();
    const query = { max_nodes: 256 };
    if (text) query.name_contains = text;
    this.session.send(Channel.Semantic, Kind.SEMANTIC_QUERY, {
      req_id: this.reqId++,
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

  render() {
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
    this.metaLine.textContent = `Active app: ${app} · Focused window: ${win} · ${snap.windows?.length ?? 0} window(s), ${this.nodes.length} matched element(s)`;

    this.renderLease();

    const wins = Array.isArray(snap.windows) ? snap.windows : [];
    if (!wins.length) {
      this.windowsList.replaceChildren(h("div", { class: "muted small" }, prov === "degraded" ? "Degraded/headless mode (no GUI windows observed; PTY shell and file tools remain active)." : "No windows reported."));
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
      ...this.nodes.map((n) =>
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
    clearTimeout(this.filterTimer);
  }
}
