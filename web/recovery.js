import { api } from "./api.js";
import { h, toast } from "./ui.js";

const time = seconds => new Date(seconds*1000).toLocaleString();

export function matchingCases(cases, query, incident) {
  const text=query.trim().toLowerCase();
  return cases.filter(r=>(!incident || (r.device===incident.device.id && r.suite===incident.alert.failed)) &&
    [r.label,r.device,r.suite,r.note,r.task,r.title,r.expected,r.original].some(v=>v?.toLowerCase().includes(text)));
}

export function verificationPlan(incident,baseline,previous) {
  const suite=incident.alert.failed;
  return {
    workflow:"review",title:"Verify "+suite+" recovery",
    goal:"Propose a verification plan for the current failure. Check whether the previous action applies. Do not assume the same cause.",
    reason:"This suite failed again on the same device. A reviewer can challenge the proposed check.",
    context:JSON.stringify({device:incident.device.id,suite,failed:baseline.failed,revision:baseline.revision,
      previousAction:previous?.note,previousPassingRevision:previous?.expected}),
    missing:"Fresh rerun evidence after the corrective action.",
    criteria:"Require the intended commit, same host and suite, unchanged test selection, no failures or skips and a newer result."
  };
}

export async function recoveryLog(stepUp,tasks,incident=null) {
  const dialog=h("dialog",{class:"task-dialog recovery", "aria-label":"Recovery log",onclose:()=>dialog.remove()});
  const status=h("div",{role:"alert",class:"form-error"});
  const search=h("input",{class:"input",type:"search","aria-label":"Search recovery log",placeholder:"Search actions, tasks, hosts or commits"});
  const list=h("div",{class:"recovery-list"});
  const action=h("div");
  const close=h("button",{class:"btn btn-ghost",onclick:()=>dialog.close()},"Close");
  const heading=h("div",{class:"recovery-header"},h("h2",{},"Recovery log"),close);
  dialog.append(h("div",{class:"task-form"},heading,action,status,search,list));
  document.body.append(dialog);
  dialog.showModal();
  let cases=[],busy=false;

  function render(){
    const rows=matchingCases(cases,search.value,incident);
    list.replaceChildren(...rows.map(r=>{
      const pending=r.closed===null;
      const task=tasks.inventory().find(t=>t.id===r.task);
      return h("article",{},
        h("strong",{},r.label+" · "+r.suite),
        h("div",{class:r.passed_at?"success":pending?"attention":"muted"},
          r.passed_at ? r.total+" passed · "+time(r.passed_at) : pending?"Awaiting rerun":"Dismissed"),
        h("p",{},r.note),
        r.title && (task ? h("button",{class:"btn btn-sm",onclick:()=>{dialog.close();tasks.view(task);}},r.title) : h("small",{},r.title+" · archived reference")),
        h("small",{class:"muted"},"Recorded "+time(r.created)+" · "+r.failed+" failed of "+r.total),
        h("code",{},r.expected),
        pending && h("div",{class:"advisor-options"},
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
    action.append(h("strong",{},device.label+" · "+suite));
    if(!baseline?.failed || device.quarantined) return;
    const previous=related.find(r=>r.passed_at && r.opened<opened);
    if(previous || incident.recurring) {
      action.append(h("p",{class:"muted"},previous ? "A previous action was followed by a passing rerun. Check whether it applies again." : "Recurring failure. Check the cause before repeating a fix."),
        h("button",{class:"btn",onclick:()=>{
          dialog.close();
          tasks.fromAdvice(null,verificationPlan(incident,baseline,previous));
        }},"Draft verification mission"));
    }
    if(related.some(r=>r.closed===null)) return;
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
    if(busy) return;
    busy=true;
    status.textContent="";
    try {
      await stepUp();
      if(!dialog.open) return;
      await api.changeRecovery(data);
      toast(data.action==="check"?"Matching pass recorded":data.action==="record"?"Action recorded":"Check dismissed","success");
      search.value="";
      await refresh();
    } catch(err) {status.textContent=err.message;status.scrollIntoView({block:"nearest"});}
    finally {busy=false;}
  }

  async function refresh(){
    try {
      cases=await api.recoveries();
      if(dialog.open){prepare();render();}
    } catch(err){status.textContent=err.message;}
  }
  await refresh();
}
