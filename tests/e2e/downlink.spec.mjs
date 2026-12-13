// Real gateway, disposable observer and a delayed TCP link. No live host data.
import { test, expect } from "@playwright/test";
import { execFileSync, spawn } from "node:child_process";
import { randomBytes } from "node:crypto";
import { once } from "node:events";
import { mkdtempSync, rmSync } from "node:fs";
import { createServer, connect } from "node:net";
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

test("observer downlink carries encrypted replies, falls back and closes on logout", async ({page}) => {
  const home = mkdtempSync(join(tmpdir(),"desqlo-link-"));
  const server = process.env.DESQLO_E2E_SERVER || fileURLToPath(new URL("../../target/debug/desqlo-server",import.meta.url));
  const agent = join(dirname(server),"desqlo-agent");
  const db = ["--db",join(home,"gateway.db")];
  const password = randomBytes(24).toString("hex");
  const port = await freePort();
  const base = "http://localhost:"+port;
  const local = "http://127.0.0.1:"+port;
  const target = await freePort();
  const clients = new Set();
  const sockets = new Set();
  let connections = 0;
  let gateway, observer;
  const proxy = createServer(client=>{
    connections++;
    clients.add(client);
    const upstream = connect(target,"127.0.0.1");
    for (const sock of [client,upstream]) {
      sockets.add(sock);
      sock.on("error",()=>sock.destroy());
      sock.on("close",()=>{
        sockets.delete(sock);
        clients.delete(client);
        client.destroy();
        upstream.destroy();
      });
    }
    client.pipe(upstream);
    upstream.on("data",chunk=>{
      upstream.pause();
      setTimeout(()=>{
        if (!client.destroyed) client.write(chunk);
        upstream.resume();
      },80);
    });
  });
  try {
    const endpoint = "ws://127.0.0.1:"+await listen(proxy,process.env.DESQLO_TEST_LOSS === "1" ? 19191 : 0)+"/desqlo/downlink";
    const env = {...process.env, HOME:home, DESQLO_DIRECT_URL:endpoint, DESQLO_VIEWER_ORIGIN:base,
      DESQLO_DIRECT_PORT:String(target),DESQLO_HOST_PROFILE:"observer"};
    execFileSync(server,[...db,"init-admin"],{input:password+"\n"});
    const token = execFileSync(server,[...db,"add-device","--pair","Lab"]);
    gateway = spawn(server,[...db,"serve","--listen","127.0.0.1:"+port,"--rp-origin",base,"--rp-id","localhost"],{env,stdio:"ignore"});
    await expect.poll(()=>fetch(local).then(r=>r.ok).catch(()=>false)).toBe(true);
    const config = ["--config",join(home,"agent.json")];
    const enrollment = execFileSync(agent,[...config,"enroll","--server",local,"--token-stdin"],{input:token,env,encoding:"utf8"});
    const screen = process.env.DESQLO_TEST_XVFB === "1";
    observer = spawn(agent,[...config,"run",...(screen ? [] : ["--headless"])],{env,stdio:"ignore"});
    async function verifyPixels(color, expected) {
      if (!screen) return;
      const start = Date.now();
      execFileSync("xsetroot",["-solid",color]);
      await expect.poll(async()=>page.locator(".desktop-canvas").evaluate(canvas=>{
        const rgba = canvas.getContext("2d").getImageData(30,30,1,1).data;
        return [...rgba].slice(0,3);
      }),{intervals:[50,100,200]}).toEqual(expected);
      console.log("Screen change to observed RGB match (ms)", Date.now()-start);
    }
    await page.goto(base);
    await page.locator('[name=password]').fill(password);
    await page.getByRole("button",{name:"Sign in",exact:true}).click();
    const card = page.locator(".device-card.online");
    await expect(card).toBeVisible();
    expect(enrollment).toContain(await card.locator(".fp").getAttribute("title"));
    await card.getByRole("button",{name:"Connect"}).click();
    await page.getByRole("button",{name:"Fingerprints match — trust"}).click();
    const route = page.locator(".latency");
    await expect(route).toHaveText(/Direct ↓ · \d+ ms/);
    const ms = Number((await route.innerText()).match(/(\d+) ms/)[1]);
    expect(ms).toBeGreaterThanOrEqual(75);
    await verifyPixels("#225588",[34,85,136]);
    await route.click();
    const diagnostics = page.getByRole("dialog",{name:"Network diagnostics"});
    await expect(diagnostics).toContainText("95th percentile");
    await expect(diagnostics).toContainText("directly from the agent");
    if (process.env.DESQLO_DOCS_CAPTURE === "1") {
      await expect.poll(()=>diagnostics.locator("meter").count(),{timeout:22000}).toBeGreaterThanOrEqual(4);
      await diagnostics.screenshot({path:fileURLToPath(new URL("../../docs/images/network.png",import.meta.url))});
    }
    await diagnostics.getByRole("button",{name:"Close"}).click();
    const start = Date.now();
    for (const client of clients) client.destroy();
    await expect(route).toHaveText(/Relay · \d+ ms/);
    console.log("Delayed encrypted probe (ms)",ms,"fresh relay session (ms)",Date.now()-start);
    expect(connections).toBe(1);
    await verifyPixels("#884422",[136,68,34]);
    await page.getByRole("button",{name:"Disconnect"}).click();
    await card.getByRole("button",{name:"Connect"}).click();
    await expect(route).toHaveText(/Direct ↓ · \d+ ms/);
    // Revoke at the gateway without invoking the viewer disconnect handler.
    const revoked = Date.now();
    expect(await page.evaluate(async () => (await fetch("/api/auth/logout", {method:"POST"})).status)).toBe(200);
    await expect.poll(()=>clients.size).toBe(0);
    console.log("Gateway logout to downlink close (ms)", Date.now()-revoked);
    await expect(page.locator('[name=password]')).toBeVisible();
  } finally {
    for (const sock of sockets) sock.destroy();
    proxy.close();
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

test("fleet selects the pinned observer endpoint and rejects a cross-device offer", async ({page}) => {
  const home = mkdtempSync(join(tmpdir(),"desqlo-routes-"));
  const server = process.env.DESQLO_E2E_SERVER || fileURLToPath(new URL("../../target/debug/desqlo-server",import.meta.url));
  const agent = join(dirname(server),"desqlo-agent");
  const db = ["--db",join(home,"gateway.db")];
  const password = randomBytes(24).toString("hex");
  const port = await freePort();
  const local = "http://127.0.0.1:"+port;
  const base = "http://localhost:"+port;
  const env = {...process.env, HOME:home, DESQLO_VIEWER_ORIGIN:base, DESQLO_HOST_PROFILE:"observer"};
  delete env.DESQLO_DIRECT_URL;
  delete env.DESQLO_DIRECT_ROUTES;
  const children = [];
  const run = (program,args,settings) => {
    const child = spawn(program,args,{env:settings,stdio:"ignore"});
    children.push(child);
    return child;
  };
  async function stop(child) {
    if (child.exitCode !== null || child.signalCode !== null) return;
    const done = once(child,"exit");
    child.kill();
    await done;
  }
  async function start(settings) {
    const gateway = run(server,[...db,"serve","--listen","127.0.0.1:"+port,"--rp-origin",base,"--rp-id","localhost"],settings);
    await expect.poll(()=>fetch(local).then(r=>r.ok).catch(()=>false)).toBe(true);
    return gateway;
  }
  try {
    execFileSync(server,[...db,"init-admin"],{input:password+"\n"});
    const bootstrap = await start(env);
    const devices = [];
    const ports = new Set([port]);
    for (const name of ["Atlas","Nova","Mismatch"]) {
      const token = execFileSync(server,[...db,"add-device","--pair",name]);
      const config = ["--config",join(home,name+".json")];
      execFileSync(agent,[...config,"enroll","--server",local,"--token-stdin"],{input:token,env});
      const fingerprint = execFileSync(agent,[...config,"fingerprint"],{env,encoding:"utf8"}).trim();
      let target;
      do { target = await freePort(); } while (ports.has(target));
      ports.add(target);
      devices.push({name,config,target,fingerprint,url:"ws://127.0.0.1:"+target+"/desqlo/downlink"});
    }
    await stop(bootstrap);
    const routes = devices.map(({fingerprint,url})=>({fingerprint,url}));
    await start({...env,DESQLO_DIRECT_ROUTES:JSON.stringify(routes)});
    for (const d of devices) {
      run(agent,[...d.config,"run","--headless"],{...env,DESQLO_DIRECT_PORT:String(d.target),
        DESQLO_DIRECT_URL:d.name==="Mismatch" ? devices[0].url : d.url});
    }
    const attempts = [];
    page.on("websocket",ws=>{
      if (ws.url().endsWith("/desqlo/downlink")) attempts.push(ws.url());
    });
    const response = await page.goto(base);
    const policy = response.headers()["content-security-policy"];
    for (const d of devices) {
      expect(policy).toContain(d.url);
      expect(await page.content()).not.toContain(d.fingerprint);
    }
    expect((await page.request.get(base+"/api/devices")).status()).toBe(401);
    await page.locator('[name=password]').fill(password);
    await page.getByRole("button",{name:"Sign in",exact:true}).click();
    await expect(page.locator(".device-card.online")).toHaveCount(3);
    for (const d of devices) {
      const card = page.locator(".device-card").filter({hasText:d.name});
      await expect(card.locator(".fp")).toHaveAttribute("title",d.fingerprint);
      await card.getByRole("button",{name:"Connect"}).click();
      await page.getByRole("button",{name:"Fingerprints match — trust"}).click();
      await expect(page.locator(".latency")).toHaveText(d.name==="Mismatch" ? /Relay · \d+ ms/ : /Direct ↓ · \d+ ms/);
      await page.getByRole("button",{name:"Disconnect"}).click();
    }
    expect(attempts).toEqual([devices[0].url,devices[1].url]);
  } finally {
    for (const child of children.reverse()) await stop(child);
    rmSync(home,{recursive:true,force:true});
  }
});
