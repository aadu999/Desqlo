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

test("Mac clipboard shortcuts cross an encrypted session on a private pasteboard", async ({page}) => {
  test.skip(!process.env.DESQLO_MAC_TEST_BIN, "Provide the desqlo-agent --lib test executable on macOS");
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
      DESQLO_OPERATOR_KEY_FILE:pin};
    execFileSync(server,[...db,"init-admin"],{input:password+"\n"});
    const token = execFileSync(server,[...db,"add-device","--pair","Lab"]);
    gateway = spawn(server,[...db,"serve","--listen","127.0.0.1:"+port,"--rp-origin",base,"--rp-id","localhost"],{env,stdio:"ignore"});
    await expect.poll(()=>fetch(local).then(r=>r.ok).catch(()=>false)).toBe(true);
    const config = ["--config",join(home,"agent.json")];
    const enrollment = execFileSync(agent,[...config,"enroll","--server",local,"--token-stdin"],{input:token,env,encoding:"utf8"});
    env.DESQLO_FIXTURE_CONFIG = config[1];
    host = spawn(process.env.DESQLO_MAC_TEST_BIN,["--ignored","clipboard_browser_fixture"],{env,stdio:"inherit"});
    // Keep Chrome isolated from the system clipboard. Ctrl+V on macOS uses readText.
    await page.addInitScript(() => {
      window.testText = "Browser selection 🍎";
      Object.defineProperty(navigator,"clipboard",{value:{
        readText:async()=>window.testText,
        writeText:async text=>{window.testText=text;},
      }});
    });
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
    await expect(page.getByRole("button",{name:"Get Mac text"})).toBeHidden();
    await disconnect.click();
    await card.getByRole("button",{name:"Operator key"}).click();
    const record = JSON.parse(await page.getByLabel("Operator key record").inputValue());
    await page.getByRole("button",{name:"Done",exact:true}).click();
    writeFileSync(pin,JSON.stringify(record),{mode:0o600});
    await reconnect();
    await expect(badge).toContainText("Operator until");
    const canvas = page.locator(".desktop-canvas");
    const fetchText = page.getByRole("button",{name:"Get Mac text"});
    await expect(fetchText).toBeVisible();
    await canvas.focus();
    await page.keyboard.press("Control+v");
    await page.evaluate(()=>{window.testText = "";});
    await fetchText.click();
    const localText = () => page.evaluate(()=>window.testText);
    await expect.poll(localText).toBe("Browser selection 🍎");
    await page.keyboard.press("Meta+c");
    await expect.poll(localText).toBe("Mac selection 🧪");
    await page.evaluate(()=>{window.testText = "";});
    await page.keyboard.press("Control+c");
    await expect.poll(localText).toBe("Mac selection 🧪");
    rmSync(pin);
    await expect(badge).toContainText("View only");
    await expect(fetchText).toBeHidden();
  } finally {
    host?.kill();
    gateway?.kill();
    rmSync(home,{recursive:true,force:true});
  }
});
