// Real dashboard with deterministic, synthetic API responses. Never use live data in docs.
import { test, expect } from "@playwright/test";
import { fileURLToPath } from "node:url";
import path from "node:path";

const root = fileURLToPath(new URL("../../", import.meta.url));

test("command center search, keyboard controls and responsive layout", async ({ page }) => {
  const now = Math.floor(Date.now()/1000);
  const devices = [
    ["Build runner", "builder-01", "Linux", "Integration", 48, 2],
    ["Design studio", "studio.local", "macOS", "interface", 75, 0],
    ["Edge node", "pi-01.local", "Linux", "connectivity", 19, 0],
    ["QA workstation", "qa-02", "Linux", "regression", 105, 0],
    ["Office Mac", "office.local", "macOS", "smoke", 24, 0],
    ["Test bench", "lab-01", "Linux", "protocol", 37, 0],
  ].map(([label,hostname,os,suite,passed,failed],i) => ({
    id:"sample-"+i, label, hostname, os, online:true, last_seen_at:now, access_revision:0,
    ed25519_pk_b64:Buffer.alloc(32,i+1).toString("base64"), capabilities:["agent-inventory:v1",...(i%2?["desktop","shell","files"]:["shell","files"]),
      ...(i===0?["agent-cli:freehand","agent-cli:codex","agent-cli:antigravity"]:i%2?["agent-cli:opencode","agent-cli:claude"]:["agent-cli:copilot"])],
    displays:i%2?[{}]:[], alerts:failed?[{failed:suite}]:[],
    test_runs:[{suite,passed,failed,skipped:0,finished_at:now-i*600}],
  }));
  devices[0].incidents=[
    {alert:{failed:"Integration"},opened:now-120,cleared:null},
    {alert:{failed:"Integration"},opened:now-86400,cleared:now-85800},
  ];
  devices[0].test_runs[0].revision = "ab12cd34ef".repeat(4);
  devices[3].test_runs.push({suite:"Integration",revision:"cf59a810d7".repeat(4),passed:50,failed:0,skipped:0,finished_at:now-100});
  await page.route("http://localhost:3099/**", async route => {
    const url = new URL(route.request().url());
    if (url.pathname === "/api/auth/me") return route.fulfill({json:{username:"admin"}});
    if (url.pathname === "/api/advisor") return route.fulfill({json:route.request().method()==="GET"
      ? {enabled:true,origin:"https://ai.example.org",model:"lab-model",remaining:10,policy:"Read-only analysis",planner_policy:"Recommend a workflow"}
      : route.request().postDataJSON().plan ? {proposal:{workflow:"revise",title:"Recovery plan",context:"Missing evidence",missing:"Restore results",criteria:"Verify a restore",reason:"A critique can identify gaps."},remaining:8}
      : {answer:"Check Integration on host 1 first. Two tests failed. Host 4 passed on another revision, so the host and commit both changed. Compare the failing revision on host 4 before blaming the patch.",remaining:9,tokens:358}});
    if (url.pathname === "/api/recoveries") return route.fulfill({json:[{
      id:"past",outcome:"inconclusive",source:null,rerun:null,device:"sample-0",label:"Build runner",suite:"Integration",opened:now-86400,
      created:now-86000,closed:now-85800,passed_at:now-85801,total:50,failed:2,
      note:"Rebuilt the fixture cache",expected:"a".repeat(40),title:"Investigate flaky integration suite",task:"archived"
    }]});
    if (url.pathname === "/api/tasks") return route.fulfill({json:{delegates:["freehand-lab","checks"],runners:[{name:"checks",busy:false,image:"sha256:"+"a".repeat(64)}],tasks:[]}});
    if (url.pathname === "/api/devices") return route.fulfill({json:devices});
    if (!/^\/(?:[a-z]+\.(?:js|css|svg))?$/.test(url.pathname)) return route.abort();
    return route.fulfill({path:path.join(root,"web",url.pathname === "/" ? "index.html" : url.pathname)});
  });
  await page.addInitScript(rows => {
    for (const d of rows) localStorage.setItem("desqlo.pin."+d.id, d.ed25519_pk_b64);
  }, devices);
  await page.goto("http://localhost:3099/");
  const cards = page.locator(".device-card:visible");
  await expect(cards).toHaveCount(6);
  for (const reducedMotion of ["no-preference","reduce"]) {
    await page.emulateMedia({reducedMotion});
    await page.setViewportSize({width:1920,height:1080});
    const grid = page.locator(".device-grid");
    await expect(grid).toHaveCSS("animation-name",reducedMotion === "reduce" ? "none" : "dashboard-enter");
    expect((await grid.boundingBox()).width).toBeGreaterThan(1800);
    expect((await page.locator(".fleet-stats").boundingBox()).x).toEqual((await grid.boundingBox()).x);
  }
  const compact = page.getByRole("button", {name:"Compact list"});
  await compact.click();
  await page.reload();
  await expect(compact).toHaveAttribute("aria-pressed","true");
  await expect(cards).toHaveCount(6);
  for (const width of [2560, 1920, 1280, 980, 390, 320]) {
    await page.setViewportSize({width,height:800});
    expect(await page.locator(".dashboard").evaluate(el => el.scrollWidth <= el.clientWidth)).toBe(true);
    await expect(cards.first().getByText("✓ Verified")).toBeVisible();
    await expect(cards.first().getByRole("button", {name:"Connect"})).toBeEnabled();
  }
  await page.setViewportSize({width:1280,height:800});
  if (process.env.DESQLO_DOCS_CAPTURE === "1") {
    await page.locator(".device-grid").screenshot({path:path.join(root,"docs/images/compact.png")});
  }
  await page.getByRole("button", {name:"Card view"}).click();
  await expect(compact).toHaveAttribute("aria-pressed","false");
  await expect(page.locator(".fleet-history")).not.toContainText("false");
  await expect(page.locator(".fleet-alerts")).toContainText("2 openings in 30 days");
  await page.locator(".incident-history summary").click();
  await expect(page.locator(".incident-history")).toContainText("Cleared after 10 min");
  await page.locator(".incident-history summary").click();
  await page.getByRole("button",{name:"Review recurrence"}).click();
  const log=page.getByRole("dialog",{name:"Recovery log"});
  await expect(log).toContainText("50 passed");
  await expect(log).toContainText("Legacy pass");
  await expect(log).not.toContainText("A previous action was followed by a passing rerun");
  await log.getByLabel("Search recovery log").fill("no-match");
  await expect(log).toContainText("No matching");
  await log.getByLabel("Search recovery log").clear();
  if(process.env.DESQLO_DOCS_CAPTURE==="1"){
    await page.setViewportSize({width:1180,height:1250});
    await log.screenshot({path:path.join(root,"docs/images/recovery.png")});
    await page.setViewportSize({width:1280,height:800});
  }
  await log.getByRole("button",{name:"Draft verification mission"}).click();
  await expect(page.getByRole("dialog").getByLabel("Instructions")).not.toHaveValue(/fixture cache|previousPassingRevision/);
  await expect(page.getByRole("dialog").getByLabel("Delegate")).toHaveValue("");
  await page.keyboard.press("Escape");
  const search = page.getByRole("searchbox");
  await search.fill("Claude Code");
  await expect(cards).toHaveCount(3);
  await search.fill("agy");
  await expect(cards).toHaveCount(1);
  await search.fill("freehand");
  await expect(cards).toHaveCount(1);
  await expect(cards.first()).toContainText("FreeHand");
  await search.fill("STUDIO.local");
  await expect(cards).toHaveCount(1);
  await page.locator(".fleet-alerts button").first().focus();
  await page.keyboard.press("Enter");
  await expect(cards.first()).toBeFocused();
  await expect(cards).toHaveCount(6);
  await page.getByRole("combobox",{name:"Filter devices"}).selectOption("alerts");
  await expect(cards).toHaveCount(1);
  await page.getByRole("combobox",{name:"Filter devices"}).selectOption("all");
  await search.fill("no-match");
  await page.getByRole("button",{name:"Clear filters"}).click();
  await expect(search).toBeFocused();
  await search.blur();
  await page.mouse.move(1,1);
  for (const [width,height,name] of [[1360,1170,"command-center"],[390,920,"command-center-phone"],[320,780,null]]) {
    await page.setViewportSize({width,height});
    await page.locator(".dashboard").evaluate(el => el.scrollTop = 0);
    expect((await search.boundingBox()).width).toBeGreaterThan(120);
    expect(await page.locator(".dashboard").evaluate(el => el.scrollWidth <= el.clientWidth)).toBe(true);
    if (name && process.env.DESQLO_DOCS_CAPTURE === "1") {
      await page.screenshot({path:path.join(root,"docs/images",name+".png")});
      if (name === "command-center") {
        await page.locator(".incident-history summary").click();
        await page.locator(".fleet").screenshot({path:path.join(root,"docs/images/incidents.png")});
        await page.locator(".incident-history summary").click();
        await page.locator(".fleet-history > summary").click();
        await page.locator(".fleet").screenshot({path:path.join(root,"docs/images/test-history.png")});
        await page.locator(".fleet-history > summary").click();
        await page.getByRole("button", {name:"New task"}).click();
        const dialog = page.getByRole("dialog");
        await dialog.getByLabel("Title").fill("Review integration failures");
        await dialog.getByLabel("Instructions").fill("Compare the latest test run with the last passing build. Identify likely causes and propose regression tests.");
        await dialog.getByLabel("Delegate").selectOption("freehand-lab");
        await page.screenshot({path:path.join(root,"docs/images/new-task.png")});
        await page.keyboard.press("Escape");
      }
    }
  }
  await page.getByRole("button",{name:"Ask Desqlo"}).click();
  const advisor=page.getByRole("dialog",{name:"Ask Desqlo"});
  await advisor.getByRole("button",{name:"Ask once"}).click();
  await expect(advisor).toContainText("Two tests failed");
  if (process.env.DESQLO_DOCS_CAPTURE === "1") {
    await page.setViewportSize({width:1080,height:1024});
    await advisor.screenshot({path:path.join(root,"docs/images/advisor.png")});
    await page.setViewportSize({width:320,height:780});
  }
  await advisor.getByLabel("Plan a mission").check();
  await advisor.getByLabel("Question or goal").fill("Test our recovery plan");
  await advisor.getByRole("button",{name:"Build plan"}).click();
  const review=advisor.getByRole("button",{name:"Review mission"});
  await expect(review).toBeVisible();
  await advisor.getByLabel("Question or goal").fill("Review the backup plan");
  await expect(review).toHaveCount(0);
  await advisor.getByRole("button",{name:"Build plan"}).click();
  await review.click();
  const fallback=page.getByRole("dialog");
  await expect(fallback).toContainText("needs two analysts and a reviewer");
  await expect(fallback.getByLabel("Delegate")).toHaveValue("");
  await expect(fallback.getByLabel("Execution")).toHaveValue("");
  await expect(fallback.getByRole("button",{name:"Launch mission"})).toHaveCount(0);
  await page.keyboard.press("Escape");
  await page.locator(".fleet-history > summary").click();
  await page.getByRole("button",{name:"Investigate",exact:true}).click();
  const draft = page.getByRole("dialog");
  await expect(draft.getByLabel("Delegate")).toHaveValue("");
  await expect(draft.getByLabel("Execution")).toHaveValue("");
  const report = JSON.parse((await draft.getByLabel("Instructions").inputValue()).split("\n")[1]);
  expect(report).toEqual({device:devices[0].id,...devices[0].test_runs[0]});
  await page.keyboard.press("Escape");
  await page.getByText("Challenge the diagnosis").click();
  const lab = page.locator(".experiment");
  await expect(lab).toContainText("Next check · QA workstation");
  expect(await page.locator(".dashboard").evaluate(el=>el.scrollWidth<=el.clientWidth)).toBe(true);
  if (process.env.DESQLO_DOCS_CAPTURE === "1") {
    await page.setViewportSize({width:1080,height:960});
    await lab.screenshot({path:path.join(root,"docs/images/experiment.png")});
  }
  await lab.getByRole("button",{name:"Draft cross-check"}).click();
  await expect(draft.getByLabel("Delegate")).toHaveValue("");
  await expect(draft.getByLabel("Execution")).toHaveValue("");
  const plan = JSON.parse((await draft.getByLabel("Instructions").inputValue()).split("\n")[1]);
  expect(plan.next.device).toBe("sample-3");
  expect(plan.next.passRulesOut).toEqual(["Revision alone","Either factor"]);
  expect(plan.cells.map(c=>c.state)).toEqual(["Fail","Missing","Missing","Pass"]);

  await page.route("**/api/tasks",route=>route.fulfill({json:{
    delegates:[],day:42,usage:[{day:42,role:"analysis",claims:6},{day:40,role:"review",claims:2}],
    risks:{plan:"stalled"},
    models:[{name:"atlas",role:"analysis",state:"Stalled"},{name:"nova",role:"analysis",state:"Recently polled",helpful:7,rated:8}],
    tasks:[
      {id:"plan",title:"Release readiness · Plan",status:"running",role:"analysis",stalled:true,assignee:"atlas",mission:"sample",updated:now-400,result:"",instructions:"Review builds"},
      {id:"brief",title:"Release readiness · Brief",status:"waiting",role:"review",target:"judge",mission:"sample",depends_on:["plan"],updated:now}
    ]
  }}));
  await page.reload();
  await expect(page.locator(".tasks summary")).toContainText("Needs attention (1)");
  await page.locator(".tasks summary").click();
  const panel=page.locator(".supervision");
  await expect(panel).toContainText("1 downstream step at risk");
  await expect(panel).toContainText("Consider nova");
  await panel.getByLabel("Analysis USD").fill("0.12");
  await expect(panel).toContainText("$0.72");
  await panel.getByLabel("Claim period").selectOption("7");
  await panel.getByLabel("Review USD").fill("0.25");
  await expect(panel).toContainText("$1.22");
  await page.setViewportSize({width:360,height:780});
  expect(await panel.evaluate(el=>el.scrollWidth<=el.clientWidth)).toBe(true);
  await page.setViewportSize({width:1080,height:960});
  if(process.env.DESQLO_DOCS_CAPTURE==="1") await page.locator(".tasks").screenshot({path:path.join(root,"docs/images/supervision.png")});
  await panel.locator(".risk-row").click();
  await expect(page.getByRole("dialog")).toContainText("Stop mission");
});

test("first connection explains each next step without changing trust", async ({page})=>{
  await page.setViewportSize({width:320,height:680});
  const device={id:"sample",label:"Lab Mac",ed25519_pk_b64:Buffer.alloc(32,17).toString("base64"),
    capabilities:["desktop"],displays:[{}],alerts:[],test_runs:[],online:false,access_revision:0};
  let inventory=[];
  await page.route("http://localhost:3099/**",route=>{
    const url=new URL(route.request().url());
    if (url.pathname==="/api/auth/me") return route.fulfill({json:{username:"fixture"}});
    if (url.pathname==="/api/tasks") return route.fulfill({json:{delegates:[],runners:[],tasks:[]}});
    if (url.pathname==="/api/devices") return route.fulfill({json:inventory});
    if (!/^\/(?:[a-z]+\.(?:js|css|svg))?$/.test(url.pathname)) return route.abort();
    return route.fulfill({path:path.join(root,"web",url.pathname==="/"?"index.html":url.pathname)});
  });
  const check=async step=>{
    await page.goto("http://localhost:3099/");
    await expect(page.locator(".activation")).toHaveAttribute("data-step",step);
    expect(await page.evaluate(()=>document.documentElement.scrollWidth)).toBeLessThanOrEqual(320);
  };
  await check("setup");
  await page.getByRole("button",{name:"Set up your first computer"}).click();
  await expect(page.getByRole("dialog")).toContainText("Share view only");
  inventory=[device];
  await check("offline");
  device.online=true;
  await check("verify");
  await page.getByRole("button",{name:"Compare fingerprint"}).press("Enter");
  await expect(page.getByRole("dialog")).toContainText("Verify device identity");
  await page.getByRole("button",{name:"Cancel"}).click();
  expect(await page.evaluate(()=>localStorage.getItem("desqlo.pin.sample"))).toBeNull();
  await page.evaluate(key=>localStorage.setItem("desqlo.pin.sample",key),device.ed25519_pk_b64);
  await check("ready");
  device.quarantined=true;
  await check("blocked");
  await page.getByRole("button",{name:"Review devices"}).click();
  await expect(page.locator("#devices-title")).toBeFocused();
});
