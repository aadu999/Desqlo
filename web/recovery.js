import { reviewPanel } from "./evidence.js";
import { identity, resolveIncident, incidentView, latest, freshness, evidence } from "./incident.js";
import { api } from "./api.js";
import { h, toast } from "./ui.js";

const time = seconds => new Date(seconds*1000).toLocaleString();

export function matchingCases(cases, query, incident) {
  const text=query.trim().toLowerCase();
  return cases.filter(r=>(!incident || (r.device===incident.device.id && r.suite===incident.alert.failed)) &&
    [r.label,r.device,r.suite,r.note,r.task,r.title,r.expected,r.original].some(v=>v?.toLowerCase().includes(text)));
}

function corroborated(record) {
  return record?.outcome==="matched" && record.closed!=null && record.passed_at!=null &&
    record.source?.run && record.rerun?.run && record.source.report_id && record.rerun.report_id &&
    record.source.report_id!==record.rerun.report_id;
}

export function verificationPlan(incident,baseline,previous) {
  if (!corroborated(previous)) previous=undefined;
  const suite=incident.alert.failed;
  return {
    workflow:"review",title:"Verify "+suite+" recovery",
    goal:"Propose a verification plan for the current failure. "+(previous?"Check whether the previous action applies. ":"")+"Do not assume the same cause.",
    reason:"This suite failed again on the same device. A reviewer can challenge the proposed check.",
    context:JSON.stringify({device:incident.device.id,suite,failed:baseline.failed,revision:baseline.revision,
      previousAction:previous?.note,previousPassingRevision:previous?.expected}),
    missing:"Fresh rerun evidence after the corrective action.",
    criteria:"Require the intended commit, same host and suite, unchanged test selection, no failures or skips and a newer result."
  };
}

let resumeOwner;

export async function recoveryLog(stepUp,tasks,incident=null) {
  const key=incident && identity(incident);
  const scope=new AbortController();
  if (key) {
    history.replaceState({desqloIncident:key},"");
    resumeOwner=scope;
  }
  // Native close events are queued. Release ownership before navigation can
  // reload this entry, and never clear a newer dialog's resume state.
  const ai=h("section",{class:"evidence-review","aria-label":"AI evidence review"});
  let review;
  function clearReview(){
    review?.abort();
    ai.replaceChildren();
  }
  function release(){
    clearReview();
    scope.abort();
    if (resumeOwner===scope) {
      resumeOwner=null;
      history.replaceState(null,"");
    }
  }
  const dialog=h("dialog",{class:"task-dialog recovery", "aria-label":"Recovery log",
    oncancel:release,onclose:()=>{release();dialog.remove();}});
  function dismiss(){
    release();
    dialog.close();
  }
  const status=h("div",{role:"alert",class:"form-error"});
  const search=h("input",{class:"input",type:"search","aria-label":"Search recovery log",placeholder:"Search actions, tasks, hosts or commits"});
  const list=h("div",{class:"recovery-list"});
  const action=h("div");
  const close=h("button",{class:"btn btn-ghost",onclick:dismiss},"Close");
  const heading=h("div",{class:"recovery-header"},h("h2",{},"Recovery log"),close);
  const snapshot=h("div",{class:"incident-snapshot"});
  const reload=h("button",{class:"btn btn-sm",onclick:()=>refresh()},"Refresh evidence");
  if (key) heading.insertBefore(reload,close);
  dialog.append(h("div",{class:"task-form"},heading,status,snapshot,ai,action,search,list));
  document.body.append(dialog);
  dialog.showModal();
  let cases=[],busy=false,connection=0;
  function disconnected(){
    connection++;
    clearReview();
    action.inert=list.inert=true;
    status.textContent="Connection lost. Evidence unavailable until refresh.";
    snapshot.replaceChildren();
    list.replaceChildren();
    cases=[];
  }

  function render(){
    const rows=matchingCases(cases,search.value,incident);
    list.replaceChildren(...rows.map(r=>{
      const pending=r.closed===null;
      const task=tasks.inventory().find(t=>t.id===r.task);
      const current=!incident || incident.opened===r.opened;
      const matched=corroborated(r);
      const outcome=matched ? "Matched passing report" : r.passed_at ? "Legacy pass · provenance unavailable"
        : !pending ? "Dismissed" : r.outcome==="mismatch" ? "Mismatch" : "Inconclusive";
      return h("article",{dataset:{current:String(current)}},
        h("strong",{},(!current?"Other incident · ":"")+r.label+" · "+r.suite+" · "+time(r.opened)),
        h("div",{class:"incident-outcome "+(matched && current?"success":pending?"attention":"muted")},outcome),
        r.reason && h("small",{},r.reason),
        r.passed_at && h("small",{},r.total+" passed · "+time(r.passed_at)+" · Matching counts cannot establish identical tests or a cause."),
        r.source && evidence("Reviewed failure",r.source),
        r.rerun && evidence("Recorded rerun",r.rerun),
        h("p",{},r.note),
        r.title && (task ? h("button",{class:"btn btn-sm",onclick:()=>{dismiss();tasks.view(task);}},r.title) : h("small",{},r.title+" · archived reference")),
        h("small",{class:"muted"},"Recorded "+time(r.created)+" · "+r.failed+" failed of "+r.total),
        h("code",{},"Expected revision "+r.expected),
        pending && current && h("div",{class:"advisor-options"},
          h("button",{class:"btn btn-sm",onclick:()=>save({action:"check",id:r.id})},"Check latest run"),
          h("button",{class:"btn btn-ghost",onclick:()=>{if(confirm("Dismiss without recording a pass?")) save({action:"dismiss",id:r.id});}},"Dismiss")));
    }));
    if (!rows.length) list.append(h("p",{class:"muted"},"No matching recovery records."));
  }
  search.oninput=render;

  function prepare(){
    action.replaceChildren();
    if(!incident) return;
    const {device,alert,opened}=incident;
    const suite=alert.failed;
    const baseline=device.test_runs.find(r=>r.suite===suite);
    const related=matchingCases(cases,"",incident);
    if (incident.cleared!==null) return;
    if(!baseline?.failed || device.quarantined) return;
    const previous=related.find(r=>corroborated(r) && r.opened<opened);
    if(previous || incident.recurring) {
      action.append(h("p",{class:"muted"},previous ? "A previous action was followed by a passing rerun. Check whether it applies again." : "Recurring failure. Check the cause before repeating a fix."),
        h("button",{class:"btn",onclick:()=>{
          dismiss();
          tasks.fromAdvice(null,verificationPlan(incident,baseline,previous));
        }},"Draft verification mission"));
    }
    const previousPending=related.find(r=>r.closed===null);
    if (previousPending) {
      if (previousPending.opened!==opened) action.append(h("p",{},"Resolve the other pending incident in the full Recovery log first."));
      return;
    }
    const {first,ambiguous}=latest(device,suite);
    if (ambiguous || freshness(first,Math.floor(Date.now()/1000))) return;
    const note=h("textarea",{class:"input",rows:3,required:true,maxlength:1200,placeholder:"What changed? Omit secrets and logs."});
    const expected=h("input",{class:"input",required:true,placeholder:"Full lowercase commit hash",pattern:"[a-f0-9]{40}([a-f0-9]{24})?"});
    expected.value=baseline.revision||"";
    const task=h("select",{class:"select"},h("option",{value:""},"No linked task"),
      tasks.inventory().filter(t=>["completed","failed"].includes(t.status)).map(t=>h("option",{value:t.id},t.title+" · "+time(t.updated))));
    const {passed,failed,skipped,revision,finished_at}=baseline;
    action.append(h("form",{class:"task-form",onsubmit:e=>{
      e.preventDefault();
      save({action:"record",device:device.id,suite,opened,baseline:{suite,passed,failed,skipped,revision,finished_at},
        task:task.value||null,expected:expected.value,note:note.value});
    }}, h("label",{class:"field"},"Corrective action",note),
      h("label",{class:"field"},"Related investigation",task),
      h("label",{class:"field"},"Expected rerun commit",expected),
      h("small",{class:"muted"},"Save before rerunning the same "+(passed+failed+skipped)+" tests. A pass alone cannot establish the cause."),
      h("button",{class:"btn task-primary",type:"submit"},"Record action")));
  }

  async function save(data) {
    if(busy || loading || action.inert) return;
    busy=true;
    status.textContent="";
    try {
      await stepUp();
      if(!dialog.open || action.inert) return;
      await api.changeRecovery(data);
      toast(data.action==="check"?"Matching pass recorded":data.action==="record"?"Action recorded":"Check dismissed","success");
      search.value="";
      await refresh(true);
    } catch(err) {
      await refresh(true);
      status.textContent=err.message;
      status.scrollIntoView({block:"nearest"});
    }
    finally {busy=false;}
  }

  let loading=false;
  async function refresh(afterSave=false){
    if (!dialog.open || loading || (busy && !afterSave)) return;
    const oldForm=action.querySelector("form");
    const oldExpected=oldForm?.querySelector("input").value;
    const oldNote=oldForm?.querySelector("textarea").value;
    const oldTask=oldForm?.querySelector("select").value;
    const previous=incident && latest(incident.device,incident.alert.failed).first?.report_id;
    const generation=connection;
    clearReview();
    loading=reload.disabled=true;
    action.inert=list.inert=true;
    status.textContent="Refreshing evidence…";
    try {
      const [records,devices]=await Promise.all([api.recoveries(),key?api.devices():[]]);
      if (scope.signal.aborted || !dialog.open || generation!==connection) return;
      if (key) {
        const next=resolveIncident(devices,key);
        if (!next) throw Error("Incident unavailable. Check the full Recovery log for retained records.");
        incident={...next,recurring:incident.recurring};
        const matched=matchingCases(records,"",incident).some(r=>r.opened===incident.opened && corroborated(r));
        snapshot.replaceChildren(incidentView(incident,devices,matched));
        review=new AbortController();
        reviewPanel(ai,incident,tasks,stepUp,review.signal);
      }
      cases=records;
      prepare();
      render();
      status.textContent="";
      const form=action.querySelector("form");
      if (oldForm && form && previous && previous===latest(incident.device,incident.alert.failed).first?.report_id) {
        form.querySelector("input").value=oldExpected;
        form.querySelector("textarea").value=oldNote;
        form.querySelector("select").value=oldTask;
      } else if (oldForm && !afterSave) status.textContent="Evidence changed. Review the latest report before recording an action.";
      action.inert=list.inert=false;
    } catch(err){
      status.textContent="Evidence unavailable. "+err.message;
      snapshot.replaceChildren();
      list.replaceChildren();
      action.replaceChildren();
    } finally {loading=reload.disabled=false;}
  }
  if (key) {
    window.addEventListener("offline",disconnected,{signal:scope.signal});
    window.addEventListener("online",()=>refresh(),{signal:scope.signal});
    document.addEventListener("visibilitychange",()=>{
      if (!document.hidden) refresh();
    },{signal:scope.signal});
  }
  await refresh();
}
