import {test,expect} from "@playwright/test";
import {readFileSync} from "node:fs";
import {fileURLToPath} from "node:url";

test.use({viewport:{width:375,height:812},hasTouch:true});

test("mobile incident retains original evidence across stale, offline, matched and recurring reports",async({page})=>{
  const fixture=JSON.parse(readFileSync(new URL("../fixtures/incident.json",import.meta.url)));
  const delta=Math.floor(Date.now()/1000)-fixture.now;
  const evidence=(record,id)=>({report_id:id,received_at:record.received_at+delta,
    run:{...record.run,finished_at:record.run.finished_at+delta}});
  const source=evidence(fixture.baseline,"original");
  const report=name=>evidence(fixture.cases.find(c=>c.name===name).reports[0],name);
  const opened=fixture.opened+delta;
  const incident={opened,alert:{failed:"E"},cleared:null,failure:source};
  const host=(id,label,row)=>({id,label,online:true,alerts:[],incidents:[],test_runs:[row.run],reports:[row],
    ed25519_pk_b64:Buffer.alloc(32,label.charCodeAt(3)).toString("base64"),capabilities:[],displays:[],last_seen_at:opened});
  const a=host("pi-a","Pi A",source),b=host("pi-b","Pi B",evidence(fixture.comparison,"comparison"));
  a.incidents.push(incident);
  a.alerts.push(incident.alert);
  const cases=[],writes=[],other=[];
  await page.route("http://localhost:3099/**",async route=>{
    const req=route.request(),path=new URL(req.url()).pathname;
    const reply=json=>route.fulfill({json});
    if (path==="/api/auth/me") return reply({username:"fixture"});
    if (path==="/api/devices") return reply([a,b]);
    if (path==="/api/tasks" && req.method()==="GET") return reply({tasks:[],delegates:[],runners:[]});
    if (path==="/api/recoveries") {
      if(req.method()==="GET") return reply(cases);
      const body=req.postDataJSON();
      writes.push(body);
      if(body.action==="record") cases.push({...body,id:"case",created:fixture.created+delta,closed:null,
        label:a.label,source,failed:1,total:10,outcome:"inconclusive",reason:"Waiting for rerun"});
      if(body.action==="check"){
        if(a.reports[0]?.report_id!=="matched") return route.fulfill({status:409,json:{error:"Report predates action"}});
        Object.assign(cases[0],{outcome:"matched",reason:"Matching summary",rerun:report("matched"),
          passed_at:report("matched").run.finished_at,closed:fixture.now+delta});
      }
      return reply({id:"case"});
    }
    if(!/^\/(?:[a-z]+\.(?:js|css|svg))?$/.test(path)){other.push(path);return route.abort();}
    return route.fulfill({path:fileURLToPath(new URL("../../web"+(path==="/" ? "/index.html":path),import.meta.url))});
  });
  await page.goto("http://localhost:3099/");
  await page.getByRole("button",{name:"Track recovery"}).tap();
  const dialog=page.getByRole("dialog",{name:"Recovery log"});
  const outcome=dialog.locator('[data-current="true"] .incident-outcome');
  await expect(dialog).toContainText("Run E on Pi B");
  await expect(dialog).toContainText("fixture are unknown");
  await expect(dialog).toContainText(fixture.expected);
  await expect(dialog).toContainText("Opening report received");
  expect(await dialog.evaluate(d=>d.scrollWidth<=d.clientWidth)).toBe(true);
  const explanation=dialog.locator(".bench-comparison summary");
  const table=dialog.getByRole("table",{name:"Bench results by revision"});
  await expect(explanation).toHaveText("Why this check?");
  await explanation.tap();
  await expect(table.locator("td")).toHaveText(["Fail","Missing","Next","Pass"]);
  await expect(dialog).toContainText("If it passes");
  await expect(dialog).toContainText("If it fails");
  await expect(dialog).toContainText(fixture.comparison.run.revision);
  await page.setViewportSize({width:320,height:690});
  expect(await dialog.evaluate(d=>d.scrollWidth<=d.clientWidth)).toBe(true);
  await explanation.press("Enter");
  await expect(table).toHaveCount(0);
  await explanation.press("Space");
  await expect(table).toBeVisible();
  await explanation.tap();
  expect(writes).toEqual([]);
  await page.setViewportSize({width:375,height:812});
  await dialog.getByLabel("Corrective action").fill("Reseat fixture");
  await dialog.getByRole("button",{name:"Record action"}).tap();
  await expect(outcome).toHaveText("Inconclusive");
  expect(writes[0]).toMatchObject({device:a.id,opened,suite:"E",expected:fixture.expected,baseline:source.run});
  function replace(row){a.reports=row?[row]:[];a.test_runs=row?[row.run]:[];}
  replace(report("stale"));
  a.alerts=[];
  incident.cleared=opened+90;
  await page.reload();
  await expect(outcome).toHaveText("Inconclusive");
  const verify=dialog.getByRole("button",{name:"Check latest run"});
  await verify.tap();
  await expect(dialog).toContainText("Report predates action");
  await expect(dialog.locator(".success")).toHaveCount(0);
  replace(null);
  a.online=false;
  await page.evaluate(()=>window.dispatchEvent(new Event("online")));
  await expect(dialog).toContainText("Host offline");
  await expect(dialog).toContainText("Report unavailable");
  await expect(explanation).toHaveCount(0);
  await expect(dialog).toContainText(fixture.expected);
  a.online=true;
  replace(report("matched"));
  await dialog.getByRole("button",{name:"Refresh evidence"}).tap();
  await expect(dialog).not.toContainText("Host offline");
  await verify.tap();
  await expect(outcome).toHaveText("Matched passing report");
  await page.reload();
  await expect(outcome).toHaveText("Matched passing report");
  await dialog.evaluate(d=>d.addEventListener("cancel",()=>{
    window.resumeAtCancel=Boolean(history.state?.desqloIncident);
  },{once:true}));
  await page.keyboard.press("Escape");
  expect(await page.evaluate(()=>window.resumeAtCancel)).toBe(false);
  await expect(dialog).toHaveCount(0);
  a.incidents.unshift({...incident,opened:opened+120,cleared:null});
  a.alerts=[incident.alert];
  replace(source);
  await page.reload();
  await page.getByRole("button",{name:"Review recurrence"}).press("Enter");
  await expect(dialog).toContainText("Other incident");
  await expect(outcome).toHaveCount(0);
  await expect(dialog.locator(".success")).toHaveCount(0);
  expect(await dialog.evaluate(d=>{
    d.querySelector(".recovery-header .btn-ghost").click();
    return history.state?.desqloIncident ?? null;
  })).toBeNull();
  expect(writes.map(w=>w.action)).toEqual(["record","check","check"]);
  expect(other).toEqual([]);
});
