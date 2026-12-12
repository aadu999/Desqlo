import { api } from "./api.js";
import { h, toast } from "./ui.js";

const active = t => ["draft", "queued", "running"].includes(t.status);

export function taskBoard(stepUp) {
  const create = h("button", { class: "btn task-primary", onclick: () => open() }, "+ New task");
  const summary = h("summary", {}, "Tasks");
  const list = h("div");
  const presence = h("div", { class:"worker-presence" });
  const root = h("details", { class: "tasks" }, summary, presence, list);
  let runners = [];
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
      const tasks = data.tasks;
      const key = JSON.stringify(data);
      if (key === previous) return;
      previous = key;
      presence.replaceChildren(...runners.map(r => h("span",{class:"badge",title:r.image},r.name," · ",r.busy?"Busy":"Ready"," · ",r.image.slice(7,19))));
      const name = document.activeElement?.dataset?.task;
      summary.textContent = "Tasks · " + tasks.filter(active).length + " active";
      list.replaceChildren(...tasks.map(t =>
        h("button", { class: "task-row", dataset: {task: t.id}, onclick: () => open(t) },
          h("span", { class: "task-state " + t.status }, t.status),
          h("strong", {}, t.title),
          h("span", { class: "muted" }, t.assignee || "Unassigned"))));
      if (!tasks.length) list.append(h("p", { class: "muted" }, "No tasks yet. Create a draft or assign work to a delegate."));
      if (name) Array.from(list.children).find(row => row.dataset.task === name)?.focus({ preventScroll:true });
    } catch {
      if (request !== generation || !root.isConnected) return;
      previous = null;
      delegates = [];
      runners = [];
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
    const mode = h("select",{class:"select"},
      h("option",{value:""},"Manual handoff"),
      ...choices.map((r,i)=>h("option",{value:String(i)},"Offline check · " + r.label)));
    const note = h("small",{class:"muted"});
    const manual = field("Delegate",select);
    mode.onchange = () => {
      const choice = choices[mode.value];
      manual.hidden = !!choice;
      manual.classList.toggle("hidden",!!choice);
      instructions.required = !choice;
      instructions.disabled = !!choice;
      instructions.placeholder = choice ? "Runs the fixed image check. No task text is sent into the container." : "Describe the goal, constraints and expected result.";
      note.textContent = choice ? "Pinned image " + choice.image : "";
    };
    const error = h("div", {role:"alert", class:"form-error"});
    const close = h("button", {type:"button",class:"btn btn-ghost",onclick:()=>dialog.close()}, "Close");
    const cancel = h("button", {type:"button",class:"btn btn-danger",onclick:()=>{
      if (confirm("Cancel this task? Further updates will be rejected. Stop any external process separately.")) save("cancel");
    }}, "Cancel task");
    const submit = h("button", {type:"submit",class:"btn task-primary"}, t ? "Assign" : "Create task");
    const form = h("form", {class:"task-form",onsubmit:e=>{e.preventDefault();save(t?"assign":"create");}},
      h("h2", {id:"task-heading"}, t ? t.title : "New task"),
      t ? [h("div",{class:"muted"},t.status," · ",t.assignee || "Unassigned"," · ",new Date(t.updated*1000).toLocaleString()),
        h("p",{},t.instructions), t.result && h("div",{},h("strong",{},"Delegate result"),h("p",{},t.result))]
        : [field("Title",title),field("Instructions",instructions)],
      !t && choices.length > 0 && field("Execution",mode),
      !t && note,
      t?.image && h("small",{class:"muted"},"Offline check · " + t.image),
      assignable && manual,
      assignable && h("small",{class:"muted"}, delegates.length
        ? "Delegates collect work from their own inbox. Keep secrets out of tasks."
        : "Save a draft now. Register a delegate with desqlo-server add-delegate on the gateway."),
      error,
      h("div",{class:"modal-actions"}, t && active(t) && cancel,close,assignable && submit));
    const dialog = h("dialog", {class:"task-dialog","aria-labelledby":"task-heading",onclose:()=>dialog.remove()},form);
    document.body.append(dialog);
    dialog.showModal();
    let busy = false;
    async function save(action) {
      if (busy) return;
      busy = true;
      submit.disabled = cancel.disabled = close.disabled = true;
      const data = t ? {action, revision:t.revision} : {title:title.value, instructions:instructions.value, assignee:select.value || null};
      if (action === "assign") data.assignee = select.value;
      if (!t && mode.value !== "") {
        const choice = choices[mode.value];
        data.assignee = choice.name;
        data.image = choice.image;
        data.instructions = "Run the locally configured offline check.";
      }
      try {
        await stepUp();
        if (!root.isConnected || !dialog.open) return;
        if (t) await api.editTask(t.id,data);
        else await api.createTask(data);
        dialog.close();
        root.open = true;
        toast(action === "cancel" ? "Task cancelled" : (data.assignee || data.image) ? "Task queued" : "Draft saved","success");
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
