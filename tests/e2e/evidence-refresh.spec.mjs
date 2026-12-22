import { test, expect } from "@playwright/test";
import { fileURLToPath } from "node:url";

test.use({viewport:{width:320,height:780},hasTouch:true});

test("polling preserves review controls and invalidates a removed evidence task during step-up",async({page})=>{
  // Isolate the real board and incident panel from the dashboard timer. Only
  // synthetic inventory and the delayed authorization callback are supplied.
  await page.route("http://localhost:3099/**",route=>{
    const path=new URL(route.request().url()).pathname;
    if(path==="/") return route.fulfill({contentType:"text/html",
      body:'<link rel="stylesheet" href="/styles.css"><dialog open class="task-dialog recovery"><section class="evidence-review"></section></dialog>'});
    if(!/^\/[a-z-]+\.(js|css)$/.test(path)) return route.abort();
    return route.fulfill({path:fileURLToPath(new URL("../../web"+path,import.meta.url))});
  });
  await page.goto("http://localhost:3099/");
  await page.evaluate(async()=>{
    const {reviewPanel}=await import("/evidence.js");
    const {taskBoard}=await import("/tasks.js");
    const {api}=await import("/api.js");
    const run={passed:3,failed:1,skipped:0,finished_at:1400,revision:"a".repeat(40)};
    const snapshot={device:"A",suite:"cpu",opened:1500,
      reports:[{ref:"R1",device:"A",received_at:1450,report_id:"sample",run}]};
    const packet={reports:[{ref:"R1",host:"H1",build:"B1",passed:3,failed:1,skipped:0}]};
    const analyst={id:"1",role:"analysis",title:"Analyze revision",target:"fixture",status:"running",
      mission:"m",created:1510,updated:1510,revision:1,evidence:{snapshot,packet}};
    const judge={...analyst,id:"2",title:"Check evidence",role:"review",target:"judge",status:"waiting"};
    const tasks=[analyst,judge];
    const stepUp=()=>new Promise(resolve=>{window.approve=resolve;});
    const board=taskBoard(stepUp);
    document.body.append(board.root);
    window.writes=[];
    api.tasks=async()=>({tasks:structuredClone(tasks),delegates:[]});
    api.stopMission=async id=>window.writes.push(id);
    await board.refresh();
    reviewPanel(document.querySelector(".evidence-review"),
      {device:{id:"A"},alert:{failed:"cpu"},opened:1500,cleared:null},board,stepUp,new AbortController().signal);
    window.update=async()=>{
      analyst.result="Processing reports";
      analyst.revision++;
      await board.refresh();
    };
    window.removeJudge=async()=>{
      tasks.pop();
      await board.refresh();
    };
    window.openJudge=()=>board.view(board.inventory().find(t=>t.id==="2"));
  });
  await page.locator(".evidence-sources summary").tap();
  const stop=page.getByRole("button",{name:"Stop AI review"});
  await stop.focus();
  await page.evaluate(()=>window.update());
  await expect(page.locator(".evidence-step").getByText("Processing reports")).toBeVisible();
  await expect(stop).toBeFocused();
  await expect(page.locator(".evidence-sources")).toHaveJSProperty("open",true);
  await page.evaluate(()=>window.openJudge());
  const dialog=page.getByRole("dialog",{name:"Check evidence"});
  page.once("dialog",prompt=>prompt.accept());
  await dialog.getByRole("button",{name:"Stop mission"}).tap();
  await page.waitForFunction(()=>typeof window.approve==="function");
  await page.evaluate(()=>window.removeJudge());
  await expect(dialog).toHaveCount(0);
  await expect(page.getByText("This evidence task is no longer available.")).toBeVisible();
  // Flush the pending save continuation before checking the mutation log.
  expect(await page.evaluate(async()=>{
    window.approve();
    await Promise.resolve();
    return window.writes;
  })).toEqual([]);
});
