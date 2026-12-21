// Use authenticated gateway evidence only. A report ID identifies summary content.
import {comparisons} from "./experiments.js";
import {h} from "./ui.js";

export function identity({device,alert,opened}) {
  return [device.id,alert.failed,opened];
}

export function resolveIncident(devices,key) {
  if (!Array.isArray(key) || key.length!==3) return;
  const [id,suite,opened]=key;
  const device=devices.find(d=>d.id===id);
  const rows=device?.incidents?.filter(i=>i.alert.failed===suite && i.opened===opened);
  if (rows?.length===1) return {...rows[0],device};
}

const stamp=s=>Number.isSafeInteger(s) && s>0 ? new Date(s*1000).toLocaleString() : "Unknown";
const summary=r=>r.passed+" passed · "+r.failed+" failed · "+r.skipped+" skipped";

export function freshness(e,now) {
  if (!e?.run) return "Report unavailable";
  const t=e.run.finished_at;
  if (!Number.isSafeInteger(t) || !Number.isSafeInteger(e.received_at)) return "Timing unknown";
  if (t>e.received_at || e.received_at>now) return "Check report clock";
  if (now-t>86400) return "Report stale";
  if (!e.run.revision) return "Revision unknown";
  return "";
}

export function latest(device,suite) {
  const rows=(device.reports||[]).filter(e=>e.run.suite===suite).sort((a,b)=>b.run.finished_at-a.run.finished_at);
  const first=rows[0];
  return {first,ambiguous:rows.some(r=>r.run.finished_at===first.run.finished_at && r.report_id!==first.report_id)};
}

export function nextCheck(incident,devices,now) {
  const {device,failure}=incident;
  const limits="Test selection, runner and fixture are unknown. Confirm them before comparing.";
  if (device.quarantined || freshness(failure,now) || !failure.run.failed || failure.run.skipped)
    return {check:"Get a fresh, complete failure report with a revision before comparing.",limits};
  const anchor={...failure.run,device};
  const runs=devices.flatMap(d=>(d.reports||[]).filter(e=>!freshness(e,now))
    .map(e=>({...e.run,device:d}))).sort((a,b)=>b.finished_at-a.finished_at);
  const plan=comparisons(anchor,[anchor,...runs],now)[0];
  if (!plan) return {check:"No comparable passing reference. Check another bench with the same suite, total and no skips.",limits};
  const {base,next,conflict}=plan;
  // Keep the full pair available even when their short names collide.
  const short=rev=>rev.slice(0,10);
  const name=short(base.revision)===short(anchor.revision) ? rev=>rev : short;
  const reference=base.device.label+" passed on "+name(base.revision)+" · "+stamp(base.finished_at);
  let check;
  if (conflict) check="Conflicting results. Repeat the disputed run under the same conditions.";
  else if (!next) check="No missing check on an online bench. Review the run history and environment differences.";
  else {
    const target=devices.find(d=>d.id===next.device);
    check="Run "+next.suite+" on "+target.label+" at "+name(next.revision)+" through CI.";
  }
  return {check,reference,limits,plan};
}

function comparisonDetails({matrix,next}) {
  const [opening,,peer]=matrix;
  const cell=({device,revision,state})=>{
    const proposed=next && device.id===next.device && revision===next.revision;
    return h("td",{"data-state":proposed?"next":state},proposed?"Next":state);
  };
  const row=(x,y)=>h("tr",{},
    h("th",{scope:"row"},x.device.label,!x.device.online && h("small",{},"Offline")),cell(x),cell(y));
  const onPeer=next?.device===peer.device.id;
  return h("details",{class:"bench-comparison"},
    h("summary",{},next?"Why this check?":"Compare bench reports"),
    h("table",{"aria-label":"Bench results by revision"},
      h("thead",{},h("tr",{},["Bench","Build X","Build Y"].map(t=>h("th",{scope:"col"},t)))),
      h("tbody",{},row(matrix[0],matrix[1]),row(matrix[2],matrix[3]))),
    h("code",{},"X · "+opening.revision),
    h("code",{},"Y · "+matrix[3].revision),
    next && h("p",{},h("b",{},"If it passes"),onPeer
      ? " · Build X gave different results on the two benches. Compare their setups."
      : " · The two builds gave different results on the original bench. Compare build changes."),
    next && h("p",{},h("b",{},"If it fails"),onPeer
      ? " · Both benches failed on X. Check what they share on that build."
      : " · The original bench failed on both builds. Check its setup and fixture."),
    h("small",{},"Only fresh reports count. Missing means no eligible report. These patterns cannot establish a cause."));
}

export function evidence(title,e) {
  if (!e?.run) return h("p",{class:"muted"},title+" · unavailable");
  return h("details",{class:"incident-evidence"},
    h("summary",{},title+" · "+summary(e.run)),
    h("code",{},e.run.revision||"Revision unknown"),
    h("small",{},"Reported "+stamp(e.run.finished_at)+" · Received "+stamp(e.received_at)),
    h("code",{},"Report "+(e.report_id||"unknown")));
}

export function incidentView(incident,devices,matched=false) {
  const {device,alert,opened,failure}=incident;
  const now=Math.floor(Date.now()/1000);
  const {first,ambiguous}=latest(device,alert.failed);
  const warning=ambiguous ? "Ambiguous latest reports" : freshness(first,now);
  const same=first && failure && first.report_id===failure.report_id;
  const {check,reference,limits,plan}=matched
    ? {check:"Review the recorded rerun below. A matching summary cannot establish root cause."}
    : warning ? {check:"Resolve the latest report status before comparing."} : nextCheck(incident,devices,now);
  return h("section",{class:"incident-panel"},
    h("div",{class:"incident-badges"},
      h("strong",{},incident.cleared===null?"Test failed":"Alert ended · check recovery"),
      !device.online && h("strong",{},"Host offline"),
      device.quarantined && h("strong",{},"Quarantined"),
      warning && h("strong",{},warning)),
    h("h3",{},device.label+" / "+alert.failed),
    h("small",{},"Opened "+stamp(opened)),
    h("code",{},failure?.run.revision||"Opening revision unknown"),
    h("small",{},"Opening report received "+stamp(failure?.received_at)),
    !same && h("small",{},"Last report received "+stamp(first?.received_at)),
    evidence("Opening failure",failure),
    !same && first && evidence(ambiguous?"One tied report":"Latest report",first),
    h("aside",{},h("strong",{},"Next check"),h("p",{},check),
      reference && h("small",{},reference),limits && h("small",{},limits),
      plan && comparisonDetails(plan)));
}
