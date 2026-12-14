import { incidentHistory } from "./fleet.js";
import { workflows } from "./mission.js";
import { api } from "./api.js";
import { h } from "./ui.js";

export function providerPicker(info, changed=()=>{}) {
  const choices=info.providers?.length ? info.providers : [{origin:info.origin,model:info.model}];
  const select=h("select",{class:"input","aria-label":"AI provider"},
    choices.map((item,index)=>h("option",{value:String(index)},item.model+" · "+item.origin)));
  select.onchange=()=>{
    const {origin,model}=choices[select.selectedIndex];
    Object.assign(info,{origin,model});
    changed();
  };
  return select;
}

export function providerSetup() {
  return h("section",{class:"field"},h("h3",{},"AI providers"),
    h("p",{},"On the gateway computer, open Desqlo Server → AI providers. Choose OpenAI, Anthropic, Gemini, NVIDIA or Groq and enter your model ID and API key there."),
    h("small",{class:"muted"},"Reopen Ask Desqlo to detect saved models. Keys stay on the gateway. For another OpenAI-compatible service, configure DESQLO_AI_ORIGIN, DESQLO_AI_MODEL and DESQLO_AI_KEY_FILE on the server."));
}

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
  const {counts}=incidentHistory(devices);
  summary.recurringAlerts30d=[...counts.values()].filter(n=>n>1).length;
  const revisions = new Map();
  devices.forEach((d,i)=>{
    const recent = new Set();
    for (const r of [...(d.test_runs||[])].sort((a,b)=>b.finished_at-a.finished_at)) {
      if (recent.has(r.suite)) continue;
      recent.add(r.suite);
      if (r.revision && !revisions.has(r.revision)) revisions.set(r.revision,revisions.size+1);
      summary.reports.push({host:i+1,online:d.online,revisionAlias:revisions.get(r.revision),
        suite:r.suite,passed:r.passed,failed:r.failed,
        failureOpenings30d:counts.get(JSON.stringify([d.id,{failed:r.suite}]))||0,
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
      status.textContent="AI is off. No data sent.";
      controls.before(providerSetup());
      return;
    }
    const budget = remaining => info.model+" · "+info.origin+" · "+remaining+(remaining===1?" request":" requests")+" left today (UTC)";
    status.textContent=budget(info.remaining);
    const question=h("textarea",{class:"input",rows:2,maxlength:600});
    question.value=!labels?challenge:priority;
    const evidence=h("textarea",{class:"input",rows:7,maxlength:6000,spellcheck:"false"});
    evidence.value=JSON.stringify(snapshot,null,2);
    const local = labels && [...new Set(snapshot.reports.map(r=>r.host))].map(id=>"Host "+id+" = "+labels[id-1]).join(" · ");
    const planning=h("input",{type:"checkbox"});
    const policy=h("p",{},info.policy);
    const answer=h("div",{"aria-live":"polite",class:"advisor-answer"});
    function invalidate() {
      controls.querySelector("[data-followup]")?.remove();
      answer.replaceChildren();
    }
    const picker=providerPicker(info,()=>{status.textContent=budget(info.remaining);invalidate();});
    controls.before(h("label",{class:"field"},"AI provider",picker));
    question.oninput=evidence.oninput=invalidate;
    const send=h("button",{class:"btn task-primary",disabled:!info.remaining,onclick:async()=>{
      const payload={plan:planning.checked,origin:info.origin,model:info.model,question:question.value,evidence:evidence.value};
      if (!payload.question.trim()) {
        answer.textContent="Enter a question or goal first.";
        question.focus();
        return;
      }
      send.disabled=true;
      planning.disabled=picker.disabled=true;
      controls.querySelector("[data-followup]")?.remove();
      answer.textContent="Checking authorization…";
      try {
        await stepUp();
        if (!dialog.open) return;
        answer.textContent="Analyzing…";
        const data=await api.ask(payload);
        info.remaining=data.remaining;
        status.textContent=budget(data.remaining);
        if (question.value!==payload.question || evidence.value!==payload.evidence) {
          answer.textContent="Your inputs changed during analysis. Review them before sending a new request.";
          return;
        }
        if (payload.plan) {
          const plan=data.proposal;
          if (!plan || !Object.hasOwn(workflows,plan.workflow)) {
            answer.textContent="The provider returned an invalid plan. Nothing was queued. Check your remaining allowance before retrying.";
            return;
          }
          const workflow=workflows[plan.workflow];
          answer.replaceChildren(h("strong",{},plan.title),
            h("div",{class:"planner-route"},workflow.name+" · "+workflow.claims+" claims"),
            h("p",{},plan.reason),
            h("strong",{},"Evidence to gather"),h("p",{},plan.missing),
            h("strong",{},"Acceptance criteria"),h("p",{},plan.criteria),
            h("small",{class:"muted"},"Check the draft and worker assignments before launching."+(data.tokens ? " · "+data.tokens+" planner tokens" : "")));
          controls.prepend(h("button",{class:"btn task-primary",dataset:{followup:""},onclick:()=>{
            dialog.close();
            draft(null,{...plan,goal:payload.question});
          }},"Review mission"));
          return;
        }
        answer.textContent="AI suggestion"+(data.tokens ? " · "+data.tokens+" tokens" : "")+"\n\n"+data.answer;
        controls.prepend(h("button",{class:"btn",dataset:{followup:""},onclick:()=>{
          dialog.close();
          draft(data.answer);
        }},"Draft task"));
      } catch(err) {
        answer.textContent=err.message+" Check usage before retrying.";
      } finally {
        planning.disabled=picker.disabled=false;
        send.disabled=!info.remaining;
        if(dialog.open) answer.scrollIntoView({block:"nearest"});
      }
    }},"Ask once");
    planning.onchange=()=>{
      policy.textContent=planning.checked ? info.planner_policy : info.policy;
      send.textContent=planning.checked ? "Build plan" : "Ask once";
      if (planning.checked && [priority,challenge,capacity].includes(question.value)) question.value="";
      if (!planning.checked && !question.value) question.value=labels?priority:challenge;
      question.placeholder=planning.checked ? "What outcome do you want? Include constraints and required evidence." : "";
      invalidate();
      question.focus();
    };
    controls.append(send);
    form.insertBefore(h("div",{class:"advisor-options"},[priority,challenge,capacity].map((q,i)=>
      h("button",{class:"btn btn-sm",onclick:()=>{question.value=q;invalidate();}},["Prioritize","Challenge","Find blockers"][i]))),controls);
    controls.before(info.planner_policy ? h("label",{class:"planner-toggle"},planning,"Plan a mission") : "",
      h("label",{class:"field"},"Question or goal",question),
      h("details",{},h("summary",{},labels ? "Review evidence · "+snapshot.hosts+" hosts · "+snapshot.alerts+" alerts · "+snapshot.reports.length+" reports" : "Review evidence · host IDs and commit hashes included"),
        h("label",{class:"field"},"Evidence to share",evidence)),
      local ? h("small",{class:"muted"},"Local only · "+local) : "",
      h("details",{},h("summary",{},"System instructions"),policy),
      h("small",{class:"muted"},"One paid or local request · up to 600 output tokens. Check identifiers before sending. No tools or automatic actions."),answer);
  } catch(err) { status.textContent=err.message; }
}
