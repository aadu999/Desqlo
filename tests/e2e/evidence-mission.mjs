// Only synthetic reports and loopback services. All model traffic terminates here.
import {expect} from "@playwright/test";
import {createServer} from "node:http";
import {execFileSync,spawn} from "node:child_process";
import {once} from "node:events";
import {writeFileSync} from "node:fs";
import {join} from "node:path";
import {fileURLToPath} from "node:url";
import {randomUUID} from "node:crypto";

export const modelPolicy={daily_cents:115,workers:[
  {name:"revision",role:"analysis",cents:10},
  {name:"fixture",role:"analysis",cents:15},
  {name:"judge",role:"review",cents:20},
]};
const worker=fileURLToPath(new URL("../../scripts/model_worker.py",import.meta.url));
const advice="Compare H2 on B1 with H1 before changing the fixture.";
function reply(role,verdict){
  const common={evidence_refs:["R1","R2"],next_check:advice};
  if(role==="reviewer") return {...common,verdict,reason:verdict==="supported"
    ? "Both factors changed. A comparison can distinguish them." : "The proposed cause is unsupported."};
  return {...common,hypothesis:role==="host"?"The fixture may differ.":"The builds may differ.",
    missing_evidence:"No test selection or runner manifest.",
    expected_outcomes:"Different results suggest checking bench setup."};
}

export async function evidenceMission({page,base,local,server,temp,env,db,get,button,frame,restart}){
  const calls=[];
  let verdict="supported", release;
  const pending=new Promise(done=>{release=done;});
  const provider=createServer(async(req,res)=>{
    let raw="";
    for await(const chunk of req) raw+=chunk;
    const body=JSON.parse(raw);
    const content=JSON.parse(body.messages[1].content);
    const instruction=JSON.parse(content.instructions);
    calls.push({raw,body,content,instruction,path:req.url});
    if(verdict==="unavailable"){
      res.writeHead(503);
      return res.end("private-provider-error");
    }
    if(verdict==="hold") await pending;
    res.end(JSON.stringify({choices:[{finish_reason:"stop",message:{
      content:JSON.stringify(reply(instruction.role,verdict))}}]}));
  });
  const children=new Set();
  const key=join(temp,"model-key");
  writeFileSync(key,"synthetic-only",{mode:0o600});
  const run=async name=>{
    const role=modelPolicy.workers.find(w=>w.name===name).role;
    const child=spawn("python3",["-B",worker,"--server",local,"--token-file",join(temp,name),
      "--role",role,"--model-origin","http://127.0.0.1:"+provider.address().port,
      "--model-key-file",key,"--model","fixture"],{env,stdio:"ignore"});
    children.add(child);
    const [code]=await once(child,"exit");
    children.delete(child);
    return code;
  };
  const poll=async()=>{
    expect(await Promise.all(modelPolicy.workers.map(w=>run(w.name)))).toEqual([0,0,0]);
  };
  const review=page.locator(".evidence-review");
  const endpoint=base+"/api/missions/evidence";
  const post=data=>page.request.post(endpoint,{data});
  try {
    provider.listen(0,"127.0.0.1");
    await once(provider,"listening");
    for(const {name,role} of modelPolicy.workers){
      writeFileSync(join(temp,name),execFileSync(server,[...db,"add-delegate",name,"--role",role],{env}),{mode:0o600});
    }
    await poll();
    await page.reload();
    await button("Preview AI review").click();
    await page.getByLabel("Revision analyst",{exact:true}).selectOption("revision");
    await page.getByLabel("Host analyst",{exact:true}).selectOption("fixture");
    await page.getByLabel("Evidence reviewer",{exact:true}).selectOption("judge");
    await expect(review).toContainText("$0.45");
    await frame("approval",review.locator(".evidence-packet"));
    expect(calls).toEqual([]);
    expect((await get("tasks")).tasks).toEqual([]);
    await review.locator(".evidence-packet summary").click();
    const exact=JSON.parse(await review.locator(".evidence-packet pre").innerText());
    await review.locator(".evidence-packet summary").click();
    expect((await get("tasks")).tasks).toEqual([]);
    expect(calls).toEqual([]);
    const submitted=page.waitForRequest(r=>r.url()===endpoint && r.method()==="POST");
    await button("Share and start review").click();
    const launch=(await submitted).postDataJSON();
    expect(exact).toEqual(launch.packet);
    expect(launch.max_claims).toBe(3);
    await expect(review.locator(".evidence-step")).toHaveCount(3);
    expect((await post(launch)).ok()).toBe(false);
    expect(await run("judge")).toBe(0);
    expect(calls).toHaveLength(0);
    // Both analysts get the same snapshot without either analyst's answer.
    const work=Promise.all([run("revision"),run("fixture")]);
    await page.goto("about:blank");
    expect(await work).toEqual([0,0]);
    expect(calls).toHaveLength(2);
    // Restart while the tab is away and the reviewer has yet to claim the work.
    const before=await get("tasks");
    const ids=tasks=>tasks.map(t=>t.id).sort();
    const findings=before.tasks.filter(t=>t.role==="analysis" && t.status==="completed");
    expect(findings).toHaveLength(2);
    expect(before.tasks).toHaveLength(3);
    expect(before.routing.spent_cents).toBe(25);
    await restart();
    const resumed=await get("tasks");
    expect(ids(resumed.tasks)).toEqual(ids(before.tasks));
    expect(resumed.tasks.every(t=>t.mission===launch.id)).toBe(true);
    expect(resumed.routing.spent_cents).toBe(25);
    // Re-poll all roles. Only the reviewer may receive new work.
    await poll();
    expect((await get("tasks")).routing.spent_cents).toBe(45);
    expect(calls).toHaveLength(3);
    expect(calls.map(c=>c.instruction.role).sort()).toEqual(["host","reviewer","revision"]);
    for(const [i,{raw,body,content,instruction,path}] of calls.entries()){
      expect(path).toBe("/v1/chat/completions");
      expect(body.tools).toBeUndefined();
      expect(instruction.packet).toEqual(launch.packet);
      expect(content.inputs).toHaveLength(i===2?2:0);
      expect(raw).not.toMatch(/private-marker|Pi A|Pi B|a{40}|b{40}|report_id|received_at|finished_at/);
      for(const r of launch.snapshot.reports){
        expect(raw).not.toContain(r.device);
        expect(raw).not.toContain(r.report_id);
      }
    }
    expect(calls[2].content.inputs.map(i=>i.result).sort()).toEqual(findings.map(t=>t.result).sort());
    expect(calls[2].content.inputs.map(i=>JSON.parse(i.result).hypothesis).sort())
      .toEqual(["The builds may differ.","The fixture may differ."]);
    await page.goBack();
    await expect(review.locator(".evidence-verdict")).toContainText("Supported");
    await expect(review).toContainText(advice);
    await expect(review.locator(".evidence-facts > small")).toHaveText([
      "R1 H1/B1 · 9 passed · 1 failed · 0 skipped",
      "R2 H2/B2 · 10 passed · 0 failed · 0 skipped",
    ]);
    await frame("brief",review.locator(".evidence-verdict"));
    const records=(await get("tasks")).tasks;
    expect(ids(records)).toEqual(ids(before.tasks));
    for(const task of records){
      expect(task.evidence.snapshot).toEqual(launch.snapshot);
      expect(task.status).toBe("completed");
    }
    expect((await post(launch)).ok()).toBe(false);
    const single=()=>({...launch,id:randomUUID(),analysts:["revision"],max_claims:2});
    await poll();
    expect((await post({...single(),packet:{...launch.packet,secret:"unapproved"}})).ok()).toBe(false);
    expect((await post({...single(),reviewer:"revision"})).ok()).toBe(false);
    // A single analyst plus a dissenting reviewer cannot imply success.
    verdict="reject";
    expect((await post(single())).ok()).toBeTruthy();
    expect(await run("revision")).toBe(0);
    expect(await run("judge")).toBe(0);
    expect(calls.at(-1).content.inputs).toHaveLength(1);
    await page.reload();
    await expect(review.locator(".evidence-verdict").filter({hasText:"Rejected"})).toBeVisible();
    // An unavailable provider fails exactly one claim and blocks the reviewer.
    verdict="unavailable";
    await poll();
    const offline=single();
    expect((await post(offline)).ok()).toBeTruthy();
    expect(await run("revision")).toBe(0);
    await poll();
    const failed=(await get("tasks")).tasks.filter(t=>t.mission===offline.id);
    expect(failed.find(t=>t.role==="analysis").status).toBe("failed");
    expect(failed.find(t=>t.role==="review").blocked).toBe(true);
    expect(JSON.stringify(failed)).not.toContain("private-provider-error");
    expect(calls).toHaveLength(6);
    expect((await page.request.post(base+"/api/missions/"+offline.id+"/stop",{data:{}})).ok()).toBeTruthy();
    // A provider still holding a call after Stop cannot publish its late result.
    verdict="hold";
    await poll();
    const cancelled=single();
    expect((await post(cancelled)).ok()).toBeTruthy();
    const late=run("revision");
    await expect.poll(()=>calls.length).toBe(7);
    await page.reload();
    page.once("dialog",dialog=>dialog.accept());
    await button("Stop AI review").click();
    const stopped=async()=>(await get("tasks")).tasks.filter(t=>t.mission===cancelled.id);
    await expect.poll(async()=>(await stopped()).map(t=>t.status)).toEqual(["cancelled","cancelled"]);
    release();
    expect(await late).not.toBe(0);
    expect((await stopped()).every(t=>t.status==="cancelled")).toBeTruthy();
    await poll();
    expect((await get("tasks")).routing.spent_cents).toBe(95);
    expect((await post(single())).ok()).toBe(false);
    expect(calls).toHaveLength(7);
  } finally {
    release();
    for(const child of children) child.kill();
    provider.closeAllConnections();
    provider.close();
  }
}
