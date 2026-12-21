import { labels } from "./catalog.js";
import { experimentPanel } from "./experiments.js";
import { h, formatRelative, toast } from "./ui.js";

export function describeAlert(alert) {
  if (alert === "offline") return "Offline";
  if (alert === "quarantined") return "Quarantined";
  if (alert === "heartbeat_overdue") return "Heartbeat overdue";
  if (alert.failed) return alert.failed + " failed";
  if (alert.no_tests) return alert.no_tests + " ran no tests";
  if (alert.results_overdue) return alert.results_overdue + " results over 24h old";
  return "Unknown alert";
}

// A continuing alert is a single episode. Count openings per device and exact alert.
export function incidentHistory(devices, now=Math.floor(Date.now()/1000)) {
  const rows=[],counts=new Map();
  for (const device of devices) {
    for (const episode of device.incidents||[]) {
      const key=JSON.stringify([device.id,episode.alert]);
      if (episode.opened>=now-30*86400 && episode.opened<=now) {
        counts.set(key,(counts.get(key)||0)+1);
      }
      rows.push({...episode,device,key});
    }
  }
  rows.sort((a,b)=>b.opened-a.opened);
  return {rows,counts};
}

export function fleetSnapshot(devices) {
  const alerts = devices.flatMap(d => (d.alerts || []).map(a => ({
    device: d, text: describeAlert(a), key: JSON.stringify([d.id, a]),
  })));
  const runs = devices.flatMap(d => (d.test_runs || []).map(r => ({ ...r, device: d })));
  runs.sort((a, b) => b.finished_at - a.finished_at);
  return { alerts, runs };
}

export function commandCenter(resetFilters, investigate, ask, recover) {
  const stats = h("div", { class: "fleet-stats" });
  const issues = h("div", { class: "fleet-alerts" });
  const summary = h("summary");
  const rows = h("div");
  const history = h("details", { class: "fleet-history" }, summary, rows);
  const incidentSummary=h("summary");
  const incidentRows=h("div");
  const incidents=h("details",{class:"incident-history"},incidentSummary,incidentRows);
  const status = h("span", { class: "small muted" }, "Checking fleet…");
  const jumpDevices = h("button", { class: "jump-devices", type: "button", onclick: () => {
    const heading = document.getElementById("devices-title");
    heading?.focus({preventScroll:true});
    heading?.scrollIntoView({block:"start"});
  }}, "Devices ↓");
  const root = h("section", { class: "fleet" },
    h("div", { class: "section-head" }, h("div", {class:"fleet-title"}, h("h1", {}, "Command center"),
      h("div", {class:"fleet-links"}, status, jumpDevices))),
    stats, issues, h("div", {class:"fleet-actions"}, incidents, history,
    h("button",{class:"btn btn-sm",onclick:()=>recover()}, icon("clock"), "Recovery log")));
  let previous;
  let lastRuns;
  function jump(d) {
    resetFilters();
    const target = document.getElementById("host-" + d.id);
    target?.focus();
    target?.scrollIntoView({ block: "center", behavior: "auto" });
  }
  const host = d => h("button", { class: "btn btn-sm", onclick: () => jump(d), title: d.hostname }, d.label);
  function update(devices) {
    const { alerts, runs } = fleetSnapshot(devices);
    const keys = new Set(alerts.map(a => a.key));
    if (previous) {
      const opened = alerts.filter(a => !previous.has(a.key)).length;
      const cleared = [...previous].filter(key => !keys.has(key)).length;
      if (opened || cleared) toast(`Fleet alerts · ${opened} new · ${cleared} cleared`, opened ? "error" : "success");
    }
    previous = keys;
    const metric = (symbol, title, value, tone = "") => h("div", {},
      h("span", {class: "metric-icon " + symbol}, icon(symbol)),
      h("div", {}, h("span", { class: "muted" }, title), h("strong", { class: tone }, value)));
    stats.replaceChildren(
      metric("monitor", "Online", devices.filter(d => d.online).length + " / " + devices.length),
      metric("bell", "Active alerts", alerts.length, alerts.length ? "attention" : ""),
      metric("pulse", "Reporting hosts", devices.filter(d => d.test_runs?.length).length),
      metric("tests", "Test runs", runs.length));
    const memory=incidentHistory(devices);
    incidents.classList.toggle("hidden",!memory.rows.length);
    const repeats=[...memory.counts.values()].filter(n=>n>1).length;
    incidentSummary.replaceChildren("Incident history (" + memory.rows.length + ")",
      h("span", {class:"recurrence"}, " · " + repeats + " recurring in 30 days"));
    incidentRows.replaceChildren(...memory.rows.slice(0,50).map(r=>h("div",{class:"fleet-row"},
      host(r.device),h("strong",{},describeAlert(r.alert)),
      h("time",{class:"muted"},new Date(r.opened*1000).toLocaleString()),
      h("span",{class:r.cleared===null?"attention":"muted"},r.cleared===null?"Open":
        "Cleared after "+Math.max(1,Math.round((r.cleared-r.opened)/60))+" min"),
      r.alert.failed && h("button",{class:"btn btn-sm",onclick:()=>recover(r)},"View incident"))),
      h("small",{class:"muted"},"Latest 50 observations. Cleared means the alert stopped appearing. Verify any repair separately."));
    const openFailures=new Map(memory.rows.filter(r=>r.cleared===null && r.alert.failed).map(r=>[r.key,r]));
    issues.replaceChildren(...alerts.map(a => h("div", { class: "fleet-row" },
      icon("bell"), h("strong", { class: "attention" }, a.text), host(a.device),
      (memory.counts.get(a.key)>1) && h("span",{class:"badge"},memory.counts.get(a.key)+" openings in 30 days"),
      openFailures.has(a.key) && h("button",{class:"btn btn-sm",onclick:()=>recover({...openFailures.get(a.key),recurring:memory.counts.get(a.key)>1})},
        memory.counts.get(a.key)>1?"Review recurrence":"Track recovery"),
      h("span", { class: "muted" }, "Last seen " + formatRelative(a.device.last_seen_at)))));
    const runKey = JSON.stringify(runs.map(({device, ...run}) => [device.id, device.label, device.hostname, device.online, device.quarantined, run]));
    if (lastRuns === runKey) return;
    lastRuns = runKey;
    summary.textContent = "Test history (" + runs.length + ")";
    rows.replaceChildren(
      ...runs.map(r => h("div", { class: "fleet-row" }, host(r.device),
        h("strong", {}, r.suite),
        r.revision && h("code", { title: r.revision }, r.revision.slice(0, 10)),
        h("span", { class: r.failed || !r.passed ? "attention" : "success" },
          `${r.passed} passed · ${r.failed} failed · ${r.skipped} skipped`),
        (r.failed > 0 || !r.passed) && h("button", { class:"btn btn-sm", onclick:()=>investigate(r) }, "Investigate"),
        h("time", { class: "muted" }, new Date(r.finished_at * 1000).toLocaleString()),
        r.failed > 0 && experimentPanel(h,r,runs,investigate,ask))),
      ...(!runs.length ? [h("p", { class: "muted" }, "No test reports yet. Configure DESQLO_TEST_REPORT on a host and import JUnit results.")] : []));
  }
  status.title = "Refreshes every five seconds";
  return { root, update,
    freshness(ok) {
      status.textContent = ok ? "Updated " + new Date().toLocaleTimeString() : "Refresh failed · data may be stale";
      status.className = ok ? "small muted" : "small attention";
    },
  };
}

const icons = {
  terminal: "M4 5h16v14H4zM7 9l3 3-3 3m6 0h4",
  folder: "M2 6a2 2 0 0 1 2-2h6l2 3h8a2 2 0 0 1 2 2v9a2 2 0 0 1-2 2H4a2 2 0 0 1-2-2zM2 10h20",
  spark: "M10 4Q11 12 19 13Q11 14 10 22Q9 14 1 13Q9 12 10 4ZM19 2v6m-3-3h6",
  clock: "M3 12a9 9 0 1 0 3-6.7L3 8m0-5v5h5m4-1v5l4 2",
  grid: "M3 3h7v7H3zM14 3h7v7h-7zM3 14h7v7H3zM14 14h7v7h-7z",
  list: "M3 5h2m4 0h12M3 12h2m4 0h12M3 19h2m4 0h12",
  monitor: "M4 4h16q2 0 2 2v10q0 2-2 2H4q-2 0-2-2V6q0-2 2-2M12 18v3m-4 0h8",
  pulse: "M2 12h5l3-9 4 18 3-9h5",
  bell: "M18 9a6 6 0 0 0-12 0c0 6-3 6-3 8h18c0-2-3-2-3-8M10 21h4",
  tests: "M8 3H5a2 2 0 0 0-2 2v14a2 2 0 0 0 2 2h14a2 2 0 0 0 2-2V5a2 2 0 0 0-2-2h-3M8 2h8v4H8zM8 13l3 3 5-6",
  search: "M17 10a7 7 0 1 1-14 0 7 7 0 1 1 14 0M15 15l6 6",
  key: "M15 15a6 6 0 1 0-6-6l-7 7v6h5v-3h3v-3zM15 9h.1",
  arrow: "M5 12h14m-6-6 6 6-6 6",
  settings: "M3 7h4m4 0h10M3 17h10m4 0h4M11 7a2 2 0 1 1-4 0 2 2 0 1 1 4 0M17 17a2 2 0 1 1-4 0 2 2 0 1 1 4 0",
};

export function icon(name) {
  const ns = "http://www.w3.org/2000/svg";
  const svg = document.createElementNS(ns, "svg");
  const path = document.createElementNS(ns, "path");
  path.setAttribute("d", icons[name]);
  for (const [key, value] of Object.entries({viewBox:"0 0 24 24", width:18, height:18, fill:"none",
    stroke:"currentColor", "stroke-width":1.7, "stroke-linecap":"round", "stroke-linejoin":"round", "aria-hidden":"true"})) svg.setAttribute(key, value);
  svg.append(path);
  return svg;
}

export function deviceFilters(grid) {
  const input = h("input", { type: "search", placeholder: "Search devices", "aria-label": "Search devices by name, host, OS or agent", oninput: apply });
  const select = h("select", { "aria-label": "Filter devices", onchange: apply },
    ...[["all","All devices"],["online","Online"],["offline","Offline"],["alerts","Needs attention"],["quarantined","Quarantined"]]
      .map(([value,label]) => h("option", {value}, label)));
  const count = h("span", { class: "fleet-count", role: "status" });
  const layouts = h("div", {class:"layouts", role:"group", "aria-label":"Device layout"});
  function layout(mode) {
    grid.classList.toggle("compact", mode === "list");
    for (const button of layouts.children) {
      button.setAttribute("aria-pressed", String(button.dataset.mode === mode));
    }
  }
  for (const mode of ["grid", "list"]) {
    const title = mode === "grid" ? "Card view" : "Compact list";
    layouts.append(h("button", {type:"button", class:"btn", title, "aria-label":title, dataset:{mode},
      onclick: () => {
        layout(mode);
        try { localStorage.setItem("desqlo.layout", mode); } catch { /* session only */ }
      }}, icon(mode)));
  }
  let initial;
  try { initial = localStorage.getItem("desqlo.layout"); } catch { /* storage blocked */ }
  layout(initial === "list" ? "list" : "grid");
  const root = h("div", { class: "device-tools" }, h("h2", {id:"devices-title", tabIndex:-1}, "Devices"), count, h("span", {class:"spacer"}),
    h("label", { class: "fleet-search" }, icon("search"), input), select, layouts);
  const empty = h("div", {class:"empty"}, "No matching devices. ", h("button", { class:"btn", onclick: () => { reset(); input.focus(); } }, "Clear filters"));
  let devices = [];
  function apply() {
    const query = input.value.trim().toLowerCase();
    let visible = 0;
    for (const d of devices) {
      const card = document.getElementById("host-" + d.id);
      if (!card) continue;
      const status = select.value;
      const tools = (d.capabilities || []).filter(c=>c.startsWith("agent-cli:"))
        .map(c=>c.slice(10)).filter(key=>Object.hasOwn(labels,key))
        .flatMap(key=>[key,labels[key],key === "antigravity" ? "agy" : ""]);
      const show = (status === "all" || (status === "alerts" && (d.alerts?.length || card.dataset.mismatch))
        || (status === "quarantined" && d.quarantined)
        || (status === "online" && d.online) || (status === "offline" && !d.online && !d.quarantined))
        && [d.label,d.hostname,d.os,...tools].some(v => v?.toLowerCase().includes(query));
      card.classList.toggle("hidden", !show);
      if (show) visible++;
    }
    count.textContent = visible === devices.length ? String(visible) : visible + " of " + devices.length;
    if (!visible && devices.length) grid.append(empty);
    else empty.remove();
  }
  function reset() { input.value = ""; select.value = "all"; apply(); }
  return { root, reset, update(rows) { devices = rows; apply(); } };
}
