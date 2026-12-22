// Real JUnit publisher, observer Agent and gateway with disposable credentials.
import { evidenceMission, modelPolicy } from "./evidence-mission.mjs";
import { test, expect } from "@playwright/test";
import { execFileSync, spawn } from "node:child_process";
import { randomBytes } from "node:crypto";
import { once } from "node:events";
import { mkdtempSync, rmSync, writeFileSync, readFileSync, utimesSync } from "node:fs";
import { createServer } from "node:net";
import { tmpdir } from "node:os";
import { join, dirname } from "node:path";
import { fileURLToPath } from "node:url";

const fixture=JSON.parse(readFileSync(new URL("../fixtures/incident.json",import.meta.url)));
const publisher=fileURLToPath(new URL("../../scripts/report_tests.py",import.meta.url));
async function stop(child) {
  if (!child || child.exitCode!==null || child.signalCode!==null) return;
  const done=once(child,"exit");
  child.kill();
  await done;
}
const recording=process.env.DESQLO_INCIDENT_DEMO==="1";
test.use({viewport:{width:390,height:844},hasTouch:true,
  video: recording ? {mode:"on",size:{width:390,height:844}} : "off"});
test("phone incident survives gateway restart and refuses an old passing JUnit report",({page},info)=>walkthrough(page,info,false));
test("Aether analysts and reviewer advise without closing the incident",
  ({page},info)=>walkthrough(page,info,true));

async function walkthrough(page,testInfo,withAI){
  const frame=async(label,locator)=>{
    if (!recording) return;
    await locator.evaluate(el=>el.scrollIntoView({block:"center"}));
    await page.waitForTimeout(1800);
    await page.screenshot({path:testInfo.outputPath(label+".png")});
  };
  const server=process.env.DESQLO_E2E_SERVER || fileURLToPath(new URL("../../target/debug/desqlo-server",import.meta.url));
  const agent=join(dirname(server),"desqlo-agent");
  const temp=mkdtempSync(join(tmpdir(),"desqlo-incident-"));
  const env={HOME:temp,PATH:process.env.PATH,DESQLO_HOST_PROFILE:"observer",DESQLO_TEST_REPORT:join(temp,"runs.json")};
  const db=["--db",join(temp,"gateway.db")];
  const config=["--config",join(temp,"agent.json")];
  const password=randomBytes(24).toString("hex");
  const listener=createServer();
  listener.listen(0,"127.0.0.1");
  await once(listener,"listening");
  const port=listener.address().port;
  await new Promise(resolve=>listener.close(resolve));
  const local="http://127.0.0.1:"+port, base="http://localhost:"+port;
  let gateway,observer,reference;
  const start=async()=>{
    gateway=spawn(server,[...db,"serve","--listen","127.0.0.1:"+port,"--rp-origin",base,"--rp-id","localhost"],{env:withAI ? {...env,DESQLO_MODEL_POLICY:JSON.stringify(modelPolicy)} : env,stdio:"ignore"});
    await expect.poll(()=>fetch(local).then(r=>r.ok).catch(()=>false)).toBe(true);
  };
  const restart=async()=>{
    await stop(gateway);
    await start();
  };
  const publish=(run,when,environment=env)=>{
    const file=join(temp,"result.xml");
    writeFileSync(file,"<testsuite>"+"<testcase/>".repeat(run.passed)+
      "<testcase><failure>private-marker</failure></testcase>".repeat(run.failed)+"</testsuite>");
    utimesSync(file,when,when);
    execFileSync("python3",[publisher,run.suite,file,"--revision",run.revision],{env:environment});
  };
  const button=name=>page.getByRole("button",{name,exact:true});
  const now=()=>Math.floor(Date.now()/1000);
  const get=async path=>{
    const response=await page.request.get(base+"/api/"+path);
    expect(response.ok()).toBeTruthy();
    return response.json();
  };
  const outcome=page.locator('.recovery-list article[data-current="true"] .incident-outcome');
  const writes=[];
  page.on("request",r=>{
    if(r.method()==="POST" && !r.url().endsWith("/api/auth/login/password"))
      writes.push([new URL(r.url()).pathname,r.postDataJSON()?.action]);
  });
  try {
    execFileSync(server,[...db,"init-admin"],{env,input:password+"\n"});
    const token=execFileSync(server,[...db,"add-device","--pair","Pi A"],{env});
    await start();
    execFileSync(agent,[...config,"enroll","--server",local,"--token-stdin"],{env,input:token});
    const failure=now()-150;
    publish(fixture.baseline.run,failure);
    publish(fixture.baseline.run,failure);
    observer=spawn(agent,[...config,"run","--headless"],{env,stdio:"ignore"});
    const otherEnv={...env,DESQLO_TEST_REPORT:join(temp,"reference.json")};
    const other=["--config",join(temp,"peer.json")];
    const ticket=execFileSync(server,[...db,"add-device","--pair","Pi B"],{env});
    execFileSync(agent,[...other,"enroll","--server",local,"--token-stdin"],{env:otherEnv,input:ticket});
    publish(fixture.comparison.run,failure-20,otherEnv);
    reference=spawn(agent,[...other,"run","--headless"],{env:otherEnv,stdio:"ignore"});
    await page.goto(base);
    await page.locator("[name=password]").fill(password);
    await button("Sign in").click();
    await button("Track recovery").click({timeout:45000});
    const primary=async()=>(await get("devices")).find(d=>d.label==="Pi A");
    const first=await primary();
    await expect(page.locator(".incident-panel")).toContainText("Pi B");
    await frame("incident",page.locator(".incident-panel"));
    const compare=async (cells,label)=>{
      const details=page.locator(".bench-comparison");
      if(!await details.evaluate(el=>el.open)) await details.locator("summary").tap();
      const matrix=details.getByRole("table",{name:"Bench results by revision"});
      await expect(matrix.locator("td")).toHaveText(cells);
      await frame(label,matrix);
    };
    await compare(["Fail","Missing","Next","Pass"],"before-check");
    const openings=first.incidents.filter(i=>i.alert.failed==="E");
    expect(openings).toHaveLength(1);
    expect(openings[0].failure.run.finished_at).toBe(failure);
    expect(JSON.stringify(first)).not.toContain("private-marker");
    if(withAI) {
      await evidenceMission({page,base,local,server,temp,env,db,get,button,frame,restart});
      expect(await get("recoveries")).toEqual([]);
      expect(writes.every(([url])=>url.startsWith("/api/missions/"))).toBeTruthy();
      writes.length=0;
      await page.reload();
      await expect(page.locator(".incident-panel")).toContainText("Pi B");
    }
    // A cross-check on the peer informs the decision. It cannot fix Pi A.
    const pass=fixture.cases.find(c=>c.name==="matched").reports[0].run;
    const peerTime=now();
    publish(pass,peerTime,otherEnv);
    await expect.poll(async()=>(await get("devices")).find(d=>d.label==="Pi B")?.test_runs[0]?.finished_at,
      {timeout:45000}).toBe(peerTime);
    await button("Refresh evidence").click();
    await expect(button("Refresh evidence")).toBeEnabled();
    await compare(["Fail","Next","Pass","Pass"],"after-check");
    expect((await primary()).incidents.find(i=>i.opened===openings[0].opened &&
      i.alert.failed==="E")?.cleared).toBeNull();
    expect(await get("recoveries")).toEqual([]);
    await page.getByLabel("Corrective action").fill("Reseated the fixture. Rerun through lab CI.");
    await page.getByLabel("Expected rerun commit").fill(fixture.expected);
    await button("Record action").click();
    await expect(outcome).toContainText(/inconclusive/i);
    const [saved]=await get("recoveries");
    expect(saved.source.report_id).toBe(openings[0].failure.report_id);
    await restart();
    await page.reload();
    await expect(outcome).toContainText(/inconclusive/i);
    const report=async (timestamp,row=pass)=>{
      publish(row,timestamp);
      await expect.poll(async()=>(await primary()).test_runs[0]?.finished_at,{timeout:45000}).toBe(timestamp);
      await button("Refresh evidence").click();
      await expect(button("Refresh evidence")).toBeEnabled();
    };
    await report(saved.created-1);
    await expect(outcome).toContainText(/inconclusive/i);
    expect((await get("recoveries"))[0].closed).toBeNull();
    await frame("stale",outcome);
    await expect.poll(now).toBeGreaterThan(saved.created);
    const wrongTime=now();
    await report(wrongTime,fixture.comparison.run);
    await expect(outcome).toContainText(/mismatch/i);
    await frame("mismatch",outcome);
    await expect.poll(now).toBeGreaterThan(wrongTime);
    await report(now());
    await button("Check latest run").click();
    await expect(outcome).toContainText(/matched passing report/i);
    await page.reload();
    await expect(outcome).toContainText(/matched passing report/i);
    await frame("matched",outcome);
    const rows=await get("recoveries");
    expect(rows).toHaveLength(1);
    expect(rows[0].source).toEqual(saved.source);
    expect(rows[0].rerun.report_id).not.toBe(saved.source.report_id);
    expect(rows[0].rerun.run.revision).toBe(fixture.expected);
    expect(writes).toEqual([["/api/recoveries","record"],["/api/recoveries","check"]]);
  } finally {
    await stop(reference);
    await stop(observer);
    await stop(gateway);
    rmSync(temp,{recursive:true,force:true});
  }
}
