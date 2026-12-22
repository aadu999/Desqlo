// The gateway owns evidence selection, validation and authorization. UI only.
import {api} from "./api.js";
import {h} from "./ui.js";
import {permitted} from "./supervision.js";

const price=c=>"$"+(c/100).toFixed(2);
const hint=t=>h("small",{class:"muted"},t);
const active=t=>["waiting","running"].includes(t.status);
const verdict={supported:"Supported",insufficient:"Insufficient evidence",reject:"Rejected"};

export function incidentSteps(tasks,{device,suite,opened}) {
  return tasks.filter(t=>{
    const s=t.evidence?.snapshot;
    return t.mission && s && s.device===device && s.suite===suite && s.opened===opened;
  });
}

export function workersFor({models=[],routing}) {
  const workers=routing ? permitted(models,routing).filter(m=>m.state==="Recently polled") : [];
  return {analysts:workers.filter(m=>m.role==="analysis"),reviewers:workers.filter(m=>m.role==="review")};
}

export function estimateReview(data,analysts,reviewer) {
  const choices=workersFor(data);
  const selected=[...analysts.map(a=>choices.analysts.find(m=>m.name===a)),choices.reviewers.find(m=>m.name===reviewer)];
  if (![1,2].includes(analysts.length) || new Set([...analysts,reviewer]).size!==selected.length ||
      selected.some(m=>!Number.isSafeInteger(m?.cents) || m.cents<0)) return null;
  const cents=selected.reduce((sum,m)=>sum+m.cents,0);
  const left=data.routing.daily_cents-data.routing.spent_cents;
  return {cents,left,allowed:cents<=left};
}

export function finding(t) {
  if (!t.evidence || !["completed","failed"].includes(t.status)) return null;
  try {
    const data=JSON.parse(t.result);
    const review=t.role==="review";
    if (review ? typeof data.verdict!=="string" || !Object.hasOwn(verdict,data.verdict) || (data.verdict==="supported")!==(t.status==="completed")
      : t.role!=="analysis" || t.status!=="completed") return null;
    const refs=data.evidence_refs;
    const fields=review ? ["reason","next_check"] : ["hypothesis","missing_evidence","next_check","expected_outcomes"];
    if (!Array.isArray(refs) || !refs.includes("R1") || refs.length>6 || new Set(refs).size!==refs.length ||
        !refs.every(id=>t.evidence.snapshot.reports.some(r=>r.ref===id) && t.evidence.packet.reports.some(r=>r.ref===id)) ||
        fields.some(key=>typeof data[key]!=="string" || !data[key].trim())) return null;
    return data;
  } catch { return null; }
}

export function reviewStatus(task) {
  if (task.evidence && task.role==="review" && finding(task)) return "reviewed";
  return task.status;
}

export function reviewProgress(group) {
  const reviewer=group.find(t=>t.role==="review");
  const decision=reviewer && finding(reviewer)?.verdict;
  const finished=group.filter(t=>!active(t)).length;
  const label=decision ? verdict[decision]
    : group.some(t=>t.blocked) ? "Review blocked"
    : group.some(t=>t.stalled) ? "Needs attention"
    : group.some(t=>t.status==="failed") ? "Worker failed"
    : group.some(t=>t.status==="cancelled") ? "Stopped"
    : reviewer?.status==="running" ? "Reviewing findings"
    : group.some(t=>t.status==="running") ? "Analyzing reports"
    : group.some(active) ? "Waiting for workers"
    : "No verified decision";
  return {finished,label,total:group.length};
}

function step(t) {
  const result=finding(t);
  const review=t.role==="review";
  const status=t.blocked?"Blocked by a failed input":t.stalled?"Stalled":reviewStatus(t);
  const item=h("article",{class:"evidence-step",dataset:{status:reviewStatus(t)}},
    h("header",{},h("strong",{},t.title),h("small",{},status)),
    hint((review?"Independent reviewer":"Analyst")+" · "+(t.target||t.assignee||"Unassigned")));
  if (!result) {
    if (t.status==="running" && t.result) item.append(hint(t.result));
    if (["completed","failed"].includes(t.status)) item.append(hint("No valid finding. Continue with the manual check."));
    return item;
  }
  if (review) {
    item.append(h("strong",{class:"evidence-verdict",dataset:{decision:result.verdict}},verdict[result.verdict]));
    if (result.verdict==="supported")
      item.append(hint("The reviewer supports only the proposed check. Verify every claim against the reports."));
    item.append(h("p",{},result.reason));
  } else item.append(hint("Analyst hypothesis · unverified"),h("p",{},result.hypothesis),
    h("b",{},"Missing evidence"),h("p",{},result.missing_evidence));
  item.append(h("small",{},"Sources · "+result.evidence_refs.join(", ")));
  if (!review || result.verdict==="supported")
    item.append(h("b",{},review?"Suggested check":"Proposed check · unverified"),h("p",{},result.next_check));
  if (!review) item.append(h("b",{},"Expected outcomes"),h("p",{},result.expected_outcomes));
  return item;
}

export function reportLines(packet) {
  return packet.reports.map(r=>r.ref+" "+r.host+"/"+r.build+" · "+r.passed+" passed · "+r.failed+" failed · "+r.skipped+" skipped");
}

function reports(evidence) {
  return h("div",{class:"evidence-facts"},h("b",{},"Reported results"),
    reportLines(evidence.packet).map(line=>h("small",{},line)),sources(evidence));
}

function sources({snapshot,packet}) {
  return h("details",{class:"evidence-sources"},
    h("summary",{},"Local report key · "+snapshot.suite),
    snapshot.reports.map(r=>{
      const alias=packet.reports.find(p=>p.ref===r.ref);
      return h("div",{},h("b",{},[r.ref,alias?.host,alias?.build].join(" · ")),
        h("code",{},r.device+" · "+r.run.revision),
        hint(r.run.passed+" passed · "+r.run.failed+" failed · "+r.run.skipped+" skipped"),
        hint("Reported "+new Date(r.run.finished_at*1000).toLocaleString()+" · Received "+new Date(r.received_at*1000).toLocaleString()),
        h("code",{},"Report "+r.report_id));
    }));
}

export function evidenceOutput(task) {
  return h("div",{class:"evidence-output"},reports(task.evidence),step(task),
    hint("AI output is untrusted. Only an owner can act or verify recovery."));
}

// Only packet fields belong in this preview. The local key is a separate disclosure.
export function reportSummary(report) {
  const {ref,host,build,age_seconds,delay_seconds}=report;
  const counts=["passed","failed","skipped"].map(kind=>({kind,value:report[kind]}));
  return {ref,identity:host+" / "+build,timing:"Age "+age_seconds+" s · Delay "+delay_seconds+" s",
    counts,total:counts.reduce((n,c)=>n+c.value,0)};
}

function reportCard(report) {
  const {ref,identity,timing,counts,total}=reportSummary(report);
  const ns="http://www.w3.org/2000/svg";
  const chart=document.createElementNS(ns,"svg");
  chart.setAttribute("viewBox","0 0 "+Math.max(total,1)+" 1");
  chart.setAttribute("preserveAspectRatio","none");
  chart.setAttribute("aria-hidden","true");
  let x=0;
  for(const {kind,value} of counts){
    const bar=document.createElementNS(ns,"rect");
    bar.setAttribute("class",kind);
    bar.setAttribute("x",x);
    bar.setAttribute("width",value);
    bar.setAttribute("height",1);
    chart.append(bar);
    x+=value;
  }
  return h("li",{},h("div",{},h("strong",{},h("span",{},ref),identity),hint(timing)),
    chart,h("div",{},counts.map(({kind,value})=>h("span",{class:kind},value+" "+kind))));
}

function sharedPacket(packet) {
  return h("div",{class:"evidence-packet"},
    h("ul",{"aria-label":"Shared reports"},packet.reports.map(reportCard)),
    h("details",{},h("summary",{},"Inspect exact JSON · v"+packet.version),
      h("pre",{tabIndex:0,"aria-label":"Exact shared evidence packet"},JSON.stringify(packet,null,2))));
}

function previewForm(preview,data,submit,cancel) {
  const {analysts,reviewers}=workersFor(data);
  const choose=(label,options,optional=false)=>h("select",{class:"select","aria-label":label},
    optional && h("option",{value:""},"Off · one analyst"),
    options.map(m=>h("option",{value:m.name},m.name+" · "+price(m.cents))));
  const revision=choose("Revision analyst",analysts);
  const host=choose("Host analyst",analysts,true);
  const reviewer=choose("Evidence reviewer",reviewers);
  const cost=h("output",{"aria-live":"polite"});
  const people=()=>[revision.value,host.value].filter(Boolean);
  const launch=h("button",{class:"btn task-primary",type:"button",onclick:()=>{
    const names=people();
    if(estimateReview(data,names,reviewer.value)?.allowed)
      submit({analysts:names,reviewer:reviewer.value,max_claims:names.length+1});
  }},"Share and start review");
  function recalculate(){
    for(const option of host.options) option.disabled=option.value===revision.value;
    const q=estimateReview(data,people(),reviewer.value);
    launch.disabled=!q?.allowed;
    cost.textContent=!q?"Choose different workers for each role.":(people().length+1)+" claims · "+
      price(q.cents)+" estimated · "+price(q.left)+" remaining today UTC"+(!q.allowed?" · Insufficient budget":"");
  }
  revision.onchange=host.onchange=reviewer.onchange=recalculate;
  recalculate();
  return h("div",{class:"evidence-plan"},
    h("strong",{},"Review before sharing"),
    hint("Analysts examine build changes and, optionally, bench differences in parallel. Each receives this packet through its configured provider. A separate reviewer receives the same packet and all findings."),
    h("div",{class:"evidence-roster"},
      h("label",{class:"field"},"Revision analyst",revision),
      h("label",{class:"field"},"Host analyst",host),
      h("label",{class:"field"},"Evidence reviewer",reviewer)),
    cost,hint("Estimates cannot cap provider bills. Check which providers these workers use. Stopping prevents new steps but cannot recall shared data or charges."),
    h("b",{},"Shared packet · up to six reports"),
    hint("H is host and B is build. Age is relative to the latest finish. Delay is time to receipt. Test selection, runner and fixture are unknown."),
    sharedPacket(preview.packet),
    sources(preview),hint("The local report key stays here. Workers receive text only and cannot run checks or authorize recovery."),
    launch,h("button",{class:"btn btn-ghost",type:"button",onclick:cancel},"Discard preview"));
}

// Subscribe to the dashboard's authenticated task poll. No parallel timers.
export function reviewPanel(root,incident,tasks,stepUp,signal) {
  const key={device:incident.device.id,suite:incident.alert.failed,opened:incident.opened};
  const history=h("div",{class:"evidence-history"});
  const controls=h("div");
  const notice=h("small",{role:"status",tabIndex:-1});
  root.replaceChildren(h("h3",{},"Aether · AI evidence review"),notice,history,controls);
  // Keep report disclosures and keyboard targets mounted across worker updates.
  const cards=new Map();
  function missionCard(t) {
    const phase=h("strong",{tabIndex:-1});
    const count=h("small");
    const progress=h("progress",{"aria-label":"Finished review steps"});
    const stop=h("button",{type:"button",class:"btn btn-sm",onclick:()=>{
      if(confirm("Stop unfinished review steps? In-flight provider calls may still be billed.")) mutate(()=>api.stopMission(t.mission));
    }},"Stop AI review");
    const steps=h("div",{class:"evidence-timeline"});
    const root=h("section",{},
      h("div",{class:"evidence-phase"},h("div",{},phase,count),stop),
      progress,hint("Frozen evidence · "+new Date(t.created*1000).toLocaleString()),
      reports(t.evidence),steps,
      hint("Untrusted AI advice. A review cannot confirm recovery or run commands."));
    return {root,update(group){
      const {finished,total,label}=reviewProgress(group);
      phase.textContent=label;
      count.textContent=finished+" of "+total+" steps finished";
      progress.max=total;
      progress.value=finished;
      if(!group.some(active) && stop===document.activeElement) phase.focus();
      stop.hidden=!group.some(active);
      steps.replaceChildren(...group.sort((a,b)=>Number(b.role==="review")-Number(a.role==="review"))
        .flatMap(item=>[step(item),data.risks?.[item.id] && hint("Needs attention · "+data.risks[item.id])].filter(Boolean)));
      return label+" · "+count.textContent;
    }};
  }
  let data,previous,pending=false,previewing=false,version=0;
  const valid=v=>!signal.aborted && v===version;
  const message=(text,announceOnly=false)=>{
    notice.classList.toggle("evidence-announcement",announceOnly);
    if(notice.textContent!==text) notice.textContent=text;
  };
  function reset(){
    previewing=false;
    controls.replaceChildren();
    if (!data || incident.cleared!==null || incident.device.quarantined ||
        incidentSteps(data.tasks,key).some(active)) return;
    controls.append(h("button",{class:"btn btn-sm",type:"button",onclick:preview},"Preview AI review"),
      hint("Optional · continue manually without sharing data."));
  }
  async function mutate(fn){
    if(pending || signal.aborted) return;
    const v=version;
    pending=true;
    controls.inert=history.inert=true;
    try {
      await stepUp();
      if(!valid(v)) return;
      await fn();
      if(valid(v)) message("Updating review…");
    } catch(err) {
      if(valid(v)){message(err.message+" Check task status before starting another review.");notice.focus();}
    } finally {
      pending=false;
      if(!signal.aborted){
        controls.inert=history.inert=false;
        previewing=false;
        controls.replaceChildren();
        await tasks.refresh(true);
      }
    }
  }
  async function preview(){
    if(pending || signal.aborted) return;
    const v=version;
    previewing=true;
    controls.replaceChildren();
    message("Preparing local preview…");
    try {
      const [result,current]=await Promise.all([api.previewEvidence(key),api.tasks()]);
      if(!valid(v)) return;
      data=current;
      const {analysts,reviewers}=workersFor(current);
      if(!analysts.length || !reviewers.length) throw Error("A recently polled analyst and reviewer with gateway rates are required. Continue manually.");
      if(incidentSteps(current.tasks,key).some(active)) throw Error("A review is already in progress.");
      const form=previewForm(result,current,selection=>mutate(()=>api.launchEvidence({
        ...key,...selection,id:crypto.randomUUID(),packet:result.packet,snapshot:result.snapshot
      })),()=>{message("");reset();});
      controls.append(form);
      message("Nothing has been shared yet.");
      form.querySelector("select").focus({preventScroll:true});
    } catch(err) {
      if(valid(v)){message(err.message);reset();notice.focus();}
    }
  }
  tasks.observe(dataNow=>{
    if(signal.aborted) return;
    data=dataNow;
    if(!data){
      version++;
      history.replaceChildren();
      cards.clear();
      previous=null;
      message("Task status unavailable. Continue manually.");
      reset();
      return;
    }
    const rows=incidentSteps(data.tasks,key);
    const signature=JSON.stringify([rows,rows.map(t=>data.risks?.[t.id])]);
    if(previous!==signature){
      previous=signature;
      const groups=new Map();
      for(const t of rows){
        if(!groups.has(t.mission)) groups.set(t.mission,[]);
        groups.get(t.mission).push(t);
      }
      for(const [id,card] of cards){
        if(!groups.has(id)){card.root.remove();cards.delete(id);}
      }
      let latest="";
      const ordered=[...groups.values()].sort((a,b)=>b[0].created-a[0].created);
      for(const [index,group] of ordered.entries()){
        const {mission}=group[0];
        if(!cards.has(mission)) cards.set(mission,missionCard(group[0]));
        const card=cards.get(mission);
        const summary=card.update(group);
        if(!index) latest=summary;
        const before=history.children[index];
        if(before!==card.root) history.insertBefore(card.root,before||null);
      }
      if(!previewing) message(latest,true);
    }
    if(!previewing && !pending && !controls.childElementCount) reset();
    if(rows.some(active) && !pending){
      if(previewing) version++;
      reset();
    }
  },signal);
}
