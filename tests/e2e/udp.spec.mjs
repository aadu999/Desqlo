// Real ICE and SCTP on loopback, a temporary gateway and a headless observer.
import { test, expect } from "@playwright/test";
import { execFileSync, spawn } from "node:child_process";
import { randomBytes } from "node:crypto";
import { once } from "node:events";
import { mkdtempSync, rmSync } from "node:fs";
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


test.use({launchOptions:{
  ...(process.env.DESQLO_E2E_BROWSER_PATH ? {executablePath:process.env.DESQLO_E2E_BROWSER_PATH} : {}),
  args:["--allow-loopback-in-peer-connection","--disable-features=WebRtcHideLocalIpsWithMdns","--disable-background-networking"]
}});

test("encrypted replies use UDP then recover via the relay on data channel loss", async ({page}) => {
  const home = mkdtempSync(join(tmpdir(),"desqlo-link-"));
  const server = process.env.DESQLO_E2E_SERVER || fileURLToPath(new URL("../../target/debug/desqlo-server",import.meta.url));
  const agent = join(dirname(server),"desqlo-agent");
  const db = ["--db",join(home,"gateway.db")];
  const password = randomBytes(24).toString("hex");
  const port = await freePort();
  const base = "http://localhost:"+port;
  const local = "http://127.0.0.1:"+port;

  const env = Object.fromEntries(Object.entries(process.env).filter(([key])=>!key.startsWith("DESQLO_")));
  Object.assign(env,{HOME:home,DESQLO_ICE_SERVER:"127.0.0.1",DESQLO_HOST_PROFILE:"observer"});
  let gateway, observer;
  try {
    execFileSync(server,[...db,"init-admin"],{env,input:password+"\n"});
    const token = execFileSync(server,[...db,"add-device","--pair","Lab"],{env});
    gateway = spawn(server,[...db,"serve","--listen","127.0.0.1:"+port,"--rp-origin",base,"--rp-id","localhost"],{env,stdio:"ignore"});
    await expect.poll(()=>fetch(local).then(r=>r.ok).catch(()=>false)).toBe(true);
    const config = ["--config",join(home,"agent.json")];
    const enrollment = execFileSync(agent,[...config,"enroll","--server",local,"--token-stdin"],{input:token,env,encoding:"utf8"});

    observer = spawn(agent,[...config,"run","--headless"],{env,stdio:"ignore"});
    await page.addInitScript(()=>{
      window.RTCPeerConnection = class extends RTCPeerConnection {
        constructor(options) {
          if (options.iceServers.length) throw Error("Expected local ICE only");
          super(options);
          this.addEventListener("datachannel",({channel})=>{ window.testChannel = channel; });
        }
      };
    });
    let sockets = 0;
    page.on("websocket",()=>{ sockets++; });
    await page.goto(base);
    await page.locator('[name=password]').fill(password);
    await page.getByRole("button",{name:"Sign in",exact:true}).click();
    const card = page.locator(".device-card.online");
    await expect(card).toBeVisible();
    expect(enrollment).toContain(await card.locator(".fp").getAttribute("title"));
    await card.getByRole("button",{name:"Connect"}).click();
    await page.getByRole("button",{name:"Fingerprints match — trust"}).click();
    const route = page.locator(".latency");
    await expect(route).toHaveText(/Direct UDP · \d+ ms/);
    const before = sockets;
    await page.evaluate(()=>window.testChannel.close());
    await expect(route).toHaveText(/Relay · \d+ ms/,{timeout:30000});
    expect(sockets).toBeGreaterThan(before);
    await page.getByRole("button",{name:"Disconnect"}).click();
  } finally {
    for (const proc of [observer,gateway]) {
      if (proc && proc.exitCode === null && proc.signalCode === null) {
        const done = once(proc,"exit");
        proc.kill();
        await done;
      }
    }
    rmSync(home,{recursive:true,force:true});
  }
});
