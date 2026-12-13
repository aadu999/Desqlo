// Manual live check of the Desktop tab against a running GUI agent.
// Usage: DESQLO_URL=http://localhost:8090 DESQLO_PASSWORD=... DESQLO_FP=aa:bb:... \
//        node tests/e2e/live_desktop_check.mjs
import { chromium } from "@playwright/test";

const URL = process.env.DESQLO_URL ?? "http://localhost:8090";
const PASSWORD = process.env.DESQLO_PASSWORD;
const FP = process.env.DESQLO_FP;
const OUT = process.env.DESQLO_SHOT; // Desktop screenshots require an explicit destination.
if (!PASSWORD || !FP) throw new Error("Set DESQLO_PASSWORD and the locally verified DESQLO_FP");
if (!/^(?:[a-f0-9]{2}:){31}[a-f0-9]{2}$/i.test(FP)) throw new Error("Invalid device fingerprint");

const browser = await chromium.launch({ channel: process.env.DESQLO_E2E_CHANNEL ?? "chrome" });
try {
  await checkDesktop();
} finally {
  await browser.close();
}

async function checkDesktop() {
  const page = await browser.newPage({ viewport: { width: 1400, height: 900 } });
  const external = [];
  page.on("request", (r) => {
    if (!r.url().startsWith(URL) && !r.url().startsWith("blob:") && !r.url().startsWith("data:")) external.push(r.url());
  });
  page.on("pageerror", (e) => console.error("pageerror:", e.message));

  await page.goto(URL);
  await page.locator('input[name="password"]').fill(PASSWORD);
  await page.getByRole("button", { name: "Sign in", exact: true }).click();
  const card = page.locator("article.device-card.online").filter({
    has: page.locator(`.fp[title="${FP.toLowerCase()}" i]`),
  });
  await card.waitFor();
  await card.getByRole("button", { name: "Connect" }).click();
  const dialog = page.getByRole("dialog");
  await dialog.locator(".fp-big").waitFor();
  const shown = (await dialog.locator(".fp-big > div").allInnerTexts()).map((s) => s.trim()).join(":");
  if (shown.toLowerCase() !== FP.toLowerCase()) throw new Error("Device fingerprint mismatch");
  await dialog.getByRole("button", { name: "Fingerprints match — trust" }).click();
  await page.locator(".e2ee-badge.ok").waitFor();

  const desktopTab = page.locator('.tabs [data-tab="desktop"]');
  await desktopTab.waitFor({ timeout: 10000 });
  await desktopTab.click();
  const canvas = page.locator(".desktop-panel canvas");
  await canvas.waitFor();

  // Wait until the canvas has non-blank pixels.
  const start = Date.now();
  let stats;
  while (Date.now() - start < 20000) {
    stats = await canvas.evaluate((c) => {
      const ctx = c.getContext("2d");
      if (!c.width || !c.height) return { w: 0, h: 0, nonBlack: 0 };
      const d = ctx.getImageData(0, 0, c.width, c.height).data;
      let nonBlack = 0;
      for (let i = 0; i < d.length; i += 4 * 97) if (d[i] + d[i + 1] + d[i + 2] > 30) nonBlack++;
      return { w: c.width, h: c.height, nonBlack };
    });
    if (stats.nonBlack > 50) break;
    await page.waitForTimeout(500);
  }
  console.log("canvas", JSON.stringify(stats));
  const monitors = await page.locator(".desktop-panel select option, .desktop-panel .monitor-btn").allInnerTexts();
  console.log("monitors", JSON.stringify(monitors));
  const status = await page.locator(".desktop-panel").innerText();
  console.log("panel text:", status.replace(/\s+/g, " ").slice(0, 200));
  if (OUT) await page.screenshot({ path: OUT });
  console.log("external requests", external.length);
  if (!stats || stats.nonBlack <= 50) throw new Error("No desktop image received");
  await page.getByRole("button", { name: "Disconnect", exact: true }).click();
}
