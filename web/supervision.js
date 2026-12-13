import { h } from "./ui.js";
import { roster, ratingLabel } from "./mission.js";

const reasons = {
  stalled:"No progress for five minutes",
  unavailable:"No eligible worker recently active",
  blocked:"A required input failed or was cancelled"
};

// Follow only pending dependencies. A shared descendant counts once per root.
export function outlook({tasks, models=[], risks={}}) {
  const alerts=[];
  for (const task of tasks) {
    const reason=risks[task.id];
    if (!reasons[reason] || !["waiting","running"].includes(task.status)) continue;
    const affected=new Set([task.id]);
    for (const id of affected) {
      for (const child of tasks) {
        if (child.status==="waiting" && child.depends_on?.includes(id)) affected.add(child.id);
      }
    }
    const excluded=new Set([task.assignee,task.target]);
    for (const other of tasks) {
      if ((task.mission && task.mission===other.mission) || task.depends_on?.includes(other.id)) {
        excluded.add(other.assignee);
        excluded.add(other.target);
      }
    }
    const alternate=reason!=="blocked" && roster(models,task.role)
      .find(m=>m.state==="Recently polled" && !excluded.has(m.name));
    alerts.push({task,reason,impact:affected.size-1,alternate});
  }
  return alerts.sort((a,b)=>b.impact-a.impact || a.task.updated-b.task.updated);
}

export function spend(usage, day, days, rates) {
  const counts={analysis:0,review:0};
  for (const row of usage) {
    if (row.day<=day && row.day>day-days && Object.hasOwn(counts,row.role)) counts[row.role]+=row.claims;
  }
  let units=0;
  for (const [role,n] of Object.entries(counts)) {
    if (!n) continue;
    if (!/^\d{1,6}(?:\.\d{1,4})?$/.test(rates[role])) return {...counts,usd:null};
    units+=n*Math.round(Number(rates[role])*10000);
  }
  return {...counts,usd:Number.isSafeInteger(units)?units/10000:null};
}

export function supervisor(open) {
  const issues=h("div",{class:"risk-list"});
  const period=h("select",{class:"select","aria-label":"Claim period"},
    [1,7,30].map(n=>h("option",{value:String(n)},n===1?"Today UTC":"Last "+n+" days")));
  const rate=label=>h("input",{class:"input",inputmode:"decimal",maxlength:11,"aria-label":label,placeholder:label});
  const analysis=rate("Analysis USD"), review=rate("Review USD");
  const amount=h("output",{"aria-live":"polite"});
  const costs=h("div",{class:"claim-cost hidden"},h("strong",{},"AI worker claims"),h("label",{class:"field"},"Period",period),
    h("label",{class:"field"},"Analysis USD",analysis),h("label",{class:"field"},"Review USD",review),amount,
    h("small",{class:"muted"},"Enter average USD per claim. Rates stay in this tab. Includes retries. Excludes Ask Desqlo and external jobs."));
  const root=h("section",{class:"supervision","aria-label":"Mission supervision"},issues,costs);
  let current;
  function calculate(){
    const {usage=[],day}=current;
    const s=spend(usage,day,Number(period.value),{analysis:analysis.value,review:review.value});
    amount.textContent=s.analysis+" analysis · "+s.review+" review"+(s.usd===null?" · Rates needed":
      " · Estimated "+s.usd.toLocaleString("en-US",{style:"currency",currency:"USD",maximumFractionDigits:4}));
  }
  period.onchange=analysis.oninput=review.oninput=calculate;
  return {root,update(data){
    current=data;
    costs.classList.toggle("hidden",!data.usage?.length);
    calculate();
    const alerts=outlook(data);
    const focused=issues.contains(document.activeElement) && document.activeElement.dataset.risk;
    issues.replaceChildren(...alerts.map(({task,reason,impact,alternate})=>
      h("button",{class:"risk-row",dataset:{risk:task.id},onclick:()=>open(task)},
        h("strong",{},task.title),
        h("span",{class:"attention"},reasons[reason]+(impact?" · "+impact+" downstream "+(impact===1?"step":"steps")+" at risk":"")),
        h("span",{class:"muted"},alternate?"Consider "+alternate.name+ratingLabel(alternate)+" for a new run":
          reason==="blocked"?"Inspect inputs before restarting":"Check worker availability"))));
    if (focused) [...issues.children].find(b=>b.dataset.risk===focused)?.focus({preventScroll:true});
    return alerts.length;
  }};
}
