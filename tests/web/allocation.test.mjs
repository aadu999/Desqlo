import { test } from "node:test";
import assert from "node:assert/strict";
import { splitWork, checkPlan } from "../../web/allocation.js";

test("one instruction per line, with explicit bounds",()=>{
  assert.deepEqual(splitWork("  audit\r\n\nreview  "),["audit","review"]);
  for(const text of [" ", "run\x00tool", "界".repeat(3000), "task\n".repeat(13)]) assert.throws(()=>splitWork(text));
});

test("one assignment per verified idle terminal, without implicit fallbacks",()=>{
  const slots=[{key:"one/codex"},{key:"two/codex"},{key:"one/claude"}];
  const rows=slots.map(({key})=>({key,prompt:key}));
  assert.deepEqual(checkPlan(rows,slots),rows);
  assert.throws(()=>checkPlan(rows,slots.slice(1)));
  assert.throws(()=>checkPlan([rows[0],rows[0]],slots));
  assert.throws(()=>checkPlan([],slots));
});

test("a completed task exposes Close terminal until detached",async()=>{
  const {AllocationPanel}=await import("../../web/allocation.js");
  const panel={jobId:"job"};
  const host={agents:{sessions:new Map([["codex",panel]])}};
  const job={host,id:"job",tool:"codex",stop:{},view:{},status:{}};
  const manager=Object.assign(Object.create(AllocationPanel.prototype),{
    hosts:new Map([["device",host]]),jobs:[job],outcomes:{update(){}},refresh(){},
  });
  const entry={shell_id:"job",state:"completed"};
  manager.output("device","codex","completed",undefined,entry);
  assert.equal(job.stop.disabled,false);
  assert.equal(job.stop.textContent,"Close terminal");
  host.agents.sessions.clear();
  manager.output("device","codex","completed",undefined,{...entry,closed:true});
  assert.equal(job.stop.disabled,true);
  assert.equal(job.view.disabled,true);
});
