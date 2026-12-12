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
  try {
    execFileSync(server,[...db,"init-admin","--password",password]);
    fs.writeFileSync(credential,execFileSync(server,[...db,"add-delegate","freehand-lab"]),{mode:0o600});
    gateway = spawn(server,[...db,"serve","--listen","127.0.0.1:"+port,"--rp-origin",base,"--rp-id","localhost"], {stdio:["ignore","ignore","inherit"]});
    await expect.poll(async () => {
      if (gateway.exitCode !== null) throw Error("Test gateway exited");
      return fetch(loopback).then(r=>r.ok).catch(()=>false);
    }).toBe(true);
    await page.goto(base);
    await page.locator('input[name="password"]').fill(password);
    await page.getByRole("button",{name:"Sign in",exact:true}).click();
    await expect(page.getByText("No devices enrolled yet.")).toBeVisible();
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
      const content = data.inputs.length ? JSON.stringify({approved:true,summary:"Both inputs agree."}) : data.title + " findings";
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
    expect(sockets).toEqual([]);
  } finally {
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
