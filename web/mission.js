import { h } from "./ui.js";

export const workflows = {
  review:{claims:2,name:"Plan + review"},
  parallel:{claims:3,name:"Parallel challenge + review"},
  revise:{claims:4,name:"Critique + revision"},
};

export function estimate(count, analysis, review, backup=false) {
  if (![2,3,4].includes(count) || ![analysis,review].every(s=>/^\d{1,6}(?:\.\d{1,4})?$/.test(s))) return null;
  const units = s=>Math.round(Number(s)*10000);
  return ((count-1+Number(backup))*units(analysis)+units(review))/10000;
}

export function ratingLabel(worker) {
  return worker.rated ? " · "+worker.helpful+"/"+worker.rated+" useful" : "";
}

// Neutral until three ratings. One positive and one negative prior soften small samples.
const score = m => m.rated>=3 ? (m.helpful+1)/(m.rated+2) : 0.5;

// Rank locally, then pin the names shown to the owner. Never silently substitute.
export function roster(models, role) {
  const order = ["Recently polled", "Busy", "No recent poll", "Stalled"];
  return models.filter(m=>m.role===role).sort((a,b)=>
    (order.indexOf(a.state)>>>0)-(order.indexOf(b.state)>>>0) ||
    score(b)-score(a) || (b.last_poll||0)-(a.last_poll||0) || a.name.localeCompare(b.name));
}

export function missionPicker(models,plan) {
  const analysts = roster(models,"analysis");
  const reviewers = roster(models,"review");
  const options = Object.values(workflows)
    .filter(w=>reviewers.length && analysts.length >= (w.claims===2 ? 1 : 2))
    .map(w=>({mission:w.claims,label:"Mission · "+w.name}));
  const select = (list,index=0) => h("select",{class:"select"},
    list.map((m,i)=>h("option",{value:m.name,selected:i===index},m.name+" · "+m.state+ratingLabel(m))));
  const planner = select(analysts);
  const challenger = select(analysts,1);
  const reviewer = select(reviewers);
  const backup = h("select",{class:"select"},h("option",{value:""},"Off · stop on failure"),
    analysts.filter(m=>m.cents).map(m=>h("option",{value:m.name},m.name+" · "+m.state+" · $"+(m.cents/100).toFixed(2))));
  const recovery=h("label",{class:"field"},"Backup analyst",backup,
    h("small",{class:"muted"},"Allow one extra claim after an analyst reports failure. The backup receives the goal and completed inputs. Review decisions are final."));
  const label = h("span");
  const challenge = h("label",{class:"field"},label,challenger);
  const criteria = h("textarea",{class:"input",rows:2,maxlength:500,placeholder:"What must the final proposal demonstrate?"});
  if (plan) criteria.value=plan.criteria;
  const evaluation = h("label",{class:"field"},"Acceptance criteria",criteria);
  const disclosure = h("small",{class:"muted"});
  const budget = h("strong");
  const rate = () => h("input",{class:"input",inputmode:"decimal",placeholder:"USD per claim",maxlength:11});
  const analysisRate=rate(), reviewRate=rate();
  const amount=h("output",{"aria-live":"polite"});
  let claims;
  function recalculate() {
    const enabled=!!backup.value;
    budget.textContent=(claims+Number(enabled))+" worker claims maximum";
    const total=estimate(claims,analysisRate.value,reviewRate.value,enabled);
    amount.textContent=total===null ? "Enter both rates, e.g. 0.025" :
      "Estimated worker cost · "+total.toLocaleString("en-US",{style:"currency",currency:"USD",maximumFractionDigits:4});
  }
  function updateBackup(){
    for(const option of backup.options) {
      option.disabled=!!option.value && (option.value===planner.value || (claims>=3 && option.value===challenger.value));
      if(option.disabled && option.selected) backup.value="";
    }
    recovery.classList.toggle("hidden",![...backup.options].some(o=>o.value && !o.disabled));
    recalculate();
  }
  planner.onchange=challenger.onchange=updateBackup;
  backup.onchange=recalculate;
  analysisRate.oninput=reviewRate.oninput=recalculate;
  const rates=h("details",{class:"mission-cost"},h("summary",{},"Estimate worker cost"),
    h("label",{class:"field"},"Average analysis cost",analysisRate),
    h("label",{class:"field"},"Review cost",reviewRate),amount,
    h("small",{class:"muted"},"Uses your rates for all steps. Excludes Ask Desqlo. Set spending limits with each provider."));
  const root = h("fieldset",{class:"mission-picker hidden"},
    h("legend",{},"Mission plan"),budget,
    h("label",{class:"field"},"Propose a plan",planner),challenge,
    h("label",{class:"field"},"Review findings and write the decision brief",reviewer),
    models.some(m=>m.rated) && h("small",{class:"muted"},"Availability first. After three owner ratings, usefulness breaks ties. You can change any selection."),
    recovery,!plan && evaluation,rates,disclosure);
  let id;
  return {root,options,criteria,evaluation,
    show(count) {
      claims=count;
      backup.value="";
      updateBackup();
      root.classList.toggle("hidden",!count);
      challenge.classList.toggle("hidden",!(count>=3));
      const revise=count===4;
      evaluation.classList.toggle("hidden",!revise && !plan);
      criteria.required=revise;
      criteria.disabled=!revise && !plan;
      label.textContent=revise?"Critique the plan":"Challenge assumptions in parallel";
      disclosure.textContent=(revise
        ? "Plan → critique → revision by the planner → review. Each step receives all prior findings."
        : "The reviewer receives all findings.")+" All workers receive your request. Provider prices vary. No host actions.";

    },
    request(count,data) {
      const names=count>=3 ? [planner.value,challenger.value] : [planner.value];
      if (new Set(names).size!==names.length) throw Error("Choose two different analysts.");
      const limit=count===4 ? 3100 : 3600;
      const size=text=>new TextEncoder().encode(text).length;
      if (size(data.title)>96 || size(data.instructions)>limit)
        throw Error("Keep mission titles within 96 bytes and instructions within "+limit+" bytes.");
      if (count===4 && (!criteria.value.trim() || size(criteria.value)>500))
        throw Error("Enter acceptance criteria within 500 bytes.");
      id ||= crypto.randomUUID();
      return {id,title:data.title,goal:data.instructions,analysts:names,reviewer:reviewer.value,
        revision_criteria:count===4 ? criteria.value : undefined,backup:backup.value||undefined,max_claims:count+Number(!!backup.value),not_before:data.not_before};
    }
  };
}
