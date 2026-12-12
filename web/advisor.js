import { api } from "./api.js";
import { h } from "./ui.js";

const priority = "What needs my attention first, and why?";
const challenge = "What could prove this diagnosis wrong? Pick one discriminating check.";
const capacity = "Which work looks blocked or stalled? Suggest one next step.";

export function overview(devices, tasks) {
  const summary = {hosts:devices.length, online:devices.filter(d=>d.online).length,
    alerts:devices.reduce((n,d)=>n+(d.alerts||[]).length,0),
    work:{}, reports:[]};
  for (const t of tasks) {
    const key = t.blocked ? "blocked" : t.stalled ? "stalled" : t.scheduled ? "scheduled" : t.status;
    summary.work[key] = (summary.work[key] || 0)+1;
  }
  const revisions = new Map();
  devices.forEach((d,i)=>{
    const recent = new Set();
    for (const r of [...(d.test_runs||[])].sort((a,b)=>b.finished_at-a.finished_at)) {
      if (recent.has(r.suite)) continue;
      recent.add(r.suite);
      if (r.revision && !revisions.has(r.revision)) revisions.set(r.revision,revisions.size+1);
      summary.reports.push({host:i+1,online:d.online,revisionAlias:revisions.get(r.revision),
        suite:r.suite,passed:r.passed,failed:r.failed,
        skipped:r.skipped,finished_at:r.finished_at});
    }
  });
  summary.reports.sort((a,b)=>Number(!!b.failed)-Number(!!a.failed)||b.finished_at-a.finished_at);
  summary.omitted = Math.max(0,summary.reports.length-12);
  summary.reports = summary.reports.slice(0,12);
  return summary;
}

export async function askDesqlo(stepUp, snapshot, draft, labels=null) {
  const dialog=h("dialog",{class:"task-dialog advisor","aria-label":"Ask Desqlo",onclose:()=>dialog.remove()});
  const close=h("button",{class:"btn btn-ghost",onclick:()=>dialog.close()},"Close");
  const status=h("div",{class:"muted",role:"status"},"Checking AI settings…");
  const controls=h("div",{class:"modal-actions"},close);
  const form=h("div",{class:"task-form"},h("h2",{},"Ask Desqlo"),status,controls);
  dialog.append(form);
  document.body.append(dialog);
  dialog.showModal();
  try {
    const info=await api.advisor();
    if (!info.enabled) {
      status.textContent="AI is off. Configure DESQLO_AI_ORIGIN, DESQLO_AI_MODEL and DESQLO_AI_KEY_FILE on the gateway. No data sent.";
      return;
    }
    const budget = remaining => info.model+" · "+info.origin+" · "+remaining+(remaining===1?" request":" requests")+" left today (UTC)";
    status.textContent=budget(info.remaining);
    const question=h("textarea",{class:"input",rows:2,maxlength:600});
    question.value=!labels?challenge:priority;
    const evidence=h("textarea",{class:"input",rows:7,maxlength:6000,spellcheck:"false"});
    evidence.value=JSON.stringify(snapshot,null,2);
    const local = labels && [...new Set(snapshot.reports.map(r=>r.host))].map(id=>"Host "+id+" = "+labels[id-1]).join(" · ");
    const answer=h("div",{"aria-live":"polite",class:"advisor-answer"});
    const send=h("button",{class:"btn task-primary",disabled:!info.remaining,onclick:async()=>{
      const payload={origin:info.origin,model:info.model,question:question.value,evidence:evidence.value};
      send.disabled=true;
      controls.querySelector("[data-followup]")?.remove();
      answer.textContent="Checking authorization…";
      try {
        await stepUp();
        if (!dialog.open) return;
        answer.textContent="Analyzing…";
        const data=await api.ask(payload);
        info.remaining=data.remaining;
        status.textContent=budget(data.remaining);
        answer.textContent="AI suggestion"+(data.tokens ? " · "+data.tokens+" tokens" : "")+"\n\n"+data.answer;
        controls.prepend(h("button",{class:"btn",dataset:{followup:""},onclick:()=>{
          dialog.close();
          draft(data.answer);
        }},"Draft task"));
      } catch(err) {
        answer.textContent=err.message+" Check usage before retrying.";
      } finally {
        send.disabled=!info.remaining;
        if(dialog.open) answer.scrollIntoView({block:"nearest"});
      }
    }},"Ask once");
    controls.append(send);
    form.insertBefore(h("div",{class:"advisor-options"},[priority,challenge,capacity].map((q,i)=>
      h("button",{class:"btn btn-sm",onclick:()=>{question.value=q;}},["Prioritize","Challenge","Find blockers"][i]))),controls);
    controls.before(h("label",{class:"field"},"Question",question),
      h("details",{},h("summary",{},labels ? "Review evidence · "+snapshot.hosts+" hosts · "+snapshot.alerts+" alerts · "+snapshot.reports.length+" reports" : "Review evidence · host IDs and commit hashes included"),
        h("label",{class:"field"},"Evidence to share",evidence)),
      local ? h("small",{class:"muted"},"Local only · "+local) : "",
      h("details",{},h("summary",{},"System instructions"),info.policy),
      h("small",{class:"muted"},"One paid or local request · up to 600 output tokens. Check identifiers before sending. No tools or automatic actions."),answer);
  } catch(err) { status.textContent=err.message; }
}
