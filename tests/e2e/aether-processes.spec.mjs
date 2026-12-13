import {test, expect} from "@playwright/test";

test("Agentic is the default and All processes supports search and pagination", async ({page}) => {
  await page.goto("/");
  await page.evaluate(async () => {
    const {AetherPanel} = await import("/aether.js");
    const panel = new AetherPanel({container:document.body,session:{ready:false}});
    const names = ["codex", "python", ...Array(55).fill("SystemAgent")];
    const rows = names.map((name,i)=>({pid:i+10, parent:i===1?10:1, name,
      cpu:1,rss:1024,elapsed:"00:01",state:"S"}));
    panel.processes = {rows,total:rows.length};
    panel.renderProcesses();
  });
  const scope = page.getByLabel("Process scope");
  const rows = page.locator(".process-card tbody tr");
  await expect(scope).toHaveValue("agentic");
  await expect(rows).toHaveCount(2);
  await scope.selectOption("all");
  await expect(rows).toHaveCount(50);
  await page.getByRole("button",{name:"Next",exact:true}).click();
  await expect(rows).toHaveCount(7);
  await page.getByLabel("Find process or PID").fill("SystemAgent");
  await expect(rows).toHaveCount(50);
  await scope.selectOption("agentic");
  await expect(rows).toHaveCount(0);
  await page.getByLabel("Find process or PID").clear();
  await expect(rows).toHaveCount(2);
});
