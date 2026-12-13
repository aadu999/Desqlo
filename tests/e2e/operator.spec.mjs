// Real gateway, timed local grant and disposable agent. No live host data.
import { test, expect } from "@playwright/test";
import { execFileSync, spawn } from "node:child_process";
import { randomBytes } from "node:crypto";
import { once } from "node:events";
import { mkdtempSync, rmSync, writeFileSync } from "node:fs";
import { createServer } from "node:net";
import { tmpdir } from "node:os";
import { join, dirname } from "node:path";
import { fileURLToPath } from "node:url";

async function listen(server, port=0) {
  server.listen(port,"127.0.0.1");
  await once(server,"listening");
  return server.address().port;
}

async function freePort() {
  const server = createServer();
  const port = await listen(server);
  await new Promise(resolve=>server.close(resolve));
  return port;
}

test("host requires the pinned browser and revokes active operator access", async ({page}) => {
  const home = mkdtempSync(join(tmpdir(),"desqlo-pin-"));
  const server = process.env.DESQLO_E2E_SERVER || fileURLToPath(new URL("../../target/debug/desqlo-server",import.meta.url));
  const agent = join(dirname(server),"desqlo-agent");
  const db = ["--db",join(home,"gateway.db")];
  const password = randomBytes(24).toString("hex");
  const port = await freePort();
  const base = "http://localhost:"+port;
  const local = "http://127.0.0.1:"+port;
  const pin = join(home, "pin.json");
  let gateway, host;
  try {
    const env = {...process.env, HOME:home, DESQLO_HOST_PROFILE:"trusted-operator",
      DESQLO_OPERATOR_KEY_FILE:pin, DESQLO_OPERATOR_UNTIL:String(Math.floor(Date.now()/1000)+300)};
    execFileSync(server,[...db,"init-admin"],{input:password+"\n"});
    const token = execFileSync(server,[...db,"add-device","--pair","Lab"]);
    gateway = spawn(server,[...db,"serve","--listen","127.0.0.1:"+port,"--rp-origin",base,"--rp-id","localhost"],{env,stdio:"ignore"});
    await expect.poll(()=>fetch(local).then(r=>r.ok).catch(()=>false)).toBe(true);
    const config = ["--config",join(home,"agent.json")];
    const enrollment = execFileSync(agent,[...config,"enroll","--server",local,"--token-stdin"],{input:token,env,encoding:"utf8"});
    host = spawn(agent,[...config,"run","--headless"],{env,stdio:"ignore"});
    await page.goto(base);
    await page.locator('[name=password]').fill(password);
    await page.getByRole("button",{name:"Sign in",exact:true}).click();
    const card = page.locator(".device-card.online");
    await expect(card).toBeVisible();
    expect(enrollment).toContain(await card.locator(".fp").getAttribute("title"));
    await card.getByRole("button",{name:"Connect"}).click();
    await page.getByRole("button",{name:"Fingerprints match — trust"}).click();
    const badge = page.locator(".e2ee-badge");
    const disconnect = page.getByRole("button",{name:"Disconnect",exact:true});
    const reconnect = () => card.getByRole("button",{name:"Connect"}).click();
    await expect(badge).toContainText("View only");
    await disconnect.click();
    await card.getByRole("button",{name:"Operator key"}).click();
    const record = JSON.parse(await page.getByLabel("Operator key record").inputValue());
    await page.getByRole("button",{name:"Done",exact:true}).click();
    for (const field of ["device","operator"]) {
      writeFileSync(pin, JSON.stringify({...record,[field]:randomBytes(32).toString("base64")}),{mode:0o600});
      await reconnect();
      await expect(badge).toContainText("View only");
      await expect(page.locator('[data-tab="shell"]')).toHaveCount(0);
      await disconnect.click();
    }
    writeFileSync(pin,JSON.stringify(record));
    await reconnect();
    await expect(badge).toContainText("Operator until");
    await expect(page.locator('[data-tab="shell"]')).toBeVisible();
    rmSync(pin);
    await expect(badge).toContainText("View only");
    await expect(page.locator('[data-tab="shell"]')).toHaveCount(0);

    // The same gateway login and device pin cannot substitute for the private key.
    await disconnect.click();
    writeFileSync(pin,JSON.stringify(record),{mode:0o600});
    await page.evaluate(() => new Promise((resolve, reject) => {
      const request = indexedDB.deleteDatabase("desqlo-operator");
      request.onsuccess = () => resolve();
      request.onerror = () => reject(request.error);
    }));
    await reconnect();
    await expect(badge).toContainText("View only");
    await expect(page.locator('[data-tab="shell"]')).toHaveCount(0);
  } finally {
    host?.kill();
    gateway?.kill();
    rmSync(home,{recursive:true,force:true});
  }
});
