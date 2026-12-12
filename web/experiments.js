// Predictions for [failing host × reference revision, reference host × failing revision].
const patterns = [
  ["Host alone", true, false],
  ["Revision alone", false, true],
  ["Only this pairing", false, false],
  ["Either factor", true, true],
];

const full = /^(?:[a-f0-9]{40}|[a-f0-9]{64})$/;
const count = r => r.passed + r.failed;
const fresh = (r, now) => r.finished_at <= now && now - r.finished_at <= 86400;
const name = r => r.device.label + " · " + r.revision.slice(0,10);

// Scope every conclusion to one selected pair. Never infer the identities of tests
// from equal totals, or discard a conflicting rerun in favor of the latest answer.
export function comparisons(anchor, runs, now = Math.floor(Date.now()/1000)) {
  const eligible = r => r.suite === anchor.suite && full.test(r.revision) &&
    !r.device.quarantined && fresh(r,now);
  if (!eligible(anchor) || !anchor.failed || anchor.skipped) return [];
  const recent = runs.filter(eligible);
  const cells = new Map();
  const key = r => JSON.stringify([r.device.id,r.revision]);
  for (const r of recent) {
    if (!cells.has(key(r))) cells.set(key(r),[]);
    cells.get(key(r)).push(r);
  }
  function read(device,revision) {
    const rows = cells.get(key({device,revision})) || [];
    const mixed = rows.some(r => count(r) !== count(anchor) || r.skipped ||
      Boolean(r.failed) !== Boolean(rows[0].failed));
    return { device, revision, state: mixed ? "Conflict" :
      !rows.length ? "Missing" : rows[0].failed ? "Fail" : "Pass" };
  }
  const results = [];
  for (const rows of cells.values()) {
    const base = rows.find(r=> !r.failed && !r.skipped && count(r) === count(anchor));
    if (!base || base.device.id === anchor.device.id || base.revision === anchor.revision) continue;
    const matrix = [read(anchor.device,anchor.revision), read(anchor.device,base.revision),
      read(base.device,anchor.revision), read(base.device,base.revision)];
    const conflict = matrix.some(c=>c.state==="Conflict");
    const matches = conflict ? [] : patterns.filter(p => [1,2].every(i =>
      matrix[i].state==="Missing" || (matrix[i].state==="Fail") === p[i]));
    // Each missing crossover bisects the remaining patterns. Prefer a live peer.
    const i = [2,1].find(i=>matrix[i].state==="Missing" && matrix[i].device.online);
    const next = !conflict && i ? {
      device:matrix[i].device.id, revision:matrix[i].revision, suite:anchor.suite,
      passRulesOut:matches.filter(p=>p[i]).map(p=>p[0]),
      failRulesOut:matches.filter(p=>!p[i]).map(p=>p[0]),
    } : null;
    results.push({base,matrix,conflict,next,remaining:matches.map(p=>p[0])});
  }
  return results;
}

export function experimentPanel(h, anchor, runs, investigate, ask) {
  const panel = h("details",{class:"experiment"},h("summary",{},"Challenge the diagnosis"));
  panel.ontoggle = () => {
    if (!panel.open) return;
    panel.replaceChildren(panel.firstChild);
    fill(panel,h,anchor,runs,investigate,ask);
  };
  return panel;
}

function fill(panel,h,anchor,runs,investigate,ask) {
  const plans = comparisons(anchor,runs);
  if (!plans.length) {
    panel.append(h("p",{},"Need a recent passing run on another host at another full commit. Use the same suite and total, no skips, both within 24 hours. Quarantined devices are excluded."));
    return;
  }
  const select = h("select",{class:"select","aria-label":"Passing comparison"},
    plans.map(({base},i)=>h("option",{value:String(i)},name(base))));
  const body = h("div");
  panel.append(h("label",{},"Passing comparison",select),body);
  function render() {
    const {base,matrix,conflict,next,remaining} = plans[Number(select.value)];
    const grid = h("table",{},h("thead",{},h("tr",{},h("th",{},"Host / commit"),
      [anchor,base].map(r=>h("th",{title:r.revision},r.revision.slice(0,10))))),
      h("tbody",{},[anchor,base].map((r,i)=>h("tr",{},h("th",{title:r.device.id},r.device.label),
        matrix.slice(2*i,2*i+2).map(c=>h("td",{class:c.state==="Pass"?"success":c.state==="Missing"?"muted":"attention"},c.state))))));
    const cells = matrix.map(c=>({device:c.device.id,revision:c.revision,state:c.state}));
    const target = next && matrix.find(c=>c.device.id===next.device && c.revision===next.revision);
    body.replaceChildren(grid);
    if (conflict) {
      body.append(h("p",{class:"attention"},"Conflicting outcomes, skipped tests or changed totals. Check repeatability and test selection before attributing this failure."));
    } else {
      body.append(h("p",{},"Consistent patterns · " + remaining.join(" / ")));
      if (next) body.append(
        h("strong",{},"Next check · " + name(target)),
        h("p",{},"Pass rules out " + next.passRulesOut.join(" and ") + ". Fail rules out " + next.failRulesOut.join(" and ") + "."),
        h("button",{class:"btn",onclick:()=>investigate(anchor,{cells,next})},"Draft cross-check"));
      else if (remaining.length>1) body.append(h("p",{},"The missing checks require an offline host."));
    }
    if (ask) body.append(h("button",{class:"btn",onclick:()=>ask({suite:anchor.suite,cells,remaining,next,conflict})},"Ask Desqlo"));
    body.append(h("small",{class:"muted"},"Four possible patterns for this pair over 24 hours. Equal counts cannot confirm identical tests. Verify the suite and environment independently. No causal proof or execution."));
  }
  select.onchange = render;
  render();
}
