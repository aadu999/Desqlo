// Terminal assignments stay in this viewer. Only explicit AI requests send a goal to the gateway.
import { Outcomes, sameDevice } from "./outcomes.js";
import { h, modal, toast } from "./ui.js";
import { labels, knownTools } from "./catalog.js";
import { AgentWorkspace } from "./terminal.js";
import { providerPicker, providerSetup } from "./advisor.js";
import { api } from "./api.js";
import { localDraft, balance } from "./orchestrator.js";
import { pinStatus } from "./pins.js";

export function splitWork(text) {
  const lines = text.split(/\r?\n/).map(s => s.trim()).filter(Boolean);
  if (!lines.length || lines.length > 12) throw Error("Enter 1–12 separate instructions, one per line.");
  for (const line of lines) validate(line);
  return lines;
}

function validate(text) {
  if (!text.trim() || /[\x00-\x08\x0b-\x1f\x7f-\x9f]/.test(text) ||
      new TextEncoder().encode(text).length > 8192) throw Error("Each instruction needs plain text up to 8 KiB.");
}

export function checkPlan(rows, slots) {
  if (!rows.length || rows.length > 12) throw Error("Split your work before reviewing.");
  const used = new Set();
  return rows.map(({key, prompt}) => {
    validate(prompt);
    const slot = slots.find(item => item.key === key);
    if (!slot) throw Error("Select an unlocked, idle agent for each part.");
    if (used.has(key)) throw Error("Assign each part to a different agent on that computer.");
    used.add(key);
    return {...slot, prompt:prompt.trim()};
  });
}

const button = (text, onclick, primary=false) => h("button", {
  type:"button", class:"btn btn-sm"+(primary?" btn-primary":""), onclick,
}, text);
const describe = host => host.device.label+" · "+host.device.id.slice(0,8);

export class AllocationPanel {
  constructor(ctx, device, connect, openPrimary) {
    this.ctx = ctx;
    this.device = device;
    this.connect = connect;
    this.openPrimary = openPrimary;
    this.hosts = new Map();
    this.jobs = [];
    this.rows = [];
    this.version=0;
    this.pool = h("div",{class:"allocation-pool"});
    this.input = h("textarea",{class:"input",rows:3,"aria-label":"Work to split",
      placeholder:"Review the API changes\nCheck keyboard navigation\nDraft release notes"});
    this.editor = h("div",{class:"allocation-rows"});
    this.outcomes = new Outcomes(this);
    this.history = h("div",{class:"allocation-rows"});
    this.remote = h("div",{class:"allocation-remote"});
    this.notice = h("span",{role:"status",class:"muted"});
    this.preflight = h("small",{class:"muted","aria-live":"polite"});
    this.rebalance = button("Rebalance",()=>this.balanceRows());
    this.review = button("Review assignments",()=>this.dispatch(),true);
    this.root = h("section",{class:"panel allocation"},
      h("div",{class:"allocation-main"},
        h("div",{class:"allocation-bar"},h("h2",{},"Task manager"),button("Add computer",()=>this.addComputer())),
        this.pool,this.notice,
        h("h3",{},"Plan work"),h("small",{class:"muted"},"Plan locally turns one goal into up to four parallel analyses without an API call. For manual tasks, enter one instruction per line and choose Split and assign."),
        this.input,h("div",{class:"allocation-bar"},button("Plan locally",()=>this.planLocal(),true),button("Split and assign",()=>this.split()),
          button("Suggest with AI",()=>this.suggest()),button("Add part",()=>this.addRow(""))),
        this.editor,this.preflight,h("div",{class:"allocation-bar"},this.rebalance,this.review),
        h("h3",{},"Session activity"),h("small",{class:"muted"},"Unlock a computer to retrieve its retained task results. Unsent plans stay in this browser until disconnect."),
        this.outcomes.root,this.history,this.remote));
    ctx.container.append(this.root);
    this.editor.addEventListener("input",()=>{
      this.version++;
      this.checkDraft(this.slots());
    });
    this.refresh();
  }

  primary(agents, tools, until) {
    const id = this.device.id;
    const current = this.hosts.get(id);
    const host = current || {device:this.device,session:this.ctx.session,primary:true};
    Object.assign(host,{agents,tools,until});
    this.hosts.set(id,host);
    this.refresh();
  }

  authorized(host) {
    return this.hosts.get(host.device.id)===host && host.agents && !host.agents.syncing &&
      host.session.ready && !host.session.observer && host.until>Date.now() && pinStatus(host.device)==="match";
  }

  slots() {
    const slots = [];
    for (const host of this.hosts.values()) {
      if (!this.authorized(host)) continue;
      for (const tool of host.tools) {
        if (host.agents.sessions.has(tool)) continue;
        slots.push({host,tool,key:JSON.stringify([host.device.id,tool]),name:describe(host)+" / "+labels[tool]});
      }
    }
    // Alternate computers before using a second tool on the same host.
    const seen = new Map();
    for (const slot of slots) {
      slot.rank = seen.get(slot.host)||0;
      seen.set(slot.host,slot.rank+1);
    }
    return slots.sort((a,b)=>a.rank-b.rank);
  }

  attached(device) {
    return Array.from(this.hosts.values()).some(host=>sameDevice(host.device,device));
  }

  async addComputer() {
    if (this.destroyed || this.adding) return;
    this.adding = true;
    try {
      const devices = (await api.devices()).filter(d=>d.online && !d.quarantined &&
        !this.attached(d) && pinStatus(d)==="match");
      if (this.destroyed) return;
      if (!devices.length) {
        this.notice.textContent="No other verified computers online. Pair another computer from Devices before starting this session.";
        return;
      }
      const select = h("select",{class:"input","aria-label":"Computer to add"},
        devices.map(d=>h("option",{value:d.id},describe({device:d}))));
      const ok = await modal({title:"Connect another computer",signal:this.abortSignal(),
        body:h("div",{class:"field"},select,h("p",{},"This opens another encrypted session and may replace its current viewer. Each computer needs its own approved browser access.")),
        actions:[{label:"Cancel",value:false},{label:"Connect computer",value:true,kind:"primary"}]});
      const device = devices.find(d=>d.id===select.value);
      if (ok && device && !this.destroyed) await this.connect(device, this);
    } catch (err) { this.notice.textContent=err.message; }
    finally { this.adding=false; }
  }

  abortSignal() {
    this.controller?.abort();
    this.controller = new AbortController();
    return this.controller.signal;
  }

  attach(device,session) {
    if (this.destroyed || this.attached(device) || pinStatus(device)!=="match") return session.stop();
    const host = {device,session,tools:[]};
    this.hosts.set(device.id,host);
    const drop = message=>this.drop(host,message);
    session.addEventListener("info",({detail:info})=>{
      if (this.hosts.get(device.id)!==host) return;
      const allowed = knownTools(info.agent_tools);
      const tools = knownTools(info.task_tools).filter(tool=>allowed.includes(tool));
      if (session.observer || !info.capabilities?.includes("shell") || !tools.length ||
          !Number.isSafeInteger(info.operator_until) || info.operator_until*1000<=Date.now())
        return drop("No task access. Check this computer’s MFA and workspace.");
      if (host.agents && host.tools.join()!==tools.join()) return drop("Task permissions changed.");
      host.tools=tools;
      host.until=info.operator_until*1000;
      if (!host.agents) {
        host.agents=new AgentWorkspace({session,container:this.remote,toast,
          onSlotsChanged:()=>this.refresh(),
          onTaskOutput:(...args)=>this.output(device.id,...args)},tools);
        host.agents.root.classList.add("hidden");
        if (info.persistent_tasks === true) host.agents.watchTasks();
      }
      this.notice.textContent="";
      this.refresh();
    });
    session.addEventListener("packet",({detail:p})=>{if(p.channel===3) host.agents?.handlePacket(p);});
    for (const name of ["lost","quarantined","revoked"]) session.addEventListener(name,()=>drop("Connection ended."));
    session.addEventListener("status",({detail})=>{
      if (["fatal","closed","waiting","takeover","needs-action"].includes(detail.state)) drop(detail.message);
    });
    this.refresh();
    session.start();
  }

  drop(host,reason="Disconnected") {
    if (this.hosts.get(host.device.id)!==host || host.primary) return;
    this.hosts.delete(host.device.id);
    host.agents?.destroy();
    host.session.stop();
    this.jobs=this.jobs.filter(job=>job.host!==host);
    this.notice.textContent=describe(host)+" · "+reason;
    this.refresh();
  }

  refresh() {
    if (this.destroyed) return;
    const slots=this.slots();
    this.pool.replaceChildren(...Array.from(this.hosts.values(),host=>
      h("div",{class:"allocation-host"},h("strong",{},describe(host)),
        h("small",{},host.agents?.syncing ? "Reading host tasks…" : host.agents ? slots.filter(s=>s.host===host).length+" idle / "+host.tools.length+" agents" : host.primary ? "No task workspace configured" : "Connecting…"),
        !host.primary && button("Disconnect computer",()=>this.drop(host)))));
    for (const row of this.rows) {
      row.select.replaceChildren(h("option",{value:""},"Choose an idle agent"),
        ...slots.map(s=>h("option",{value:s.key},s.name)));
      row.select.value=row.key;
    }
    this.checkDraft(slots);
    this.outcomes.invalidate();
    this.outcomes.update();
    this.history.replaceChildren(...this.jobs.map(job=>job.card));
  }

  checkDraft(slots) {
    this.rebalance.hidden=!this.rows.length;
    this.rebalance.disabled=!slots.length || !!this.reviewing;
    this.review.disabled=true;
    let message="";
    if (!slots.length) message="No idle agents. Unlock a task workspace, close a finished terminal or add a computer.";
    else if (this.rows.length>slots.length) message="Only "+slots.length+" agents are idle. Remove extra parts or add a computer.";
    else if (this.rows.length) {
      try {
        const plan=checkPlan(this.rows.map(r=>({key:r.select.value,prompt:r.text.value})),slots);
        const hosts=new Set(plan.map(item=>item.host)).size;
        const temporary=plan.filter(item=>!item.host.agents.feed).length;
        message=plan.length+" ready · "+hosts+(hosts===1?" computer":" computers");
        if (temporary) message+=" · "+temporary+" end on disconnect";
        if (hosts<plan.length) message+=" · Shared workspace. Avoid overlapping edits.";
        this.review.disabled=!!this.reviewing;
      } catch(err) { message=err.message; }
    }
    if (this.preflight.textContent!==message) this.preflight.textContent=message;
  }

  balanceRows() {
    const keys=balance(this.slots(),this.rows.length);
    this.rows.forEach((row,i)=>{row.key=keys[i]||"";});
    this.version++;
    this.refresh();
  }

  async planLocal() {
    try {
      if (this.rows.length) {
        const ok=await modal({title:"Replace draft parts?",signal:this.abortSignal(),
          body:h("p",{},"Planning again replaces the instructions and assignments below. Running tasks are unaffected."),
          actions:[{label:"Cancel",value:false},{label:"Replace draft",value:true,kind:"primary"}]});
        if (!ok || this.destroyed) return;
      }
      const parts=localDraft(this.input.value,this.slots().length);
      this.rows=[];
      this.editor.replaceChildren();
      parts.forEach(part=>this.addRow(part));
      this.balanceRows();
      this.notice.textContent="Local draft · Each selected agent receives the goal after approval. Analysis instructions are not a sandbox.";
      this.rows[0].text.focus();
    } catch(err) { this.notice.textContent=err.message; }
  }

  addRow(prompt) {
    if (this.rows.length>=12) return toast("Review up to 12 parts at a time.");
    const slot=this.slots().find(s=>!this.rows.some(r=>r.key===s.key));
    const row={key:slot?.key||""};
    row.select=h("select",{class:"input","aria-label":"Assigned agent",onchange:()=>{row.key=row.select.value;this.checkDraft(this.slots());}});
    row.text=h("textarea",{class:"input",rows:2,"aria-label":"Part instructions"});
    row.text.value=prompt;
    if (prompt.length>180) row.text.rows=5;
    row.root=h("div",{class:"allocation-part"},row.text,row.select,button("Remove",()=>{
      this.version++;
      row.root.remove();
      this.rows=this.rows.filter(r=>r!==row);
      this.refresh();
    }));
    this.version++;
    this.rows.push(row);
    this.editor.append(row.root);
    this.refresh();
  }

  async suggest() {
    if (this.waiting) return;
    const goal=this.input.value.trim();
    const version=this.version;
    if (!goal || new TextEncoder().encode(goal).length>600) {
      this.notice.textContent="Describe your goal in up to 600 bytes first.";
      return;
    }
    try {
      const info=await api.advisor();
      if (this.destroyed) return;
      if (!info.enabled) return modal({title:"Set up AI",body:providerSetup(),signal:this.abortSignal()});
      if (!info.remaining) throw Error("Daily AI request limit reached.");
      const ok=await modal({title:"Review AI request",signal:this.abortSignal(),
        body:h("div",{class:"field"},providerPicker(info),h("p",{},"Only this goal goes to the selected provider. One request, up to 600 output tokens. Suggestions replace the draft parts and cannot launch tasks."),
          h("pre",{},goal)),actions:[{label:"Cancel",value:false},{label:"Suggest parts",value:true,kind:"primary"}]});
      if (!ok || this.destroyed) return;
      await this.ctx.ensureStepUp();
      if (this.destroyed) return;
      this.waiting=true;
      this.notice.textContent="Waiting for task suggestions…";
      const result=await api.ask({origin:info.origin,model:info.model,question:goal,evidence:"",split:true});
      if (this.destroyed) return;
      if (this.input.value.trim()!==goal || version!==this.version) {
        this.notice.textContent="Your draft changed. Kept your edits instead of applying the suggestion.";
        return;
      }
      if (!Array.isArray(result.parts)||!result.parts.length) throw Error("No valid task list returned. Nothing was sent to computers.");
      this.input.value=result.parts.join("\n");
      this.split();
      this.notice.textContent="AI draft · Check each instruction and assignment before running.";
    } catch(err) {this.notice.textContent=err.message;}
    finally { this.waiting=false; }
  }

  split() {
    try {
      const parts=splitWork(this.input.value);
      this.rows=[];
      this.editor.replaceChildren();
      parts.forEach(part=>this.addRow(part));
      this.notice.textContent=parts.length>this.slots().length ? "Add another computer or remove unassigned parts." : "";
    } catch(err) { this.notice.textContent=err.message; }
  }

  async dispatch() {
    if (this.reviewing) return;
    this.reviewing=true;
    this.refresh();
    try {
      const rows=this.rows.map(row=>({key:row.select.value,prompt:row.text.value}));
      const plan=checkPlan(rows,this.slots());
      const ok=await modal({title:"Review parallel tasks",signal:this.abortSignal(),
        body:h("div",{class:"allocation-rows"},
          h("p",{},"These tasks run concurrently with normal CLI approvals. Agents on one computer share a project. Avoid overlapping edits. Providers may receive prompts."),
          plan.map(item=>h("section",{},h("strong",{},item.name),
            h("p",{},item.host.agents.feed ? "Continues after disconnect. Stopping Agent loses history. Save results before upgrading." : "Ends on disconnect."),
            h("pre",{},item.prompt)))),
        className:"allocation-review",
        actions:[{label:"Cancel",value:false},{label:"Run "+plan.length+" tasks",value:true,kind:"primary"}]});
      if (!ok || this.destroyed) return;
      const checked=checkPlan(rows,this.slots());
      if (checked.some((item,i)=>item.host!==plan[i].host)) throw Error("Computer session changed. Review again.");
      this.outcomes.filter.value="all";
      for (const item of plan) this.start(item);
      this.version++;
      this.editor.replaceChildren();
      this.rows=[];
      this.input.value="";
      this.notice.textContent="Check each terminal for approvals and results.";
    } catch(err) { this.notice.textContent=err.message; }
    finally { this.reviewing=false; this.refresh(); }
  }

  start(item) {
    const {host,tool}=item;
    const agents=host.agents;
    const job=this.card(item);
    agents.picker.value=tool;
    agents.launch(false,item.prompt);
    job.panel=agents.sessions.get(tool);
    if (!job.panel) {
      job.status.textContent="Not started";
      job.state="rejected";
      job.closed=true;
      job.view.disabled=job.stop.disabled=true;
    }
    if (!host.primary) agents.hide();
    this.ctx.onActivity?.(item.name+(job.panel ? " · start requested" : " · not started"));
    return job;
  }

  card(item) {
    const {host,tool}=item;
    const agents=host.agents;
    const job={...item,status:h("strong",{},"Starting…"),result:h("pre",{})};
    const current=()=>job.panel && agents.sessions.get(tool)===job.panel;
    job.view=button("Open terminal",()=>{
      if (!current()) return;
      if (host.primary) this.openPrimary();
      else {
        for (const peer of this.hosts.values()) if (!peer.primary && peer.agents)
          peer.agents.root.classList.toggle("hidden",peer!==host);
        this.remote.scrollIntoView({block:"nearest"});
      }
      agents.select(tool);
    });
    job.stop=button("Close task",()=>{if(current()) agents.close(tool);this.refresh();});
    job.card=h("article",{class:"allocation-job"},h("div",{class:"allocation-bar"},h("strong",{},item.name),job.status),
      h("p",{},item.prompt),job.result,h("div",{class:"allocation-bar"},job.view,job.stop));
    job.state="starting";
    this.outcomes.attach(job);
    this.jobs.unshift(job);
    if (this.jobs.length>60) this.jobs=this.jobs.filter((j,i)=>i<60 || !j.closed);
    return job;
  }

  output(id,tool,status,text,record) {
    const host = this.hosts.get(id);
    if (!host) return;
    let job=this.jobs.find(j=>j.host===host && j.tool===tool &&
      (record ? j.id===record.shell_id : !j.id && !j.closed));
    if (record) {
      if (record.state==="expired") {
        this.jobs=this.jobs.filter(j=>j!==job);
        this.refresh();
        return;
      }
      if (!job && record.state==="starting") {
        job=this.jobs.find(j=>j.host===host && j.tool===tool && !j.id && !j.closed);
        if (job) job.id=record.shell_id;
      }
      if (!job) {
        job=this.card({host,tool,id:record.shell_id,name:describe(host)+" / "+labels[tool],
          prompt:record.started_at ? new Date(record.started_at*1000).toLocaleString() : "Reviewed task"});
        this.refresh();
      }
      const panel=host.agents.sessions.get(tool);
      if (panel?.jobId===record.shell_id) job.panel=panel;
      const live=["starting","running"].includes(record.state);
      if (record.closed || panel !== job.panel) job.panel = null;
      job.view.disabled = job.stop.disabled = !job.panel;
      job.stop.textContent = live ? "Stop task" : "Close terminal";
      if (live) job.closed=false;
      if (!live && !job.closed) {
        job.closed=true;
        this.refresh();
      }
    }
    if (!job) return;
    if (record) {
      job.state=record.state;
      job.code=record.code;
      job.synced=Number.isSafeInteger(record.position) && record.position>=record.offset;
      job.trimmed=record.truncated || (text?.length||0)>4000;
    } else if (status==="Session closed" || status.startsWith("Process exited")) {
      job.state="unconfirmed";
    } else if (status!=="Starting…") job.state="running";
    job.status.textContent=status;
    if (text!==undefined) job.result.textContent=text.slice(-4000);
    this.outcomes.update();
    if (status==="Session closed") {
      job.closed=true;
      job.view.disabled=job.stop.disabled=true;
      this.refresh();
    }
  }
  show() {this.refresh();}
  hide() {for (const host of this.hosts.values()) if (!host.primary) host.agents?.hide();}
  onSessionReady() {this.refresh();}
  onSessionLost() {this.destroy();}
  destroy() {
    this.destroyed=true;
    this.outcomes.invalidate();
    this.controller?.abort();
    for (const host of this.hosts.values()) if (!host.primary) this.drop(host);
    this.jobs=[];
    this.hosts.clear();
    this.root.remove();
  }
}
