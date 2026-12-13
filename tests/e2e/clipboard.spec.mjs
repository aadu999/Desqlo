import { test, expect } from "@playwright/test";

// No host connection or system clipboard access. Exercise the served browser code.
test("desktop paste sends reviewed text only to the current operator session", async ({page}) => {
  await page.goto("/");
  await page.evaluate(async () => {
    const {DesktopPanel} = await import("/desktop.js");
    const {Channel, Kind} = await import("/protocol.js");
    const sent = [], notices = [];
    const panel = new DesktopPanel({
      container: document.body,
      session: {ready: true, observer: false, send(channel, kind, meta) {
        if (channel === Channel.Input && kind === Kind.CLIPBOARD_SET) sent.push(meta.text);
      }},
      toast: message => notices.push(message),
    });
    panel.visible = true;
    window.fixture = {panel, sent, notices};
  });
  const paste = page.getByRole("button", {name: "📋 Paste text"});
  const send = page.getByRole("button", {name: "Send text"});
  const field = page.getByRole("dialog").locator("textarea");
  const sent = () => page.evaluate(() => window.fixture.sent);
  await paste.click();
  const text = "  café 🧪\nsecond line  ";
  await field.fill(text);
  await send.click();
  expect(await sent()).toEqual([text]);
  await expect(page.locator("canvas.desktop-canvas")).toBeFocused();

  await page.evaluate(() => {
    const clipboardData = new DataTransfer();
    clipboardData.setData("text/plain", "sample");
    window.fixture.panel.canvas.dispatchEvent(new ClipboardEvent("paste", {clipboardData}));
  });
  await expect(field).toHaveValue("sample");
  await page.getByRole("button", {name: "Cancel", exact:true}).click();

  await paste.click();
  await field.fill("é".repeat(32769));
  await send.click();
  await paste.click();
  await field.fill("stale");
  await page.evaluate(() => window.fixture.panel.onSessionLost());
  await send.click();
  await page.evaluate(() => { window.fixture.panel.session.observer = true; });
  await paste.click();
  await expect(field).toHaveCount(0);
  expect(await sent()).toEqual([text]);
  expect(await page.evaluate(() => window.fixture.notices.length)).toBe(3);
});
