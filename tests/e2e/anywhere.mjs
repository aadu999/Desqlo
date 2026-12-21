// Disposable browser profile. Only the generated test certificate is trusted.
// Chromium routes the public hostname to the loopback relay, never the gateway.
import {chromium, expect} from "@playwright/test";
import {readFileSync, writeFileSync, existsSync} from "node:fs";
import {createHash, X509Certificate} from "node:crypto";
const [host, port, cert, fp, work] = process.argv.slice(2);
const leaf = new X509Certificate(readFileSync(cert));
const pin = createHash("sha256").update(leaf.publicKey.export({format:"der",type:"spki"})).digest("base64");
const browser = await chromium.launch({
  channel:process.env.DESQLO_E2E_CHANNEL ?? "chrome",
  args:["--no-proxy-server","--host-resolver-rules=MAP "+host+":443 127.0.0.1:"+port+", EXCLUDE localhost",
        "--ignore-certificate-errors-spki-list="+pin],
});
try {
  const page = await browser.newPage();
  // A browser policy blocks peer connections. Never resolve the test hostname for STUN.
  await page.addInitScript(() => {
    window.RTCPeerConnection = class {
      constructor() {
        window.udpAttempted = true;
        throw new Error("UDP unavailable");
      }
    };
  });
  const sockets = [];
  page.on("websocket", ws => sockets.push(ws.url()));
  await page.goto("https://"+host);
  expect(await page.evaluate(async()=> (await fetch("/api/devices")).status)).toBe(401);
  await page.locator('input[name="password"]').fill(process.env.DESQLO_TEST_PASSWORD);
  await page.getByRole("button",{name:"Sign in",exact:true}).click();
  const card=page.locator("article.device-card.online").filter({hasText:"Anywhere fixture"});
  await card.getByRole("button",{name:"Connect",exact:true}).click();
  const dialog=page.getByRole("dialog");
  await expect(dialog.locator(".fp-big")).toBeVisible();
  expect((await dialog.locator(".fp-big > div").allInnerTexts()).map(s=>s.trim()).join(":")).toBe(fp);
  await dialog.getByRole("button",{name:"Fingerprints match — trust"}).click();
  await expect(page.locator(".e2ee-badge")).toHaveClass(/\bok\b/,{timeout:20000});
  await expect.poll(()=>page.evaluate(()=>window.udpAttempted)).toBe(true);
  await expect(page.locator(".latency")).toHaveText(/Relay · \d+ ms/,{timeout:15000});
  expect(sockets.some(url=>url.startsWith("wss://"+host+"/ws/viewer/"))).toBe(true);
  // The public relay can restart without changing the gateway or the browser origin.
  writeFileSync(work+"/connected", "1");
  await expect.poll(()=>existsSync(work+"/restored"),{timeout:30000}).toBe(true);
  await page.reload();
  await card.getByRole("button",{name:"Connect",exact:true}).click();
  await expect(page.locator(".e2ee-badge")).toHaveClass(/\bok\b/,{timeout:20000});
  await expect(page.getByRole("dialog")).toHaveCount(0);
  console.log("Browser reconnected with the same session and device pin after relay restart");
  console.log("Browser authenticated and verified an encrypted host session through Desqlo relay");
} finally { await browser.close(); }
