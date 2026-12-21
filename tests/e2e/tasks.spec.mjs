// A real, empty gateway. No enrolled devices, viewer connections or host credentials.
import { test, expect } from "@playwright/test";
import { randomBytes } from "node:crypto";
import { execFileSync, spawn } from "node:child_process";
import { createServer } from "node:http";
import { once } from "node:events";
import fs from "node:fs";
import os from "node:os";
import path from "node:path";
import { fileURLToPath } from "node:url";

test("create and delegate a task without any devices", async ({page}) => {
  const dir = fs.mkdtempSync(path.join(os.tmpdir(),"desqlo-task-"));
  const root = fileURLToPath(new URL("../../",import.meta.url));
  const server = process.env.DESQLO_E2E_SERVER || path.join(root,"target/debug/desqlo-server");
  const password = randomBytes(20).toString("hex");
  const port = Number(process.env.DESQLO_E2E_PORT || 8091) + 1;
  const base = "http://localhost:" + port;
  const loopback = "http://127.0.0.1:" + port;
  const db = ["--db",path.join(dir,"gateway.db")];
  const credential = path.join(dir,"token");
  const sockets = [];
  page.on("websocket", ws => sockets.push(ws.url()));
  let gateway, provider;
  const questions=[];
  const advisor=createServer(async(req,res)=>{
    let raw="";
    for await(const chunk of req) raw+=chunk;
    questions.push({body:JSON.parse(raw),auth:req.headers.authorization});
    const content=questions.length===1 ? "No fleet evidence. <b>Untrusted</b>" :
      JSON.stringify({workflow:"parallel",title:"Release readiness",reason:"A separate challenge can test the release assumptions.",
        context:"Linux integration tests passed.",missing:"macOS results are missing.",criteria:"Require passing tests on both platforms."});
    res.end(JSON.stringify({choices:[{finish_reason:"stop",message:{content}}],usage:{total_tokens:126}}));
  });
  try {
    execFileSync(server,[...db,"init-admin","--password",password]);
    fs.writeFileSync(credential,execFileSync(server,[...db,"add-delegate","freehand-lab"]),{mode:0o600});
    advisor.listen(0,"127.0.0.1");
    await once(advisor,"listening");
    const keyFile=path.join(dir,"advisor-key");
    fs.writeFileSync(keyFile,"synthetic-advisor",{mode:0o600});
    const origin="http://127.0.0.1:"+advisor.address().port;
    const policy={daily_cents:200,workers:[
      {name:"first",role:"analysis",cents:10},{name:"second",role:"analysis",cents:15},
      {name:"auditor",role:"review",cents:20}
    ]};
    const env={...process.env,DESQLO_MODEL_POLICY:JSON.stringify(policy),DESQLO_AI_ORIGIN:origin,DESQLO_AI_MODEL:"fixture",DESQLO_AI_KEY_FILE:keyFile,DESQLO_AI_DAILY_CALLS:"2"};
    gateway = spawn(server,[...db,"serve","--listen","127.0.0.1:"+port,"--rp-origin",base,"--rp-id","localhost"], {env,stdio:["ignore","ignore","inherit"]});
    await expect.poll(async () => {
      if (gateway.exitCode !== null) throw Error("Test gateway exited");
      return fetch(loopback).then(r=>r.ok).catch(()=>false);
    }).toBe(true);
    const data={origin,model:"fixture",question:"test",evidence:"none"};
    expect((await page.request.post(base+"/api/advisor",{data})).status()).toBe(401);
    await page.goto(base);
    await expect(page.getByRole("heading",{name:"Sign in to your fleet"})).toBeVisible();
    if (process.env.DESQLO_DOCS_CAPTURE === "1") {
      await page.screenshot({path:path.join(root,"docs/images/ui-login.png")});
    }
    await page.locator('input[name="password"]').fill(password);
    await page.getByRole("button",{name:"Sign in",exact:true}).click();
    await expect(page.getByText("No devices enrolled yet.")).toBeVisible();
    await page.getByRole("button",{name:"Set up your first computer"}).click();
    const guide = page.getByRole("dialog",{name:"Connect computers"});
    await expect(guide).toContainText("without installing either Desqlo app");
    await expect(guide).toContainText("Local only");
    await expect(guide).toContainText("Install Agent only");
    await guide.getByRole("button",{name:"Done"}).click();
    await page.getByRole("button",{name:"Ask Desqlo"}).click();
    const ai=page.getByRole("dialog",{name:"Ask Desqlo"});
    await expect(ai).toContainText("2 requests left");
    expect(questions).toEqual([]);
    await ai.getByRole("button",{name:"Ask once"}).click();
    await expect(ai).toContainText("126 tokens");
    await expect(ai).toContainText("<b>Untrusted</b>");
    expect(questions[0].auth).toBe("Bearer synthetic-advisor");
    expect(questions[0].body.tools).toBeUndefined();

    expect(questions).toHaveLength(1);
    await ai.getByRole("button",{name:"Draft task"}).click();
    await expect(page.getByLabel("Instructions")).toHaveValue(/No fleet evidence/);
    await expect(page.getByRole("dialog").getByLabel("Delegate")).toHaveValue("");
    await page.keyboard.press("Escape");
    await page.getByRole("button",{name:"New task"}).click();
    const dialog = page.getByRole("dialog");
    await dialog.getByLabel("Title").fill("Review integration failures");
    await dialog.getByLabel("Instructions").fill("Identify affected modules and suggest tests. Do not modify files.");
    await dialog.getByRole("button",{name:"Create task"}).click();
    const row = page.locator(".task-row").first();
    await expect(row).toContainText("draft");
    await row.click();
    await dialog.getByLabel("Delegate").selectOption("freehand-lab");
    await dialog.getByRole("button",{name:"Assign"}).click();
    await expect(row).toContainText("queued");
    await page.reload();
    await page.locator(".tasks summary").click();
    await expect(row).toContainText("freehand-lab");
    const call = (args, input="") => JSON.parse(execFileSync("python3",[
      path.join(root,"scripts/delegate.py"),"--server",loopback,"--token-file",credential,...args
    ],{input,encoding:"utf8"}));
    const [task] = call(["list"]).tasks;
    const claimed = call(["claim",task.id,String(task.revision)]);
    expect(claimed.status).toBe("running");
    const progress = call(["progress",task.id,String(claimed.revision)],"Checking coverage");
    await expect(row).toContainText("Checking coverage");
    call(["completed",task.id,String(progress.revision)],"Two modules need regression coverage.");
    await expect(row).toContainText("completed");
    await row.click();
    await expect(dialog).toContainText("Two modules need regression coverage.");
    if (process.env.DESQLO_E2E_CHECK_IMAGE) {
      const worker = () => execFileSync("python3",["-B",path.join(root,"scripts/check_worker.py"),
        "--server",loopback,"--token-file",credential,"--image",process.env.DESQLO_E2E_CHECK_IMAGE,"--once"]);
      await page.keyboard.press("Escape");
      worker();
      await expect(page.locator(".worker-presence")).toContainText("Ready");
      await page.getByRole("button",{name:"New task"}).click();
      await dialog.getByLabel("Title").fill("Offline isolation fixture");
      await dialog.getByLabel("Execution").selectOption("0");
      await dialog.getByRole("button",{name:"Create task"}).click();
      await expect(row).toContainText("queued");
      worker();
      await expect(row).toContainText("completed");
      await row.click();
      await expect(dialog).toContainText("Offline check exited with status 0");
    }
    await page.keyboard.press("Escape");
    const modelKey = path.join(dir,"provider");
    fs.writeFileSync(modelKey, "synthetic-key", {mode:0o600});
    const roles = {first:"analysis", second:"analysis", auditor:"review"};
    for (const [name,role] of Object.entries(roles)) {
      fs.writeFileSync(path.join(dir,name),execFileSync(server,[...db,"add-delegate",name,"--role",role]),{mode:0o600});
    }
    const received = [];
    let release;
    const hold = new Promise(done => { release = done; });
    provider = createServer(async (req,res) => {
      let raw = "";
      for await (const chunk of req) raw += chunk;
      const body = JSON.parse(raw);
      const data = JSON.parse(body.messages[1].content);
      received.push({data,auth:req.headers.authorization,path:req.url,tools:body.tools});
      if (!data.inputs.length) await hold;
      if (data.title==="Continuity · Plan" && !data.instructions.startsWith("Recovery attempt.")) {
        res.writeHead(503);
        return res.end();
      }
      const content = data.title==="Recovery · Brief" ? JSON.stringify({approved:false,summary:"Restore evidence missing."})
        : body.messages[0].content.includes("Independently assess") ? JSON.stringify({approved:true,summary:"Both inputs agree."}) : data.title + " findings";
      res.end(JSON.stringify({choices:[{finish_reason:"stop",message:{content}}]}));
    });
    provider.listen(0,"127.0.0.1");
    await once(provider,"listening");
    const run = async name => {
      const child = spawn("python3",["-B",path.join(root,"scripts/model_worker.py"),
        "--server",loopback,"--token-file",path.join(dir,name),"--role",roles[name],
        "--model-origin","http://127.0.0.1:"+provider.address().port,
        "--model-key-file",modelKey,"--model","fixture"],{stdio:"inherit"});
      const [code] = await once(child,"exit");
      expect(code).toBe(0);
    };
    await page.reload();
    await expect(page.locator(".tasks summary")).toContainText("active");
    await expect(page.locator(".worker-presence")).toContainText("first · analysis · No recent poll");
    await page.getByRole("button",{name:"New task"}).click();
    await dialog.getByLabel("Title").fill("Scheduled analysis");
    await dialog.getByLabel("Instructions").fill("Wait for tomorrow.");
    await dialog.getByLabel("Execution").selectOption({label:"AI analysis · Automatic"});
    const later = new Date(Date.now()+86400000);
    await dialog.getByLabel("Earliest start").fill(new Date(later.getTime()-later.getTimezoneOffset()*60000).toISOString().slice(0,16));
    await dialog.getByRole("button",{name:"Create task"}).click();
    await expect(row.locator(".task-state")).toHaveText("scheduled");
    for (const title of ["Risk assessment","Coverage plan","Independent review"]) {
      await page.getByRole("button",{name:"New task"}).click();
      await dialog.getByLabel("Title").fill(title);
      await dialog.getByLabel("Instructions").fill("Identify gaps and cite evidence.");
      const review = title === "Independent review";
      await dialog.getByLabel("Execution").selectOption({label:review ? "AI review · auditor" : "AI analysis · Automatic"});
      if (review) {
        await dialog.getByRole("checkbox",{name:/Risk assessment/}).check();
        await dialog.getByRole("checkbox",{name:/Coverage plan/}).check();
        if (process.env.DESQLO_DOCS_CAPTURE === "1") {
          await page.setViewportSize({width:1280,height:1050});
          await dialog.screenshot({path:path.join(root,"docs/images/review-task.png")});
        }
      }
      await dialog.getByRole("button",{name:"Create task"}).click();
      await expect(row).toContainText(title);
    }
    await run("auditor");
    expect(received).toHaveLength(0);
    const parallel = Promise.all([run("first"),run("second")]);
    try {
      await expect.poll(()=>received.length).toBe(2);
      await expect(page.locator(".worker-presence")).toContainText("first · analysis · Busy");
      await expect(page.getByText("Preparing analysis",{exact:false})).toHaveCount(2);
    } finally {
      release();
      await parallel;
    }
    await run("auditor");
    expect(received).toHaveLength(3);
    for (const request of received) {
      expect(request.auth).toBe("Bearer synthetic-key");
      expect(request.path).toBe("/v1/chat/completions");
      expect(request.tools).toBeUndefined();
    }
    expect(received[2].data.inputs.map(i=>i.result).sort()).toEqual(["Coverage plan findings","Risk assessment findings"]);
    const reviewRow = page.locator(".task-row").filter({hasText:"Independent review"});
    await expect(reviewRow).toContainText("approved");
    await reviewRow.click();
    await expect(dialog).toContainText("Both inputs agree.");
    await dialog.getByRole("button",{name:"Useful",exact:true}).click();
    await expect(page.locator(".worker-presence")).toContainText("1/1 useful");
    await reviewRow.click();
    await expect(dialog.getByRole("button",{name:"Useful",exact:true})).toHaveAttribute("aria-pressed","true");
    await dialog.getByRole("button",{name:"Clear rating"}).click();
    await expect(page.locator(".worker-presence")).not.toContainText("1/1 useful");
    await page.getByRole("button",{name:"Ask Desqlo"}).click();
    await ai.getByLabel("Plan a mission").check();
    const goal="Decide whether to release. Integration tests passed on Linux. macOS results are missing.";
    await ai.getByLabel("Question or goal").fill(goal);
    await ai.getByRole("button",{name:"Build plan"}).click();
    await expect(ai.locator(".advisor-answer")).toContainText("macOS results are missing.");
    expect(questions[1].body.messages[0].content).toContain("text-only missions");
    expect(JSON.parse(questions[1].body.messages[1].content).question).toBe(goal);
    expect((await page.request.post(base+"/api/advisor",{data})).status()).toBe(429);
    expect(questions).toHaveLength(2);
    if (process.env.DESQLO_DOCS_CAPTURE==="1") {
      await page.setViewportSize({width:1280,height:1300});
      await ai.screenshot({path:path.join(root,"docs/images/planner.png")});
    }
    await ai.getByRole("button",{name:"Review mission"}).click();
    await expect(dialog.getByLabel("Instructions")).toHaveValue(new RegExp(goal));
    await expect(dialog.getByLabel("Acceptance criteria")).toHaveValue("Require passing tests on both platforms.");
    await expect(page.locator(".task-row").filter({hasText:"Release readiness"})).toHaveCount(0);
    await dialog.getByLabel("Acceptance criteria").fill("Verify both builds.");
    await expect(dialog).toContainText("3 worker claims maximum");
    await dialog.getByText("Estimate worker cost").click();
    await dialog.getByLabel("Average analysis cost").fill("0.12");
    await dialog.getByLabel("Review cost").fill("0.25");
    await expect(dialog).toContainText("$0.49");
    await dialog.getByText("Estimate worker cost").click();
    await dialog.getByLabel("Propose a plan").selectOption("first");
    await dialog.getByLabel("Challenge assumptions").selectOption("first");
    await dialog.getByRole("button",{name:"Launch mission"}).click();
    await expect(dialog).toContainText("Choose two different analysts");
    await dialog.getByLabel("Challenge assumptions").selectOption("second");
    await dialog.getByLabel("Title").fill("Release readiness");
    if (process.env.DESQLO_DOCS_CAPTURE==="1") {
      await page.setViewportSize({width:1280,height:1300});
      await expect(dialog.locator(".form-error")).toBeEmpty();
      await dialog.screenshot({path:path.join(root,"docs/images/mission.png")});
    }
    await dialog.getByRole("button",{name:"Launch mission"}).click();
    await expect(page.locator(".task-row").filter({hasText:"Release readiness"})).toHaveCount(3);
    await run("auditor");
    expect(received).toHaveLength(3);
    await Promise.all([run("first"),run("second")]);
    await run("auditor");
    expect(received).toHaveLength(6);
    expect(received[5].data.instructions).toContain("Verify both builds.");
    expect(received[5].data.inputs.map(i=>i.title).sort()).toEqual(["Release readiness · Challenge","Release readiness · Plan"]);
    const brief=page.locator(".task-row").filter({hasText:"Release readiness · Brief"});
    await expect(brief).toContainText("approved");
    await expect(page.locator(".claim-cost")).toContainText("4 analysis · 2 review");
    await brief.click();
    await expect(dialog.locator(".mission-steps")).toContainText("Release readiness · Plan · completed");
    await expect(dialog.locator(".task-output")).toHaveText("Both inputs agree.");
    await page.keyboard.press("Escape");
    await page.getByRole("button",{name:"New task"}).click();
    await dialog.getByLabel("Title").fill("Recovery");
    await dialog.getByLabel("Instructions").fill("Propose a safe release after a failed backup check.");
    await dialog.getByLabel("Execution").selectOption({label:"Mission · Critique + revision"});
    await dialog.getByLabel("Propose a plan").selectOption("first");
    await dialog.getByLabel("Critique the plan").selectOption("second");
    await dialog.getByLabel("Acceptance criteria").fill("Require evidence of a successful restore.");
    await expect(dialog).toContainText("4 worker claims maximum");
    await dialog.getByRole("button",{name:"Launch mission"}).click();
    await expect(page.locator(".task-row").filter({hasText:"Recovery ·"})).toHaveCount(4);
    await run("second");
    expect(received).toHaveLength(6);
    expect(received[5].data.instructions).toContain("Verify both builds.");
    for (const worker of ["first","second","first","auditor"]) await run(worker);
    expect(received.slice(6).map(r=>r.data.inputs.length)).toEqual([0,1,2,3]);
    expect(received[8].data.inputs[1].result).toBe("Recovery · Critique findings");
    expect(received[9].data.instructions).toContain("successful restore");
    const verdict=page.locator(".task-row").filter({hasText:"Recovery · Brief"});
    await expect(verdict).toContainText("failed");
    await verdict.click();
    await expect(dialog.locator(".task-output")).toHaveText("Restore evidence missing.");
    await page.keyboard.press("Escape");
    const mission={id:crypto.randomUUID(),title:"Invalid backup",goal:"Check",analysts:["first"],reviewer:"auditor",backup:"second",max_claims:2};
    for (const data of [mission,{...mission,max_claims:3,backup:"first"},{...mission,max_claims:3,backup:"auditor"}]) {
      expect((await page.request.post(base+"/api/missions",{data})).status()).toBe(400);
    }
    await page.getByRole("button",{name:"New task"}).click();
    await dialog.getByLabel("Title").fill("Continuity");
    await dialog.getByLabel("Instructions").fill("Assess evidence");
    await dialog.getByLabel("Execution").selectOption({label:"Mission · Plan + review"});
    await dialog.getByLabel("Propose a plan").selectOption("first");
    await expect(dialog.getByLabel("Backup analyst")).toHaveValue("");
    await dialog.getByLabel("Backup analyst").selectOption("second");
    await expect(dialog).toContainText("3 worker claims maximum");
    if(process.env.DESQLO_DOCS_CAPTURE==="1") await dialog.screenshot({path:path.join(root,"docs/images/backup.png")});
    await dialog.getByRole("button",{name:"Launch mission"}).click();
    const resumed=page.locator(".task-row").filter({hasText:"Continuity · Plan"});
    await expect(resumed).toHaveCount(1);
    for (const worker of ["first","first","second","auditor"]) await run(worker);
    expect(received).toHaveLength(13);
    expect(received[11].data.instructions).toContain("Recovery attempt.");
    expect(received[12].data.inputs).toHaveLength(1);
    expect(received[12].data.inputs[0].result).toBe("Continuity · Plan findings");
    await expect(resumed).toContainText("completed");
    await resumed.click();
    await expect(dialog).toContainText("Recovery used · first → second");
    await page.keyboard.press("Escape");
    await expect(page.locator(".supervision")).toContainText("$0.10 remaining");
    for (const title of ["Final allocation","Over budget"]) {
      const response=await page.request.post(base+"/api/tasks",{data:{title,instructions:"Check",role:"analysis"}});
      expect(response.status()).toBe(200);
    }
    await Promise.all([run("second"),run("first")]);
    await run("first");
    expect(received).toHaveLength(14);
    expect(received[13].data.title).toBe("Final allocation");
    await expect(page.locator(".supervision")).toContainText("$0.00 remaining");
    await expect(page.locator(".supervision")).toContainText("Daily allowance too low");
    if(process.env.DESQLO_DOCS_CAPTURE==="1") await page.locator(".supervision").screenshot({path:path.join(root,"docs/images/routing.png")});
    expect(sockets).toEqual([]);
  } finally {
    advisor.closeAllConnections();
    advisor.close();
    provider?.closeAllConnections();
    provider?.close();
    if (gateway && gateway.exitCode === null) {
      const exited = once(gateway,"exit");
      gateway.kill();
      await exited;
    }
    fs.rmSync(dir,{recursive:true,force:true});
  }
});
