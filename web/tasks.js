import { api } from "./api.js";
import { h, toast } from "./ui.js";

const active = t => ["draft", "queued", "running", "waiting"].includes(t.status);

export function taskBoard(stepUp) {
  const create = h("button", { class: "btn task-primary", onclick: () => open() }, "+ New task");
  const summary = h("summary", {}, "Tasks");
  const list = h("div");
  const presence = h("div", { class:"worker-presence" });
  const root = h("details", { class: "tasks" }, summary, presence, list);
  let runners = [], models = [], inventory = [];
  const assignment = t => t.assignee || t.target || (t.role ? "Automatic" : "Unassigned");
  const state = t => {
    if (t.status === "waiting" && t.blocked) return "blocked";
    if (t.role === "review" && t.status === "completed") return "approved";
    return t.status;
  };
  const headline = t => [state(t), t.role, assignment(t), new Date(t.updated*1000).toLocaleString()].filter(Boolean).join(" · ");
  let delegates = [], previous, generation = 0;
  let waiting = false;
  async function refresh(force = false) {
    if (waiting && !force) return;
    waiting = true;
    const request = ++generation;
    try {
      const data = await api.tasks();
      if (request !== generation || !root.isConnected) return;
      delegates = data.delegates;
      runners = data.runners || [];
      models = data.models || [];
      const tasks = inventory = data.tasks;
      const key = JSON.stringify(data);
      if (key === previous) return;
      previous = key;
      presence.replaceChildren(...runners.map(r => h("span",{class:"badge",title:r.image},r.name," · ",r.busy?"Busy":"Ready"," · ",r.image.slice(7,19))));
      const name = document.activeElement?.dataset?.task;
      summary.textContent = "Tasks · " + tasks.filter(active).length + " active";
      list.replaceChildren(...tasks.map(t =>
        h("button", { class: "task-row", dataset: {task: t.id}, onclick: () => open(t) },
          h("span", { class: "task-state " + state(t) }, state(t)),
          h("span",{class:"task-name"}, h("strong", {}, t.title),
            t.status === "running" && t.result && h("small",{class:"muted"},t.result)),
          h("span", { class: "muted" }, [t.role,assignment(t)].filter(Boolean).join(" · ")))));
      const openTask = document.querySelector("dialog.task-dialog[data-id]");
      const current = tasks.find(t => t.id === openTask?.dataset.id);
      if (current) {
        openTask.querySelectorAll("[data-source]").forEach(li => {
          const source = inventory.find(i=>i.id === li.dataset.source);
          if (source) li.textContent = source.title + " · " + state(source);
        });
        openTask.querySelector(".task-meta").textContent = headline(current);
        openTask.querySelector(".task-output").textContent = current.result;
        if (openTask.dataset.revision !== String(current.revision)) {
          openTask.querySelectorAll("button:not(.btn-ghost)").forEach(b => b.disabled = true);
          openTask.querySelector(".form-error").textContent = "Status changed. Reopen to take action.";
        }
      }
      if (!tasks.length) list.append(h("p", { class: "muted" }, "No tasks yet. Create a draft or assign work to a delegate."));
      if (name) Array.from(list.children).find(row => row.dataset.task === name)?.focus({ preventScroll:true });
    } catch {
      if (request !== generation || !root.isConnected) return;
      previous = null;
      delegates = [];
      runners = [];
      models = [];
      inventory = [];
      presence.replaceChildren();
      summary.textContent = "Tasks · refresh failed";
      list.replaceChildren(h("p", {}, "Task board unavailable. Retrying automatically."));
    } finally {
      if (request === generation) waiting = false;
    }
  }

  function open(t) {
    const assignable = !t || (!t.image && ["draft","queued"].includes(t.status));
    const title = h("input", { class:"input", required:true, maxlength:120, placeholder:"Investigate the failing integration suite" });
    const instructions = h("textarea", { class:"input", required:true, rows:5, maxlength:4000, placeholder:"Describe the goal, constraints and expected result." });
    const field = (name, control) => h("label", {class:"field"}, name, control);
    const select = h("select", {class:"select", required:!!t},
      h("option", {value:""}, t ? "Choose a delegate" : "Unassigned · save as draft"),
      ...delegates.map(name => h("option", { value:name }, name)));
    if (t?.assignee && delegates.includes(t.assignee)) select.value = t.assignee;
    const ready = runners.filter(r => !r.busy);
    const choices = [];
    for (const image of new Set(ready.map(r=>r.image))) {
      choices.push({image, name:null, label:"Automatic · " + image.slice(7,19)});
      for (const r of ready.filter(r=>r.image===image)) {
        choices.push({...r,label:r.name + " · " + image.slice(7,19)});
      }
    }
    for (const role of ["analysis","review"]) {
      const eligible = models.filter(m=>m.role===role);
      if (!eligible.length) continue;
      choices.push({role,name:null,label:"Automatic"});
      for (const m of eligible) choices.push({...m,label:m.name});
    }
    const checks = inventory.filter(i=>!i.blocked && !["cancelled","failed"].includes(i.status)).map(i =>
      h("label",{},h("input",{type:"checkbox",value:i.id}), h("span",{},i.title," · ",state(i)," · ",assignment(i))));
    const dependencies = h("fieldset",{class:"task-inputs hidden"},
      h("legend",{},"Wait for results · up to 8"),checks.length ? checks : "No eligible inputs yet.");
    const mode = h("select",{class:"select"},
      h("option",{value:""},"Manual handoff"),
      ...choices.map((r,i)=>h("option",{value:String(i)},(r.role ? "AI " + r.role : "Offline check") + " · " + r.label)));
    const note = h("small",{class:"muted"});
    const manual = field("Delegate",select);
    const help = h("small",{class:"muted"}, delegates.length
      ? "Delegates collect work from their own inbox. Keep secrets out of tasks."
      : "Save a draft now. Register a delegate with desqlo-server add-delegate on the gateway.");
    mode.onchange = () => {
      const choice = choices[mode.value];
      help.classList.toggle("hidden", !!choice);
      manual.classList.toggle("hidden",!!choice);
      dependencies.classList.toggle("hidden",!choice?.role);
      instructions.required = !choice?.image;
      instructions.disabled = !!choice?.image;
      instructions.placeholder = choice?.image ? "Runs the fixed image check. No task text is sent into the container." : "Describe the goal, constraints and expected result.";
      note.textContent = choice?.role
        ? "The worker sends this task and selected results to its model provider. Review requires at least one input. Keep secrets out."
        : choice ? "Pinned image " + choice.image : "";
    };
    const error = h("div", {role:"alert", class:"form-error"});
    const close = h("button", {type:"button",class:"btn btn-ghost",onclick:()=>dialog.close()}, "Close");
    const cancel = h("button", {type:"button",class:"btn btn-danger",onclick:()=>{
      if (confirm("Cancel this task? Further updates will be rejected. Stop any external process separately.")) save("cancel");
    }}, "Cancel task");
    const submit = h("button", {type:"submit",class:"btn task-primary"}, t ? "Assign" : "Create task");
    const form = h("form", {class:"task-form",onsubmit:e=>{e.preventDefault();save(t?"assign":"create");}},
      h("h2", {id:"task-heading"}, t ? t.title : "New task"),
      t ? [h("div",{class:"muted task-meta","aria-live":"polite"},headline(t)),
        h("p",{},t.instructions), t.depends_on?.length > 0 && h("div",{},h("strong",{},"Inputs"),
          h("ul",{},t.depends_on.map(id=>{
            const source=inventory.find(i=>i.id===id);
            return h("li",{dataset:{source:id}},source ? source.title+" · "+state(source) : "Retained reference "+id);
          }))),
        h("p",{class:"task-output","aria-live":"polite"},t.result)]
        : [field("Title",title),field("Instructions",instructions)],
      !t && choices.length > 0 && field("Execution",mode),
      !t && note,
      !t && dependencies,
      t?.image && h("small",{class:"muted"},"Offline check · " + t.image),
      assignable && manual,
      assignable && help,
      error,
      h("div",{class:"modal-actions"}, t && active(t) && cancel,close,assignable && submit));
    const dialog = h("dialog", {class:"task-dialog","aria-labelledby":"task-heading",onclose:()=>dialog.remove()},form);
    if (t) {
      dialog.dataset.id = t.id;
      dialog.dataset.revision = String(t.revision);
    }
    document.body.append(dialog);
    dialog.showModal();
    let busy = false;
    async function save(action) {
      if (busy) return;
      const selected = choices[mode.value];
      const inputs = Array.from(dependencies.querySelectorAll("input:checked"), box=>box.value);
      if (selected?.role && (inputs.length>8 || (selected.role==="review" && !inputs.length))) {
        error.textContent = "Choose up to eight inputs. Review needs at least one.";
        return;
      }
      busy = true;
      submit.disabled = cancel.disabled = close.disabled = true;
      const data = t ? {action, revision:t.revision} : {title:title.value, instructions:instructions.value, assignee:select.value || null};
      if (action === "assign") data.assignee = select.value;
      if (!t && mode.value !== "") {
        const choice = choices[mode.value];
        data.assignee = choice.name;
        if (choice.role) {
          data.role = choice.role;
          data.depends_on = inputs;
        } else {
          data.image = choice.image;
          data.instructions = "Run the locally configured offline check.";
        }
      }
      try {
        await stepUp();
        if (!root.isConnected || !dialog.open) return;
        if (t) await api.editTask(t.id,data);
        else await api.createTask(data);
        dialog.close();
        root.open = true;
        toast(action === "cancel" ? "Task cancelled" : (data.assignee || data.image || data.role) ? "Task queued" : "Draft saved","success");
        await refresh(true);
      } catch (err) {
        error.textContent = err.message;
      } finally {
        busy = false;
        submit.disabled = cancel.disabled = close.disabled = false;
      }
    }
  }
  return { root, create, refresh };
}
