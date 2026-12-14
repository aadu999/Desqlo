// End-to-end test of the real Desqlo stack (server + headless agent) in a real browser.
// Launched by tests/e2e/run.sh, which provides the DESQLO_E2E_* environment.

import { createHash, randomBytes } from "node:crypto";
import fs from "node:fs";
import path from "node:path";
import { expect, test } from "@playwright/test";

const BASE_URL = process.env.DESQLO_E2E_URL || "http://localhost:8091";
const ORIGIN = new URL(BASE_URL).origin;
const PASSWORD = process.env.DESQLO_E2E_PASSWORD;
const FINGERPRINT = process.env.DESQLO_E2E_FINGERPRINT;
const LABEL = process.env.DESQLO_E2E_DEVICE_LABEL || "e2e";
const FILES_DIR = path.normalize(process.env.DESQLO_E2E_FILES_DIR);

const sha256 = (buf) => createHash("sha256").update(buf).digest("hex");

/**
 * Console errors we expect and tolerate. Each entry: [predicate, justification].
 * Chrome logs every non-2xx subresource as a console error; these are deliberate 401s.
 */
const EXPECTED_CONSOLE_ERRORS = [
  [
    (m) => m.phase === "unauthenticated" && /status of 401/.test(m.text) && /\/api\/auth\/me$/.test(m.url),
    "boot() probes /api/auth/me before login; a 401 there is how the SPA decides to show the login form",
  ],
  [
    (m) => m.phase === "wrong-password" && /status of 401/.test(m.text) && /\/api\/auth\/login\/password$/.test(m.url),
    "the test deliberately submits a wrong password once; the server answers 401",
  ],
];

test.describe.configure({ mode: "serial" });

test("Desqlo full stack: login, E2EE connect, shell, files, pinning, takeover", async ({ browser }) => {
  for (const [name, value] of Object.entries({ PASSWORD, FINGERPRINT, FILES_DIR })) {
    expect(value, `DESQLO_E2E_${name} must be set (run via tests/e2e/run.sh)`).toBeTruthy();
  }
  expect(FINGERPRINT).toMatch(/^([0-9a-f]{2}:){31}[0-9a-f]{2}$/);

  const context = await browser.newContext({ baseURL: BASE_URL, acceptDownloads: true });

  // ---- global observers -------------------------------------------------------------------
  let phase = "unauthenticated";
  const requests = [];
  const sockets = [];
  const consoleErrors = [];
  const pageErrors = [];
  context.on("request", (req) => requests.push(req.url()));
  const observe = (page, tag) => {
    page.on("websocket", (ws) => sockets.push({ tag, url: ws.url(), phase }));
    page.on("console", (msg) => {
      if (msg.type() === "error") consoleErrors.push({ tag, phase, text: msg.text(), url: msg.location()?.url || "" });
    });
    page.on("pageerror", (err) => pageErrors.push({ tag, phase, message: String(err?.stack || err) }));
  };
  const socketsOf = (tag) => sockets.filter((s) => s.tag === tag && s.url.includes("/ws/viewer/"));

  const page = await context.newPage();
  observe(page, "page1");

  const deviceCard = (p) => p.locator("article.device-card", { has: p.locator("h3.card-title", { hasText: new RegExp(`^${LABEL}$`) }) });
  const e2eeBadge = (p) => p.locator(".e2ee-badge");
  const expectEncrypted = async (p) => {
    await expect(e2eeBadge(p)).toHaveClass(/\bok\b/, { timeout: 20_000 });
    await expect(e2eeBadge(p)).toContainText("End-to-end encrypted");
  };
  const termScreen = (p) => p.locator(".shell-panel .term-screen");
  const termText = (p) => termScreen(p).innerText();
  const countIn = (text, needle) => text.split(needle).length - 1;
  const typeInShell = async (p, text) => {
    await p.locator(".shell-panel .term-input").focus();
    await p.keyboard.type(text);
  };

  let device;
  const fetchDevice = async () => {
    const res = await context.request.get("/api/devices");
    expect(res.status()).toBe(200);
    const list = await res.json();
    return list.find((d) => d.label === LABEL);
  };
  const pinKey = () => `desqlo.pin.${device.id}`;
  const readPin = (p) => p.evaluate((k) => localStorage.getItem(k), pinKey());

  // ---- (2) auth ---------------------------------------------------------------------------
  await test.step("unauthenticated API access is rejected", async () => {
    const res = await context.request.get("/api/devices");
    expect(res.status()).toBe(401);
    const me = await context.request.get("/api/auth/me");
    expect(me.status()).toBe(401);
  });

  await test.step("login form rejects a wrong password, accepts the right one", async () => {
    await page.goto("/");
    const password = page.locator('input[name="password"]');
    await expect(password).toBeVisible();
    await expect(page.locator('input[name="username"]')).toHaveValue("admin");

    // A wrong password is a deliberate 401 (whitelisted below via phase).
    phase = "wrong-password";
    await password.fill("definitely-not-the-password");
    await page.getByRole("button", { name: "Sign in", exact: true }).click();
    await expect(page.locator(".form-error")).toHaveText("Invalid username or password.");

    phase = "login";
    await password.fill(PASSWORD);
    await page.getByRole("button", { name: "Sign in", exact: true }).click();
    await expect(page.getByRole("heading", { name: "Devices" })).toBeVisible();
    phase = "authenticated";
    expect((await context.request.get("/api/devices")).status()).toBe(200);
  });

  // ---- (3) device card --------------------------------------------------------------------
  await test.step("device card is online and shows the enrolled fingerprint", async () => {
    const card = deviceCard(page);
    await expect(card).toHaveClass(/\bonline\b/, { timeout: 30_000 });
    await expect(card.locator(".status-dot")).toHaveClass(/\bon\b/);
    device = await fetchDevice();
    expect(device?.online).toBe(true);
    await expect(card.locator(".agent-inventory")).toContainText("FreeHand");
    await expect(page.locator(".fleet-alerts")).toContainText("smoke failed", { timeout: 15000 });
    const snapshot = await fetchDevice();
    expect(snapshot.test_runs[0]).toMatchObject({ suite: "smoke", passed: 1, failed: 1, skipped: 1 });
    expect(JSON.stringify(snapshot)).not.toContain("private-marker");
    await page.locator(".fleet-history > summary").click();
    await expect(page.locator(".fleet-history")).toContainText("1 passed · 1 failed · 1 skipped");
    // The fingerprint is computed client-side (WebCrypto SHA-256) from the device public key.
    await expect(card.locator(".fp")).toHaveAttribute("title", FINGERPRINT);
    await expect(card.locator(".fp")).toContainText(FINGERPRINT.split(":").slice(0, 6).join(":"));
    await expect(card.locator(".card-badges .badge", { hasText: "Shell" })).toHaveClass(/badge-on/);
    await expect(card.locator(".card-badges .badge", { hasText: "Files" })).toHaveClass(/badge-on/);
    await expect(card.locator(".card-badges .badge", { hasText: "Desktop" })).toHaveClass(/badge-off/);
    expect(device.capabilities).not.toContain("desktop");
    await expect(card.locator(".badge", { hasText: "Unverified" })).toBeVisible();
    expect(await readPin(page)).toBeNull();
  });

  await test.step("protocol.js maps browser keys to UnifiedKey", async () => {
    const mapped = await page.evaluate(async () => {
      const { keyEventToUnifiedKey: k } = await import("/protocol.js");
      return {
        enter: k({ key: "Enter", code: "Enter" }),
        numpadEnter: k({ key: "Enter", code: "NumpadEnter" }),
        up: k({ key: "ArrowUp", code: "ArrowUp" }),
        ctrlRight: k({ key: "Control", code: "ControlRight" }),
        f5: k({ key: "F5", code: "F5" }),
        a: k({ key: "a", code: "KeyA" }),
      };
    });
    expect(mapped).toEqual({ enter: "Return", numpadEnter: "NumpadEnter", up: "UpArrow", ctrlRight: "RControl", f5: "F5", a: { Char: "a" } });
  });

  // ---- (4) first connect + pinning ---------------------------------------------------------
  await test.step("first connect shows the fingerprint modal; cancelling does not connect", async () => {
    await deviceCard(page).getByRole("button", { name: "Connect" }).click();
    const dialog = page.getByRole("dialog");
    await expect(dialog.getByRole("heading", { name: "Verify device identity" })).toBeVisible();
    await dialog.getByRole("button", { name: "Cancel" }).click();
    await expect(dialog).toHaveCount(0);
    expect(await readPin(page)).toBeNull();
    expect(socketsOf("page1")).toHaveLength(0);
  });

  await test.step("accepting the fingerprint pins the key and establishes E2EE", async () => {
    await deviceCard(page).getByRole("button", { name: "Connect" }).click();
    const dialog = page.getByRole("dialog");
    const shown = (await dialog.locator(".fp-big > div").allInnerTexts()).map((s) => s.trim()).join(":");
    expect(shown).toBe(FINGERPRINT);
    await dialog.getByRole("button", { name: "Fingerprints match — trust" }).click();
    await expectEncrypted(page);
    await expect(e2eeBadge(page)).toContainText(FINGERPRINT.split(":").slice(0, 6).join(":"));
    expect(await readPin(page)).toBe(device.ed25519_pk_b64);
    expect(socketsOf("page1")).toHaveLength(1);
  });

  await test.step("headless agent: no Desktop tab, Shell is the default tab", async () => {
    await expect(page.locator('.tabs [data-tab="shell"]')).toBeVisible();
    await expect(page.locator('.tabs [data-tab="files"]')).toBeVisible();
    await expect(page.locator('.tabs [data-tab="desktop"]')).toHaveCount(0);
    await expect(page.locator(".desktop-panel")).toHaveCount(0);
    await expect(page.locator('.tabs [data-tab="shell"]')).toHaveAttribute("aria-selected", "true");
  });

  // ---- (5) shell ---------------------------------------------------------------------------
  await test.step("shell: command output is rendered", async () => {
    await expect(page.locator(".shell-panel .toolbar > span.muted")).toHaveText(/^\d+×\d+$/);
    await expect.poll(() => termText(page), { timeout: 20_000 }).toMatch(/\$\s*$/m);
    await typeInShell(page, "echo DESQLO_$((40+2))_OK");
    await page.keyboard.press("Enter");
    await expect.poll(() => termText(page)).toContain("DESQLO_42_OK");
  });

  await test.step("shell: Ctrl+C interrupts, arrow keys edit and recall history", async () => {
    await typeInShell(page, "clear");
    await page.keyboard.press("Enter");
    await expect.poll(() => termText(page)).not.toContain("DESQLO_42_OK");

    // Ctrl+C must interrupt the foreground job, otherwise the next echo would not run for 60 s.
    await typeInShell(page, "sleep 60");
    await page.keyboard.press("Enter");
    await page.waitForTimeout(300);
    await page.keyboard.press("Control+c");
    await typeInShell(page, "echo AFTER_$((1+1))_CTRLC");
    await page.keyboard.press("Enter");
    await expect.poll(() => termText(page), { timeout: 10_000 }).toContain("AFTER_2_CTRLC");
    await expect.poll(() => termText(page)).toContain("^C");

    // ArrowLeft moves the cursor inside the line: "LEFT_X" + Left + "Y" -> "LEFT_YX".
    await typeInShell(page, "echo LEFT_X");
    await page.keyboard.press("ArrowLeft");
    await page.keyboard.type("Y");
    await page.keyboard.press("ArrowRight");
    await page.keyboard.type("Z");
    await page.keyboard.press("Enter");
    await expect.poll(() => termText(page)).toMatch(/^LEFT_YXZ\s*$/m);

    // ArrowUp recalls the previous command; running it again prints the output a second time.
    await typeInShell(page, "echo UP_$((2+3))_X");
    await page.keyboard.press("Enter");
    await expect.poll(async () => countIn(await termText(page), "UP_5_X")).toBe(1);
    await page.keyboard.press("ArrowUp");
    await page.keyboard.press("ArrowDown");
    await page.keyboard.press("ArrowUp");
    await page.keyboard.press("Enter");
    await expect.poll(async () => countIn(await termText(page), "UP_5_X")).toBe(2);
    await expectEncrypted(page);
  });

  // ---- (6) files ---------------------------------------------------------------------------
  await test.step("files: opens in the agent's home directory, navigates to the test dir", async () => {
    await page.locator('.tabs [data-tab="files"]').click();
    const pathInput = page.locator(".files-panel .path-input");
    await expect(pathInput).toHaveValue(path.join(path.dirname(FILES_DIR), "home"));
    await pathInput.fill(FILES_DIR);
    await pathInput.press("Enter");
    await expect(pathInput).toHaveValue(FILES_DIR);
    await expect(page.locator(".files-panel .empty")).toBeVisible();
    await expect(page.locator(".files-panel .breadcrumbs .crumb").last()).toHaveText(path.basename(FILES_DIR));
  });

  const fileRow = (name) => page.locator(".files-panel .file-table tbody tr", { has: page.locator(`button.file-name[title="${name}"]`) });
  const upload = randomBytes(600 * 1024 + 123); // 3 chunks of <= 256 KiB
  const uploadName = "upload-e2e.bin";

  await test.step("files: multi-chunk upload lands byte-for-byte on disk", async () => {
    await page.locator(".files-panel input[type=file]").setInputFiles({ name: uploadName, mimeType: "application/octet-stream", buffer: upload });
    await expect(fileRow(uploadName)).toBeVisible({ timeout: 30_000 });
    await expect(fileRow(uploadName).locator(".col-size")).toHaveText("600 KB");
    const onDisk = path.join(FILES_DIR, uploadName);
    await expect.poll(() => (fs.existsSync(onDisk) ? fs.statSync(onDisk).size : -1)).toBe(upload.length);
    expect(sha256(fs.readFileSync(onDisk))).toBe(sha256(upload));
    await expect(page.locator(".files-panel .transfer.done").first()).toContainText("uploaded");
  });

  await test.step("files: chunk-boundary and empty files, multi-file upload", async () => {
    const exact = randomBytes(2 * 262144); // exactly two full chunks
    const files = [
      { name: "exact-2-chunks.bin", mimeType: "application/octet-stream", buffer: exact },
      { name: "empty.txt", mimeType: "text/plain", buffer: Buffer.alloc(0) },
    ];
    await page.locator(".files-panel input[type=file]").setInputFiles(files);
    await expect(fileRow("exact-2-chunks.bin").locator(".col-size")).toHaveText("512 KB", { timeout: 30_000 });
    await expect(fileRow("empty.txt").locator(".col-size")).toHaveText("0 B");
    expect(sha256(fs.readFileSync(path.join(FILES_DIR, "exact-2-chunks.bin")))).toBe(sha256(exact));
    expect(fs.statSync(path.join(FILES_DIR, "empty.txt")).size).toBe(0);

    for (const { name, buffer } of files) {
      const downloadPromise = page.waitForEvent("download");
      await fileRow(name).getByRole("button", { name: "Download" }).click();
      const got = fs.readFileSync(await (await downloadPromise).path());
      expect(sha256(got), `download of ${name}`).toBe(sha256(buffer));
      fs.unlinkSync(path.join(FILES_DIR, name));
    }
    await page.locator('.files-panel button[title="Refresh"]').click();
    await expect(fileRow("empty.txt")).toHaveCount(0);
  });

  await test.step("files: download returns identical bytes", async () => {
    const downloadPromise = page.waitForEvent("download");
    await fileRow(uploadName).getByRole("button", { name: "Download" }).click();
    const download = await downloadPromise;
    expect(download.suggestedFilename()).toBe(uploadName);
    const downloaded = fs.readFileSync(await download.path());
    expect(downloaded.length).toBe(upload.length);
    expect(sha256(downloaded)).toBe(sha256(upload));
  });

  await test.step("files: mkdir, rename, delete", async () => {
    const dialog = page.getByRole("dialog");

    await page.locator('.files-panel button[title="New folder"]').click();
    await dialog.locator("input").fill("e2e-folder");
    await dialog.getByRole("button", { name: "Create" }).click();
    await expect(fileRow("e2e-folder")).toHaveClass(/is-dir/);
    expect(fs.statSync(path.join(FILES_DIR, "e2e-folder")).isDirectory()).toBe(true);

    await fileRow(uploadName).getByRole("button", { name: "Rename" }).click();
    await expect(dialog.locator("input")).toHaveValue(uploadName);
    await dialog.locator("input").fill("renamed-e2e.bin");
    await dialog.getByRole("button", { name: "Rename" }).click();
    await expect(fileRow("renamed-e2e.bin")).toBeVisible();
    await expect(fileRow(uploadName)).toHaveCount(0);
    expect(fs.existsSync(path.join(FILES_DIR, uploadName))).toBe(false);
    expect(sha256(fs.readFileSync(path.join(FILES_DIR, "renamed-e2e.bin")))).toBe(sha256(upload));

    await fileRow("renamed-e2e.bin").getByRole("button", { name: "Delete" }).click();
    await dialog.getByRole("button", { name: "Delete" }).click();
    await expect(fileRow("renamed-e2e.bin")).toHaveCount(0);
    expect(fs.existsSync(path.join(FILES_DIR, "renamed-e2e.bin"))).toBe(false);

    fs.writeFileSync(path.join(FILES_DIR, "e2e-folder", "inner.txt"), "x");
    await fileRow("e2e-folder").getByRole("button", { name: "Delete" }).click();
    await dialog.getByRole("button", { name: "Delete" }).click();
    await expect(fileRow("e2e-folder")).toHaveCount(0);
    expect(fs.existsSync(path.join(FILES_DIR, "e2e-folder"))).toBe(false);
    await expect(page.locator(".files-panel .empty")).toBeVisible();

    await expect(page.locator(".toast-error")).toHaveCount(0);
  });

  // ---- (7) pin mismatch --------------------------------------------------------------------
  const fakeKey = randomBytes(32).toString("base64");

  await test.step("pin mismatch: hard-block banner, connect disabled, no session", async () => {
    await page.getByRole("button", { name: "← Devices" }).click();
    await expect(page.getByRole("heading", { name: "Devices" })).toBeVisible();
    await page.evaluate(([k, v]) => localStorage.setItem(k, v), [pinKey(), fakeKey]);
    phase = "pin-mismatch";
    const before = socketsOf("page1").length;
    await page.reload();
    const banner = page.locator(".banner-danger");
    await expect(banner).toContainText(`Identity key changed for “${LABEL}” — connection blocked`);
    const card = deviceCard(page);
    await expect(card.locator(".badge", { hasText: "Key changed" })).toBeVisible();
    const blocked = card.getByRole("button", { name: "Blocked" });
    await expect(blocked).toBeDisabled();
    await blocked.click({ force: true }); // disabled: must be a no-op
    await page.waitForTimeout(1500);
    await expect(page.getByRole("dialog")).toHaveCount(0);
    await expect(page.locator(".e2ee-badge")).toHaveCount(0);
    expect(socketsOf("page1").length).toBe(before);
    expect(await readPin(page)).toBe(fakeKey);
  });

  await test.step("pin mismatch: 'Reset pinned key' clears the pin after confirmation", async () => {
    const dialog = page.getByRole("dialog");
    await page.locator(".banner-danger").getByRole("button", { name: "Reset pinned key" }).click();
    await expect(dialog.getByRole("heading", { name: "Reset pinned key?" })).toBeVisible();
    await dialog.getByRole("button", { name: "Cancel" }).click();
    expect(await readPin(page)).toBe(fakeKey);

    await page.locator(".banner-danger").getByRole("button", { name: "Reset pinned key" }).click();
    await dialog.getByRole("button", { name: "Reset pin" }).click();
    await expect(page.locator(".banner-danger")).toHaveCount(0);
    expect(await readPin(page)).toBeNull();
    await expect(deviceCard(page).locator(".badge", { hasText: "Unverified" })).toBeVisible();
    await expect(deviceCard(page).getByRole("button", { name: "Connect" })).toBeEnabled();
  });

  await test.step("MITM: server reports a key the agent cannot sign for → handshake hard-fails", async () => {
    // Simulate a lying server: /api/devices returns an attacker key, which the user pins on first
    // connect. The real agent signs the handshake with its real key, so verification must fail.
    await page.route("**/api/devices", async (route) => {
      const res = await route.fetch();
      const list = (await res.json()).map((d) => (d.id === device.id ? { ...d, ed25519_pk_b64: fakeKey } : d));
      await route.fulfill({ response: res, json: list });
    });
    phase = "mitm";
    await page.reload();
    await deviceCard(page).getByRole("button", { name: "Connect" }).click();
    const dialog = page.getByRole("dialog");
    await expect(dialog.getByRole("heading", { name: "Verify device identity" })).toBeVisible();
    const shown = (await dialog.locator(".fp-big > div").allInnerTexts()).map((s) => s.trim()).join(":");
    expect(shown).not.toBe(FINGERPRINT); // a careful user would stop here
    const before = socketsOf("page1").length;
    await dialog.getByRole("button", { name: "Fingerprints match — trust" }).click();
    const banner = page.locator(".ws-banner");
    await expect(banner).toHaveClass(/banner-danger/);
    await expect(banner).toContainText("could not be verified; refusing to continue");
    await expect(e2eeBadge(page)).toHaveText("Not connected");
    await page.waitForTimeout(4000); // longer than the first reconnect backoff
    expect(socketsOf("page1").length).toBe(before + 1);
    await expect(e2eeBadge(page)).toHaveText("Not connected");
    await expect(page.locator(".tabs [data-tab=shell]")).toBeVisible();
    await page.unroute("**/api/devices");
  });

  await test.step("re-verify the real key and reconnect", async () => {
    await page.locator(".ws-banner").getByRole("button", { name: "Back to devices" }).click();
    await page.evaluate((k) => localStorage.removeItem(k), pinKey());
    phase = "authenticated";
    await page.reload();
    await deviceCard(page).getByRole("button", { name: "Connect" }).click();
    const dialog = page.getByRole("dialog");
    const shown = (await dialog.locator(".fp-big > div").allInnerTexts()).map((s) => s.trim()).join(":");
    expect(shown).toBe(FINGERPRINT);
    await dialog.getByRole("button", { name: "Fingerprints match — trust" }).click();
    await expectEncrypted(page);
    expect(await readPin(page)).toBe(device.ed25519_pk_b64);
  });

  // ---- (8) takeover ------------------------------------------------------------------------
  await test.step("takeover: a second tab takes the session; the first stops and stays stopped", async () => {
    const page2 = await context.newPage();
    observe(page2, "page2");
    await page2.goto("/");
    await expect(deviceCard(page2).locator(".badge", { hasText: "Verified" })).toBeVisible({ timeout: 20_000 });
    const page1Sockets = socketsOf("page1").length;
    await deviceCard(page2).getByRole("button", { name: "Connect" }).click();
    await expect(page2.getByRole("dialog")).toHaveCount(0); // already pinned: no prompt
    await expectEncrypted(page2);

    const banner = page.locator(".ws-banner");
    await expect(banner).toContainText("Session taken over by another tab or browser. This view has stopped.");
    await expect(banner.getByRole("button", { name: "Reconnect here" })).toBeVisible();
    await expect(e2eeBadge(page)).toHaveText("Not connected");
    await page.waitForTimeout(5000); // well past the first reconnect backoffs
    expect(socketsOf("page1").length).toBe(page1Sockets);
    await expect(e2eeBadge(page)).toHaveText("Not connected");
    await expectEncrypted(page2);

    await expect.poll(() => termText(page2), { timeout: 20_000 }).toMatch(/\$\s*$/m);
    await typeInShell(page2, "echo TAKEOVER_$((6*7))_OK");
    await page2.keyboard.press("Enter");
    await expect.poll(() => termText(page2)).toContain("TAKEOVER_42_OK");

    // Verify Aether supervision tab queries live semantic revision & sends HUMAN_TAKEOVER
    await page2.locator('.tabs [data-tab="aether"]').click();
    const aetherPanel = page2.locator(".aether-panel");
    await expect(aetherPanel).toBeVisible();
    await expect(aetherPanel).toContainText(/rev #\d+/);
    await expect(aetherPanel).toContainText(/(accessibility|degraded|host_native)/);
    await expect(aetherPanel).toContainText("Lease: human_only");
    await aetherPanel.getByRole("button", { name: /Take Over Control/i }).click();
    await expect(page2.locator(".toast-host")).toContainText("Human takeover sent");

    await page2.getByRole("button", { name: "Disconnect" }).click();
    await expect(page2.getByRole("heading", { name: "Devices" })).toBeVisible();
    await page2.close(); // Stop polling before the later cross-tab logout.
  });

  // ---- (10) fullscreen monitor-switcher HUD -------------------------------------------------
  // The headless agent has no desktop, so mount the real DesktopPanel with a recording session.
  await test.step("desktop HUD: fullscreen monitor pills switch displays without leaking input", async () => {
    const page3 = await context.newPage();
    observe(page3, "page3");
    await page3.goto("/");
    await page3.evaluate(async () => {
      const { DesktopPanel } = await import("/desktop.js");
      const { Channel, Kind } = await import("/protocol.js");
      document.body.replaceChildren();
      const host = document.createElement("div");
      host.style.cssText = "display:flex;flex-direction:column;width:900px;height:600px";
      document.body.append(host);
      const sent = [];
      const session = { ready: true, send: (channel, kind, meta) => sent.push({ channel, kind, meta: typeof meta === "string" ? JSON.parse(meta) : meta }) };
      const panel = new DesktopPanel({ container: host, session, toast: () => {} });
      panel.show();
      const displays = [
        { index: 0, name: "DP-6", width: 1920, height: 1080, is_primary: false },
        { index: 1, name: "DP-5", width: 1920, height: 1080, is_primary: true },
      ];
      panel.handlePacket({ kind: Kind.DISPLAY_LIST, meta: { displays, active: 0 }, payload: new Uint8Array(), metaJson: "" });
      window.__hud = { panel, sent, Channel, Kind };
    });

    const hud = page3.locator(".desktop-hud");
    const pills = hud.locator(".hud-pill");
    await expect(hud).toBeHidden(); // never shown outside fullscreen
    await page3.getByRole("button", { name: "⛶ Fullscreen" }).click();
    await expect.poll(() => page3.evaluate(() => document.fullscreenElement?.className ?? "")).toContain("desktop-stage");
    await expect(hud).toBeVisible();
    await expect(pills).toHaveText(["M1", "M2★"]);
    await expect(pills.nth(0)).toHaveAttribute("aria-pressed", "true");
    await expect(pills.nth(1)).toHaveAttribute("title", "Monitor 2 ★ primary · 1920×1080");

    // Auto-hide after inactivity; reveal again near the top edge.
    await page3.mouse.move(450, 500);
    await expect(page3.locator(".desktop-stage")).not.toHaveClass(/hud-visible/, { timeout: 5000 });
    await page3.mouse.move(450, 10);
    await expect(page3.locator(".desktop-stage")).toHaveClass(/hud-visible/);

    // Clicking a pill selects the display and forwards no pointer/key input to the remote.
    await pills.nth(1).hover();
    const before = await page3.evaluate(() => window.__hud.sent.length);
    await pills.nth(1).click();
    const sentDuringClick = await page3.evaluate((n) => window.__hud.sent.slice(n), before);
    const { Channel, Kind } = await page3.evaluate(() => ({ Channel: window.__hud.Channel, Kind: window.__hud.Kind }));
    expect(sentDuringClick.filter((m) => m.channel === Channel.Input), "no input leaked from HUD click").toEqual([]);
    expect(sentDuringClick).toContainEqual({ channel: Channel.Screen, kind: Kind.SELECT_DISPLAY, meta: { display_idx: 1 } });
    await expect(pills.nth(1)).toHaveAttribute("aria-pressed", "true");
    await expect(pills.nth(0)).toHaveAttribute("aria-pressed", "false");
    expect(await page3.evaluate(() => document.activeElement?.classList.contains("desktop-canvas"))).toBe(true);

    // Prev/next cycle in display-list order; the toolbar select stays in sync.
    await hud.getByRole("button", { name: "Next monitor" }).click();
    await expect(pills.nth(0)).toHaveAttribute("aria-pressed", "true");
    await expect(page3.locator(".toolbar select")).toHaveValue("0");

    // DISPLAY_LIST from the agent resyncs pills; >4 monitors switch to a compact select.
    await page3.evaluate(() => {
      const { panel, Kind } = window.__hud;
      const displays = Array.from({ length: 5 }, (_, i) => ({ index: i, name: `M${i}`, width: 1280, height: 720, is_primary: i === 2 }));
      panel.handlePacket({ kind: Kind.DISPLAY_LIST, meta: { displays, active: 3 }, payload: new Uint8Array(), metaJson: "" });
    });
    await page3.mouse.move(450, 10);
    await expect(pills).toHaveCount(0);
    await expect(hud.locator("select.hud-select")).toBeVisible();
    await expect(hud.locator("select.hud-select")).toHaveValue("3");

    // Exit button leaves fullscreen and the HUD disappears.
    await hud.getByRole("button", { name: "Exit fullscreen" }).click();
    await expect.poll(() => page3.evaluate(() => document.fullscreenElement === null)).toBe(true);
    await expect(hud).toBeHidden();
    await page3.evaluate(() => window.__hud.panel.destroy());
    await page3.close();
  });

  await test.step("mobile/iPhone UI: CSS fullscreen fallback & shortcut dock at 390x844", async () => {
    const mobile = await context.newPage();
    await mobile.setViewportSize({ width: 390, height: 844 });
    await mobile.goto("/");
    await mobile.evaluate(async () => {
      const { DesktopPanel } = await import("/desktop.js");
      const { Channel, Kind } = await import("/protocol.js");
      // Simulate iOS Safari where requestFullscreen on a <div> rejects / is unsupported.
      Element.prototype.requestFullscreen = () => Promise.reject(new Error("iOS unsupported"));
      document.body.replaceChildren();
      const host = document.createElement("div");
      host.style.cssText = "display:flex;flex-direction:column;width:390px;height:780px";
      document.body.append(host);
      const sent = [];
      const session = { ready: true, send: (channel, kind, meta) => sent.push({ channel, kind, meta: typeof meta === "string" ? JSON.parse(meta) : meta }) };
      const panel = new DesktopPanel({ container: host, session, toast: () => {} });
      panel.show();
      panel.handlePacket({
        kind: Kind.DISPLAY_LIST,
        meta: { displays: [{ index: 0, name: "M1", width: 1920, height: 1080, is_primary: true }], active: 0 },
        payload: new Uint8Array(),
        metaJson: "",
      });
      window.__mob = { panel, sent, Channel, Kind };
    });

    const dock = mobile.locator(".desktop-dock");
    await expect(dock).toBeVisible();
    await dock.getByRole("button", { name: "Ctrl+C" }).click();
    const sent = await mobile.evaluate(() => window.__mob.sent);
    const keyEvents = sent.filter((m) => m.meta?.key !== undefined).map((m) => m.meta);
    expect(keyEvents).toEqual([
      { key: "Control", down: true },
      { key: { Char: "c" }, down: true },
      { key: { Char: "c" }, down: false },
      { key: "Control", down: false },
    ]);

    // Fullscreen button uses CSS viewport fallback smoothly on iOS Safari.
    await mobile.getByRole("button", { name: "⛶ Fullscreen" }).click();
    await expect(mobile.locator(".desktop-stage")).toHaveClass(/fullscreen/);
    await expect(mobile.locator("body")).toHaveClass(/mobile-fullscreen/);
    await dock.getByRole("button", { name: "✕ Exit" }).click();
    await expect(mobile.locator(".desktop-stage")).not.toHaveClass(/fullscreen/);
    await expect(mobile.locator("body")).not.toHaveClass(/mobile-fullscreen/);

    await mobile.evaluate(() => window.__mob.panel.destroy());
    await mobile.close();
  });

  await test.step("quarantine evicts a live viewer and restoration permits fresh admission", async () => {
    const dashboard = await context.newPage();
    const viewer = await context.newPage();
    observe(dashboard, "quarantine-dashboard");
    observe(viewer, "quarantine-viewer");
    await dashboard.goto("/");
    await viewer.goto("/");
    await deviceCard(viewer).getByRole("button", { name: "Connect" }).click();
    await expectEncrypted(viewer);
    const change = async (name) => {
      await deviceCard(dashboard).getByRole("button", { name, exact: true }).click();
      await dashboard.getByRole("dialog").getByRole("button", { name, exact: true }).click();
    };
    await change("Quarantine");
    await expect(deviceCard(dashboard).getByRole("button", { name: "Quarantined" })).toBeDisabled();
    await expect(viewer.locator(".workspace")).toHaveCount(0);
    await expect(deviceCard(viewer).getByRole("button", { name: "Quarantined" })).toBeDisabled();
    await change("Restore access");
    await expect(deviceCard(dashboard).getByRole("button", { name: "Connect" })).toBeEnabled({ timeout: 45000 });
    await viewer.close();
    await dashboard.close();
  });

  await test.step("logout in another tab clears the live viewer", async () => {
    const viewer = await context.newPage();
    observe(viewer, "revocation");
    await viewer.goto("/");
    await deviceCard(viewer).getByRole("button", { name: "Connect" }).click();
    await expectEncrypted(viewer);
    const status = await page.evaluate(async () => (await fetch("/api/auth/logout", { method: "POST" })).status);
    expect(status).toBe(200);
    await expect(viewer.locator(".form-error")).toHaveText("Your session ended. Please sign in again.");
    await expect(viewer.locator(".workspace")).toHaveCount(0);
    await viewer.close();
  });

  // ---- (1) + (9) global invariants ---------------------------------------------------------
  await test.step("zero requests to any other origin", async () => {
    const external = requests.filter((u) => {
      if (u.startsWith("data:")) return false; // inline data URLs never leave the browser
      try {
        return new URL(u).origin !== ORIGIN; // blob:http://localhost:8091/… has the page origin
      } catch {
        return true;
      }
    });
    expect(external, "requests to foreign origins").toEqual([]);
    expect(requests.length).toBeGreaterThan(5);
    const foreignSockets = sockets.filter((s) => new URL(s.url).host !== new URL(ORIGIN).host);
    expect(foreignSockets, "websockets to foreign hosts").toEqual([]);
    expect(sockets.length).toBeGreaterThan(0);
  });

  await test.step("no unexpected console errors or page errors", async () => {
    const isExpected = (m) => EXPECTED_CONSOLE_ERRORS.some(([pred]) => pred(m));
    console.log(`observed: ${requests.length} requests, ${sockets.length} websockets, ${consoleErrors.length} console errors`, consoleErrors);
    // Sanity check that the console observer is live: the boot-time 401 must have been seen.
    expect(consoleErrors.some((m) => EXPECTED_CONSOLE_ERRORS[0][0](m)), "console observer saw the boot 401").toBe(true);
    expect(consoleErrors.filter((m) => !isExpected(m)), "unexpected console errors").toEqual([]);
    expect(pageErrors, "uncaught page errors").toEqual([]);
  });

  await context.close();
});
