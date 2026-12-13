import { h } from "./ui.js";
import { Channel, Kind } from "./protocol.js";

const profiles = ["Recommended", "AI Engineer", "Full Stack", "Cost Optimized", "Custom"];
const labels = {codex:"Codex", copilot:"GitHub Copilot", opencode:"OpenCode", gemini:"Gemini CLI",
  claude:"Claude Code", agy:"Antigravity CLI", freehand:"Microsoft FreeHand", ruff:"Ruff",
  prettier:"Prettier", typescript:"TypeScript", docker:"Docker", cargo:"Cargo", git:"Git"};

export function matchesProfile(profile, tool) {
  if (tool.reason) return false;
  switch (profile) {
    case "Recommended": return !!tool.recommended;
    case "AI Engineer": return ["codex","copilot","opencode","gemini","freehand"].includes(tool.key);
    case "Full Stack": return ["typescript","prettier","ruff"].includes(tool.key);
    case "Cost Optimized": return tool.key.startsWith("token/");
    default: return false;
  }
}

export class EnvironmentPanel {
  constructor({container, session}) {
    this.session = session;
    this.root = h("div", {class:"panel environment"});
    container.append(this.root);
    this.selected = new Set();
    this.tools = [];
    this.history = [];
    this.profile = "Custom";
  }

  show() { if (!this.loaded && !this.busy && this.session.ready) this.scan(); }
  hide() {}
  onSessionReady() { if (!this.root.classList.contains("hidden")) this.show(); }
  onSessionLost() { this.destroy(); }
  destroy() {
    this.approval = null;
    this.root.remove();
  }

  request(meta, message) {
    if (this.busy || !this.root.isConnected) return;
    this.busy = this.session.send(Channel.Shell, Kind.ENVIRONMENT, meta);
    this.message = this.busy ? message : "Reconnect to check the host.";
    this.render();
  }

  scan() {
    this.approval = null;
    this.selected.clear();
    this.profile = "Custom";
    this.request({op:"scan"}, "Checking host tools…");
  }

  handlePacket({meta}) {
    this.busy = false;
    this.loaded = true;
    this.approval = meta.approval;
    this.preview = meta.preview;
    if (meta.tools) this.tools = meta.tools;
    if (meta.history) this.history = meta.history;
    this.message = meta.error || (meta.complete ? "Plan finished. Check host activity for verification steps." : "");
    if (meta.complete || meta.error) {
      this.selected.clear();
      this.profile = "Custom";
    }
    this.render();
  }

  render() {
    const button = (title, onclick, primary=false, disabled=false) => h("button", {
      class:"btn btn-sm" + (primary ? " btn-primary" : ""), type:"button",
      disabled:this.busy || disabled, onclick,
    }, title);
    const body = h("div", {class:"env-body"},
      h("div", {class:"env-line"}, h("h2", {}, "Engineering environment"), button("Rescan", ()=>this.scan())),
      h("p", {class:"muted"}, "Only tools approved on this host can be selected. Review every change before it runs."),
      h("div", {role:"status", class:"env-status"}, this.message));
    if (this.approval) {
      body.append(h("h3", {}, "Review host plan"),
        h("p", {}, "These steps run as the agent account. Packages can execute code. Plugin hooks can process session data across projects. Approval expires in 90 seconds."),
        h("pre", {}, this.preview.join("\n\n")),
        h("div", {class:"env-line"}, button("Cancel", ()=>this.scan()),
          button("Apply changes", ()=>{
            const approval = this.approval;
            this.approval = null;
            this.request({op:"apply", approval}, "Applying changes… Keep this session connected.");
          }, true)));
    } else if (this.tools.length) {
      const review = button("Review plan", ()=>this.request({op:"plan",keys:[...this.selected]},
        "Preparing a one-time plan…"), true, !this.selected.size);
      const count = h("span", {class:"muted"});
      const update = () => {
        review.disabled = this.busy || !this.selected.size || this.selected.size > 12;
        count.textContent = this.selected.size + " selected · up to 12";
      };
      const picker = h("select", {class:"input","aria-label":"Setup profile",disabled:this.busy,
        onchange:()=>{
          this.profile = picker.value;
          this.selected = new Set(this.tools.filter(t=>matchesProfile(this.profile,t)).map(t=>t.key));
          this.render();
        }}, profiles.map(p=>h("option",{value:p,selected:this.profile===p},p)));
      update();
      body.append(h("div",{class:"env-line env-actions"},picker,count,review));
      const grid = h("div",{class:"env-grid"});
      for (const tool of [...this.tools].sort((a,b)=>Number(!!a.reason)-Number(!!b.reason))) {
        const name = Object.hasOwn(labels, tool.key) ? labels[tool.key] : tool.name;
        const check = h("input",{type:"checkbox","aria-label":name,checked:this.selected.has(tool.key),
          disabled:this.busy || !!tool.reason, onchange:()=>{
            if (check.checked) this.selected.add(tool.key);
            else this.selected.delete(tool.key);
            this.profile = picker.value = "Custom";
            update();
          }});
        grid.append(h("label",{},check,h("span",{},name),
          h("small",{class:"muted"},tool.reason || (tool.recommended ? "Recommended" : "Available"))));
      }
      body.append(grid);
    }
    if (this.history.length) {
      body.append(h("h3",{}, "Recent host activity"));
      for (const event of this.history) body.append(h("div",{class:"env-line"},
        h("span",{}, event.key), h("small",{class:"muted"},new Date(event.time*1000).toLocaleString()),
        h("strong",{},event.result === "Started" ? "Outcome unknown · check host" : event.result)));
    }
    this.root.replaceChildren(body);
  }
}
