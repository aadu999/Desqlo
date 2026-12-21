// Real gateway, timed local grant and disposable agent. No live host data.
import { test, expect } from "@playwright/test";
import { execFileSync, spawn } from "node:child_process";
import { createHmac, randomBytes } from "node:crypto";
import { once } from "node:events";
import { readFileSync, mkdirSync, mkdtempSync, rmSync, writeFileSync } from "node:fs";
import { createServer } from "node:http";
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

test("review parallel MFA tasks across two hosts and two tools on one host",async({page})=>{
  page.setDefaultTimeout(12000);
  page.on("pageerror",error=>console.error(error.message));
  const home=mkdtempSync(join(tmpdir(),"desqlo-allocation-"));
  const server=process.env.DESQLO_E2E_SERVER || fileURLToPath(new URL("../../target/debug/desqlo-server",import.meta.url));
  const agent=join(dirname(server),"desqlo-agent");
  const db=["--db",join(home,"gateway.db")];
  const password=randomBytes(24).toString("hex");
  const port=await freePort(), local="http://127.0.0.1:"+port, base="http://localhost:"+port;
  const children=[], keys=new Map();
  const btn=(name,root=page)=>root.getByRole("button",{name,exact:true});
  const card=name=>page.locator(".device-card.online").filter({hasText:name});
  const enter=async name=>{
    const count=Buffer.alloc(8);
    count.writeBigUInt64BE(BigInt(Math.floor(Date.now()/30000)));
    const digest=createHmac("sha1",keys.get(name)).update(count).digest();
    const otp=String((digest.readUInt32BE(digest[19]&15)&0x7fffffff)%1000000).padStart(6,"0");
    await page.getByLabel("Authenticator code").fill(otp);
    await btn("Verify and connect").click();
  };
  const requests=[];
  const provider=createServer(async(req,res)=>{
    let body="";
    for await(const chunk of req) body+=chunk;
    requests.push({url:req.url,auth:req.headers.authorization,body:JSON.parse(body)});
    res.end(JSON.stringify({choices:[{finish_reason:"stop",message:{
      content:JSON.stringify(["Inspect frontend","Check server","Review docs"])
    }}]}));
  });
  try {
    const origin="http://127.0.0.1:"+await listen(provider);
    const keyFile=join(home,"synthetic-key");
    writeFileSync(keyFile,"test-provider-key",{mode:0o600});
    const env={...process.env,HOME:home,DESQLO_AI_ORIGIN:origin,DESQLO_AI_MODEL:"fixture",DESQLO_AI_KEY_FILE:keyFile};
    execFileSync(server,[...db,"init-admin"],{input:password+"\n",env});
    children.push(spawn(server,[...db,"serve","--listen","127.0.0.1:"+port,"--rp-origin",base,"--rp-id","localhost"],{env,stdio:"ignore"}));
    await expect.poll(()=>fetch(local).then(r=>r.ok).catch(()=>false)).toBe(true);
    for (const name of ["Orchid","Juniper"]) {
      const dir=join(home,name), project=join(dir,"project");
      mkdirSync(project,{recursive:true});
      for(const tool of ["codex","claude"]) writeFileSync(join(dir,tool),
        "#!/bin/sh\necho "+name+"-"+tool+' "$@"\n'+
        (name==="Juniper" && tool==="claude" ? "exit 0\n" : 'while read -r line; do echo "$line"; done\n'),{mode:0o700});
      const token=execFileSync(server,[...db,"add-device","--pair",name],{env});
      const config=["--config",join(dir,"agent.json")];
      execFileSync(agent,[...config,"enroll","--server",local,"--token-stdin"],{input:token,env});
      children.push(spawn(agent,[...config,"run","--headless"],{stdio:"ignore",env:{...env,
        DESQLO_HOST_PROFILE:"paired-mfa",DESQLO_OPERATOR_KEY_FILE:join(dir,"pin"),
        DESQLO_AGENT_BIN_DIR:dir,DESQLO_AGENT_ALLOW:"codex,claude",DESQLO_AGENT_WORKSPACE:project}}));
    }
    await page.goto(base);
    await page.locator("[name=password]").fill(password);
    await btn("Sign in").click();
    for (const name of ["Orchid","Juniper"]) {
      await btn("Connect",card(name)).click();
      await btn("Fingerprints match — trust").click();
      await expect(page.locator(".e2ee-badge")).toContainText("View only");
      await expect(page.locator('[data-tab="allocation"]')).toHaveCount(0);
      await btn("Disconnect").click();
      await btn("Operator key",card(name)).click();
      const record=JSON.parse(await page.getByLabel("Operator key record").inputValue());
      await btn("Done").click();
      const secret=randomBytes(20);
      keys.set(name,secret);
      writeFileSync(join(home,name,"pin"),JSON.stringify({...record,totp:secret.toString("base64")}),{mode:0o600});
    }
    await btn("Task manager").click();
    const primary=page.getByLabel("Primary computer");
    const value=await primary.locator("option").filter({hasText:"Orchid"}).getAttribute("value");
    await primary.selectOption(value);
    await btn("Open task manager").click();
    await enter("Orchid");
    await expect(page.locator('[data-tab="allocation"]')).toHaveAttribute("aria-selected","true");
    await btn("Add computer").click();
    await btn("Connect computer").click();
    await enter("Juniper");
    await expect(page.locator(".allocation-host").filter({hasText:"2 idle"})).toHaveCount(2);
    const profiles=join(home,".local/share/desqlo/providers");
    mkdirSync(profiles,{mode:0o700,recursive:true});
    for(const name of ["Anthropic","OpenAI","Gemini","NVIDIA","Groq"]){
      writeFileSync(join(profiles,name+".model"),name+"-fixture",{mode:0o600});
      writeFileSync(join(profiles,name+".key"),"private-fixture-key",{mode:0o600});
    }
    const config=await (await page.request.get(base+"/api/advisor")).json();
    expect(config.providers).toHaveLength(6);
    expect(JSON.stringify(config)).not.toContain("private-fixture-key");
    await page.getByLabel("Work to split").fill("Prepare a release");
    await btn("Plan locally").click();
    const parts=page.getByLabel("Part instructions");
    await expect(parts).toHaveCount(4);
    await expect(parts.first()).toHaveValue(/Readiness/);
    await expect(page.locator(".allocation-job")).toHaveCount(0);
    expect(requests).toHaveLength(0);
    const assignments=page.getByLabel("Assigned agent");
    await assignments.nth(1).selectOption(await assignments.first().inputValue());
    await expect(btn("Review assignments")).toBeDisabled();
    await btn("Rebalance").click();
    await expect(btn("Review assignments")).toBeEnabled();
    await btn("Suggest with AI").click();
    await expect(page.getByLabel("AI provider").locator("option")).toHaveCount(6);
    expect(requests).toHaveLength(0);
    await btn("Suggest parts").click();
    await expect(page.locator(".allocation [role=status]")).toContainText("AI draft",{timeout:10000});
    await expect(page.getByLabel("Part instructions")).toHaveCount(3);
    expect(requests).toHaveLength(1);
    expect(requests[0].auth).toBe("Bearer test-provider-key");
    expect(requests[0].url).toBe("/v1/chat/completions");
    expect(JSON.parse(requests[0].body.messages[1].content)).toEqual({question:"Prepare a release",evidence:""});
    await expect(page.locator(".allocation-job")).toHaveCount(0);
    await btn("Split and assign").click();
    await btn("Review assignments").click();
    await expect(page.getByRole("dialog")).toContainText("Review parallel tasks",{timeout:1500});
    await btn("Cancel").click();
    await expect(page.locator(".allocation-job")).toHaveCount(0);
    await btn("Review assignments").click();
    await expect(page.getByRole("dialog")).toContainText("Review parallel tasks",{timeout:1500});
    await btn("Run 3 tasks").click();
    for(const [name,part] of [["Orchid-codex","Inspect frontend"],["Juniper-codex","Check server"],["Orchid-claude","Review docs"]]){
      const output=page.locator(".allocation-job").filter({hasText:part}).locator("pre");
      await expect(output).toContainText(name);
      await expect(output).toContainText(part);
    }
    await btn("Open terminal",page.locator(".allocation-job").filter({hasText:"Check server"})).click();
    await expect(page.locator(".allocation-remote .agent-workspace")).toBeVisible();
    const summary=page.locator(".outcome-summary");
    await expect(summary).toContainText("3 active");
    for(const part of ["Check server","Review docs"]) {
      const job=page.locator(".allocation-job").filter({hasText:part});
      await btn("Stop task",job).click();
      await expect(job).toContainText("cancelled");
      await job.getByLabel("Select result").check();
    }
    await page.getByLabel("Filter session activity").selectOption("attention");
    await expect(page.locator(".allocation-job:visible")).toHaveCount(2);
    await btn("Save results").click();
    await page.getByLabel("Operator decision").selectOption({label:"Needs changes"});
    const saving=page.waitForEvent("download");
    await btn("Download JSON").click();
    const evidence=JSON.parse(readFileSync(await (await saving).path(),"utf8"));
    expect(evidence.results).toHaveLength(2);
    expect(evidence.decision).toBe("Needs changes");
    await btn("Review results (2)").click();
    await expect(page.getByLabel("Review agent").locator("option")).toHaveCount(1);
    const review=page.getByLabel("Review instructions");
    await expect(review).toBeFocused();
    await btn("Cancel").click();
    await expect(page.locator(".allocation-job")).toHaveCount(3);
    await btn("Review results (2)").click();
    await expect(review).toHaveValue(/Juniper-codex/);
    await expect(review).toHaveValue(/Orchid-claude/);
    await review.fill("Review the selected findings");
    await btn("Start review task").click();
    await expect(page.getByLabel("Filter session activity")).toHaveValue("all");
    await expect(page.locator(".allocation-job").first()).toBeVisible();
    await expect(page.locator(".allocation-job").first().locator("pre")).toContainText("Juniper-claude");
    expect(requests).toHaveLength(1);
    await expect(summary).toContainText("1 completed");
    await page.locator(".allocation-job").first().getByLabel("Select result").check();
    await btn("Save results").click();
    await expect(page.getByRole("dialog")).toContainText("Juniper-claude");
    rmSync(join(home,"Juniper","pin"));
    await expect(page.getByRole("dialog")).toHaveCount(0);
    await expect(page.locator(".allocation-host")).toHaveCount(1);
    await expect(page.locator(".allocation-job")).toHaveCount(2);
    await btn("Stop task").first().click();
    await expect(page.locator(".allocation-job").filter({hasText:"Inspect frontend"})).toContainText("cancelled");
    rmSync(join(home,"Orchid","pin"));
    await expect(page.locator('[data-tab="allocation"]')).toHaveCount(0);
  }finally{
    provider.close();
    for(const child of children.reverse()) child.kill();
    rmSync(home,{recursive:true,force:true});
  }
});
