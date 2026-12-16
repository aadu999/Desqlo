import { test } from "node:test";
import assert from "node:assert/strict";
import { AgentWorkspace, JobFeed, ShellPanel } from "../../web/terminal.js";
import { Channel, Kind } from "../../web/protocol.js";

const record = {shell_id:"fixture",tool:"codex",state:"running",started_at:100,offset:10};
const packet = (offset,text) => {
  const payload = new TextEncoder().encode(text);
  return {payload,meta:{shell_id:record.shell_id,offset,next:offset+payload.length,end:10}};
};

test("reconnect is read-only, starts from the retained offset and ignores duplicate chunks",()=>{
  const sent=[], observed=[];
  const session={ready:true,observer:false,send:(...args)=>sent.push(args)};
  const feed=new JobFeed(session,["codex"],(job,data)=>observed.push([job.state,job.position,job.truncated,data?.length]));
  feed.poll();
  feed.status({jobs:[record,{...record,shell_id:"other",tool:"claude"}]});
  feed.status({jobs:[record]});
  feed.output(packet(5,"hé"));
  feed.output(packet(5,"hé"));
  feed.output(packet(8,"go"));
  feed.status({jobs:[{...record,state:"completed",code:0}]});
  assert.deepEqual(sent,[
    [Channel.Shell,Kind.JOB_LIST],
    [Channel.Shell,Kind.JOB_READ,{shell_id:"fixture",offset:0}],
    [Channel.Shell,Kind.JOB_READ,{shell_id:"fixture",offset:8}],
  ]);
  assert.deepEqual(observed,[
    ["running",0,undefined,undefined],["running",8,true,3],
    ["running",10,true,2],["completed",10,true,undefined],
  ]);
  feed.status({jobs:[]});
  assert.equal(feed.jobs.size,0);
  assert.equal(observed.at(-1)[0],"expired");
});

test("retained PTY detach never sends a close and operator input uses the job channel",()=>{
  const sent=[];
  const panel=Object.assign(Object.create(ShellPanel.prototype),{
    session:{ready:true,send:(...args)=>sent.push(args)},shellId:"fixture",background:true,
    view:{destroy(){}},root:{remove(){}},
  });
  panel.sendData("reply");
  panel.destroy();
  assert.deepEqual(sent,[[Channel.Shell,Kind.JOB_INPUT,{shell_id:"fixture"},new TextEncoder().encode("reply")]]);
  panel.background=false;
  panel.shellId="regular";
  panel.destroy();
  assert.equal(sent[1][1],Kind.SHELL_CLOSE);
});

test("history rendering interprets terminal formatting without answering replayed queries",()=>{
  const outputs=[];
  const workspace=Object.assign(Object.create(AgentWorkspace.prototype),{
    pending:new Map(),sessions:new Map(),ctx:{onTaskOutput:(...args)=>outputs.push(args)},
  });
  const job={...record,state:"completed",code:0,position:10};
  workspace.receiveJob(job,new TextEncoder().encode("\x1b[6n\x1b[32mfixture output\x1b[0m"));
  assert.equal(outputs[0][2],"fixture output");
  assert.equal(job.emu,undefined);
});

test("a delayed host list gates dispatch and reattaches the occupied tool",()=>{
  const launches=[];
  const workspace=Object.assign(Object.create(AgentWorkspace.prototype),{
    picker:{value:"codex"},pending:new Map(),sessions:new Map(),
    ctx:{session:{ready:true}},update(){},
  });
  workspace.feed=new JobFeed(workspace.ctx.session,["codex"],job=>workspace.receiveJob(job));
  workspace.launch(false,"must wait for the list");
  assert.equal(workspace.sessions.size,0);
  assert.equal(workspace.syncing,true);
  workspace.launch=(resume,prompt,restored)=>{
    launches.push(restored.shell_id);
    workspace.sessions.set(restored.tool,{jobId:restored.shell_id,shellId:restored.shell_id,setStatus(){}});
  };
  const packet={kind:Kind.JOB_STATUS,meta:{jobs:[{...record,offset:0}]}};
  workspace.handlePacket(packet);
  assert.equal(workspace.syncing,false);
  workspace.handlePacket(packet);
  assert.deepEqual(launches,["fixture"]);
  assert.equal(workspace.sessions.get("codex").shellId,"fixture");
});

test("a rejected start cannot displace the host's running terminal",()=>{
  const events=[];
  const stale={jobId:"local",shellId:"local",background:true,destroy:()=>events.push("detached")};
  const workspace=Object.assign(Object.create(AgentWorkspace.prototype),{
    pending:new Map([["local",Date.now()]]),sessions:new Map([["codex",stale]]),
    ctx:{session:{ready:true}},update(){},
    launch(resume,prompt,restored){events.push(restored.shell_id);},
  });
  workspace.feed=new JobFeed(workspace.ctx.session,["codex"],job=>workspace.receiveJob(job),()=>{});
  workspace.handlePacket({kind:Kind.JOB_STATUS,meta:{jobs:[{...record,offset:0}],error:"busy"}});
  assert.deepEqual(events,["detached","fixture"]);
  assert.equal(workspace.pending.size,0);
});

test("final alternate screen survives a single chunk and split VT transitions",()=>{
  const bytes=new TextEncoder().encode("\x1b[?1049hfinal-result\x1b[?1049l");
  for (const split of [bytes.length,3,bytes.length-2]) {
    const outputs=[];
    const workspace=Object.assign(Object.create(AgentWorkspace.prototype),{
      pending:new Map(),sessions:new Map(),ctx:{onTaskOutput:(...args)=>outputs.push(args)},
    });
    const job={...record,state:"completed",code:0,position:split,offset:bytes.length};
    workspace.receiveJob(job,bytes.slice(0,split));
    if (split < bytes.length) {
      job.position=bytes.length;
      workspace.receiveJob(job,bytes.slice(split));
    }
    assert.equal(outputs.at(-1)[2],"final-result");
  }
});
