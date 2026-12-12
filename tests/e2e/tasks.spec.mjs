// A real, empty gateway. No enrolled devices, viewer connections or host credentials.
import { test, expect } from "@playwright/test";
import { randomBytes } from "node:crypto";
import { execFileSync, spawn } from "node:child_process";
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
  let gateway;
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
    call(["completed",task.id,String(claimed.revision)],"Two modules need regression coverage.");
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
    expect(sockets).toEqual([]);
  } finally {
    if (gateway && gateway.exitCode === null) {
      const exited = once(gateway,"exit");
      gateway.kill();
      await exited;
    }
    fs.rmSync(dir,{recursive:true,force:true});
  }
});
