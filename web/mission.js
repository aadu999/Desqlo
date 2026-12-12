import { h } from "./ui.js";

// Rank locally, then pin the names shown to the owner. Never silently substitute.
export function roster(models, role) {
  const order = ["Recently polled", "Busy", "No recent poll", "Stalled"];
  return models.filter(m=>m.role===role).sort((a,b)=>
    (order.indexOf(a.state)>>>0)-(order.indexOf(b.state)>>>0) ||
    (b.last_poll||0)-(a.last_poll||0) || a.name.localeCompare(b.name));
}

export function missionPicker(models) {
  const analysts = roster(models,"analysis");
  const reviewers = roster(models,"review");
  const options = [];
  if (analysts.length && reviewers.length) options.push({mission:2,label:"Mission · Plan + review"});
  if (analysts.length>1 && reviewers.length) options.push({mission:3,label:"Mission · Parallel challenge + review"});
  if (analysts.length>1 && reviewers.length) options.push({mission:4,label:"Mission · Critique + revision"});
  const select = (list,index=0) => h("select",{class:"select"},
    list.map((m,i)=>h("option",{value:m.name,selected:i===index},m.name+" · "+m.state)));
  const planner = select(analysts);
  const challenger = select(analysts,1);
  const reviewer = select(reviewers);
  const label = h("span");
  const challenge = h("label",{class:"field"},label,challenger);
  const criteria = h("textarea",{class:"input",rows:2,maxlength:500,placeholder:"What must the final proposal demonstrate?"});
  const evaluation = h("label",{class:"field"},"Acceptance criteria",criteria);
  const disclosure = h("small",{class:"muted"});
  const budget = h("strong");
  const root = h("fieldset",{class:"mission-picker hidden"},
    h("legend",{},"Mission plan"),budget,
    h("label",{class:"field"},"Propose a plan",planner),challenge,
    h("label",{class:"field"},"Review findings and write the decision brief",reviewer),
    evaluation,disclosure);
  let id;
  return {root,options,
    show(count) {
      root.classList.toggle("hidden",!count);
      challenge.classList.toggle("hidden",!(count>=3));
      const revise=count===4;
      evaluation.classList.toggle("hidden",!revise);
      criteria.required=revise;
      criteria.disabled=!revise;
      label.textContent=revise?"Critique the plan":"Challenge assumptions in parallel";
      disclosure.textContent=(revise
        ? "Plan → critique → revision by the planner → review. Each step receives all prior findings."
        : "The reviewer receives all findings.")+" All workers receive your request. Provider prices vary. No automatic retries or host actions.";
      budget.textContent=count+" worker claims maximum";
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
        revision_criteria:count===4 ? criteria.value : undefined,max_claims:count,not_before:data.not_before};
    }
  };
}
