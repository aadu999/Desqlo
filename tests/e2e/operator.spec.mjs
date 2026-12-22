// Real gateway, timed local grant and disposable agent. No live host data.
import { test, expect } from "@playwright/test";
import { execFileSync, spawn } from "node:child_process";
import { createHmac, randomBytes } from "node:crypto";
import { once } from "node:events";
import { mkdirSync, mkdtempSync, readFileSync, rmSync, writeFileSync, existsSync } from "node:fs";
import { createServer } from "node:net";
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

test("pinned browser runs concurrent coding sessions and loses access on revocation", async ({page}) => {
  const home = mkdtempSync(join(tmpdir(),"desqlo-pin-"));
  const server = process.env.DESQLO_E2E_SERVER || fileURLToPath(new URL("../../target/debug/desqlo-server",import.meta.url));
  const agent = join(dirname(server),"desqlo-agent");
  const db = ["--db",join(home,"gateway.db")];
  const password = randomBytes(24).toString("hex");
  const port = await freePort();
  const base = "http://localhost:"+port;
  const local = "http://127.0.0.1:"+port;
  const pin = join(home, "pin.json");
  let gateway, host;
  try {
    // Stand-in interactive CLIs with no credentials, network or model calls.
    const project = join(home,"project");
    const extra = join(home,"extra");
    mkdirSync(project);
    mkdirSync(extra);
    for (const name of ["codex","opencode","agy","claude","gemini"]) {
      writeFileSync(join(name === "agy" ? extra : home,name), [
        "#!/bin/sh", 'test -z "$DESQLO_OPERATOR_KEY_FILE" || exit 2', "echo "+name+"-started [$*]",
        ...(name==="claude" ? [
          'echo run >> "$HOME/launches"',
          'while test ! -f "$HOME/detached"; do sleep 0.1; done',
          'echo offline-progress', 'touch "$HOME/progress"',
          'read -r line || exit 7', ': > "$HOME/input-read"', 'echo "final-result $line"', ': > "$HOME/result-emitted"', 'exit 0',
        ] : []),
        'while IFS= read -r line; do echo "' + name + '-reply $line"; done',
      ].join("\n"),{mode:0o700});
    }
    const env = {...process.env, HOME:home, DESQLO_DISCOVER_AGENTS:"encrypted", DESQLO_AGENT_BIN_DIR:home, DESQLO_AGENT_WORKSPACE:project, DESQLO_AGENT_BIN_DIRS:extra, DESQLO_AGENT_ALLOW:"codex,claude,antigravity,opencode", DESQLO_HOST_PROFILE:"trusted-operator",
      DESQLO_OPERATOR_KEY_FILE:pin, DESQLO_OPERATOR_UNTIL:String(Math.floor(Date.now()/1000)+300)};
    execFileSync(server,[...db,"init-admin"],{input:password+"\n"});
    const token = execFileSync(server,[...db,"add-device","--pair","Lab"]);
    gateway = spawn(server,[...db,"serve","--listen","127.0.0.1:"+port,"--rp-origin",base,"--rp-id","localhost"],{env,stdio:"ignore"});
    await expect.poll(()=>fetch(local).then(r=>r.ok).catch(()=>false)).toBe(true);
    const config = ["--config",join(home,"agent.json")];
    const enrollment = execFileSync(agent,[...config,"enroll","--server",local,"--token-stdin"],{input:token,env,encoding:"utf8"});
    writeFileSync(join(project,"pyproject.toml"),"");
    writeFileSync(join(home,"uv"), [
      "#!/bin/sh", 'test "$5" = ruff || exit 1', 'touch "$HOME/ruff"', 'chmod 700 "$HOME/ruff"',
    ].join("\n"),{mode:0o700});
    env.PATH = home + ":/usr/bin:/bin";
    env.DESQLO_TOOL_SETUP = process.env.DESQLO_E2E_SETUP || fileURLToPath(new URL("../../native/server-panel/target/debug/desqlo-desktop", import.meta.url));
    env.DESQLO_TOOL_ALLOW = "ruff,prettier";
    writeFileSync(join(home,"npm"), [
      "#!/bin/sh", 'touch "$HOME/started"', 'sleep 12', 'touch "$HOME/finished"',
    ].join("\n"),{mode:0o700});
    host = spawn(agent,[...config,"run","--headless"],{env,stdio:"ignore"});
    await page.goto(base);
    await page.locator('[name=password]').fill(password);
    await page.getByRole("button",{name:"Sign in",exact:true}).click();
    const card = page.locator(".device-card.online");
    await expect(card).toBeVisible();
    await expect(card.locator(".agent-inventory")).toHaveCount(0);
    expect(enrollment).toContain(await card.locator(".fp").getAttribute("title"));
    await card.getByRole("button",{name:"Connect"}).click();
    await page.getByRole("button",{name:"Fingerprints match — trust"}).click();
    const badge = page.locator(".e2ee-badge");
    const disconnect = page.getByRole("button",{name:"Disconnect",exact:true});
    const reconnect = () => card.getByRole("button",{name:"Connect"}).click();
    await expect(badge).toContainText("View only");
    await page.locator('[data-tab="aether"]').click();
    await expect(page.getByLabel("Coding tools")).toContainText("Claude Code · Detected");
    await expect(page.getByRole("button",{name:"Start task",exact:true})).toBeDisabled();
    await expect(page.locator('[data-tab="agents"]')).toHaveCount(0);
    await disconnect.click();
    await card.getByRole("button",{name:"Operator key"}).click();
    const record = JSON.parse(await page.getByLabel("Operator key record").inputValue());
    await page.getByRole("button",{name:"Done",exact:true}).click();
    for (const field of ["device","operator"]) {
      writeFileSync(pin, JSON.stringify({...record,[field]:randomBytes(32).toString("base64")}),{mode:0o600});
      await reconnect();
      await expect(badge).toContainText("View only");
      await expect(page.locator('[data-tab="shell"]')).toHaveCount(0);
      await disconnect.click();
    }
    writeFileSync(pin,JSON.stringify(record));
    const launchPage = await page.context().newPage();
    await launchPage.goto(base);
    await launchPage.getByRole("button",{name:"+ New task",exact:true}).click();
    await launchPage.getByLabel("Title",{exact:true}).fill("Review test");
    await launchPage.getByLabel("Instructions",{exact:true}).fill("Inspect the fixture");
    await launchPage.getByRole("button",{name:"Review on computer"}).click();
    await expect(launchPage.getByRole("dialog").locator("textarea")).toHaveValue("Review test\n\nInspect the fixture");
    await launchPage.getByLabel("Review agent").selectOption("claude");
    await launchPage.getByRole("button",{name:"Start Claude Code task"}).click();
    await expect(launchPage.locator(".agent-workspace .term-screen:visible")).toContainText("claude-started");
    await expect(launchPage.locator(".agent-workspace .term-screen:visible")).toContainText("Inspect the fixture");
    await launchPage.close();
    writeFileSync(join(home,"detached"),"");
    await expect.poll(()=>existsSync(join(home,"progress"))).toBe(true);
    await reconnect();
    await page.locator('[data-tab="aether"]').click();
    await expect(page.getByLabel("Claude Code output")).toContainText("offline-progress");
    await page.locator('[data-tab="agents"]').click();
    await page.getByLabel("Message claude").fill("reviewed");
    await page.getByRole("button",{name:"Send",exact:true}).click();
    await page.locator('[data-tab="aether"]').click();
    await expect(page.getByLabel("Claude Code output")).toContainText("final-result reviewed");
    await expect(page.getByLabel("Task output",{exact:true}).locator("option:checked")).toContainText("completed");
    await disconnect.click();
    await card.getByRole("button",{name:"Configure",exact:true}).click();
    await expect(badge).toContainText("Operator until");
    await expect(page.locator('[data-tab="shell"]')).toBeVisible();
    const environment = page.locator('[data-tab="environment"]');
    await expect(environment).toHaveAttribute("aria-selected","true");
    const setup = page.locator(".environment");
    await expect(setup.getByRole("status")).toContainText("Scan 1 complete");
    const aether = page.locator('[data-tab="aether"]');
    const activity = page.getByRole("log",{name:"Host activity"});
    await setup.getByRole("button",{name:"Rescan"}).click();
    await expect(setup.getByRole("status")).toContainText("Scan 2 complete");
    await aether.click();
    await expect(page.getByLabel("Claude Code output")).toContainText("final-result reviewed");
    expect(readFileSync(join(home,"launches"),"utf8")).toBe("run\n");
    await expect(activity).toContainText("Scan 2 complete");
    await expect(activity).toContainText("Checking installed tools");
    const inventory = page.getByLabel("Coding tools");
    await expect(inventory).toContainText("Antigravity · Authorized");
    await expect(inventory).toContainText("Claude Code · Authorized");
    await expect(inventory).toContainText("OpenCode · Authorized");
    await expect(inventory).toContainText("Gemini · Detected");
    const picker = page.getByLabel("Task agent");
    await expect(picker.locator("option")).toHaveCount(4);
    writeFileSync(join(home,"aider"),"#!/bin/sh\nexit 1",{mode:0o700});
    await inventory.getByRole("button",{name:"Refresh agents"}).click();
    await expect(inventory).toContainText("Aider · Detected");
    await page.getByRole("button",{name:"Start task",exact:true}).click();
    await page.getByRole("dialog").locator("textarea").fill("--version");
    await page.getByRole("button",{name:"Start Codex task"}).click();
    await expect(page.locator(".agent-workspace .term-screen:visible")).toContainText("codex-started [-- --version]");
    await aether.click();
    await expect(page.getByLabel("Codex output")).toContainText("codex-started [-- --version]");
    await page.getByRole("button",{name:"Open agents",exact:true}).click();
    await page.getByRole("button",{name:"Stop task",exact:true}).click();
    await page.getByRole("button",{name:"Close session",exact:true}).click();
    await environment.click();
    await expect(setup.getByRole("checkbox",{name:"Microsoft FreeHand"})).toBeDisabled();
    await setup.getByLabel("Setup profile").selectOption("Recommended");
    await expect(setup.getByRole("checkbox",{name:"Ruff"})).toBeChecked();
    if (process.env.DESQLO_ENV_CAPTURE === "1") {
      await setup.screenshot({path:fileURLToPath(new URL("../../docs/images/web-environment.png",import.meta.url))});
    }
    await setup.getByRole("button",{name:"Review plan"}).click();
    await expect(setup.locator("pre")).toContainText(/tool.*install/);
    await setup.getByRole("button",{name:"Cancel"}).click();
    await expect(setup.getByLabel("Setup profile")).toBeEnabled();
    expect(existsSync(join(home,"ruff"))).toBe(false);
    await setup.getByRole("checkbox",{name:"Ruff"}).check();
    await setup.getByRole("button",{name:"Review plan"}).click();
    await setup.getByRole("button",{name:"Apply changes"}).click();
    await expect(setup.getByRole("status")).toContainText("Plan finished");
    await aether.click();
    await expect(activity).toContainText("ruff · tool 1/1 · step 1/1 · Detected");
    await expect(activity).toContainText("Plan cancelled");
    await expect(activity).toContainText("Codex · terminal output received");
    await expect(page.getByLabel("Codex output")).toContainText("codex-started [-- --version]");
    await expect(page.getByLabel("Codex output")).not.toContainText("Inspect the fixture");
    await picker.selectOption("antigravity");
    await page.getByRole("button",{name:"Review handoff"}).click();
    await expect(page.getByRole("dialog").locator("textarea")).toHaveValue(/codex-started/);
    await page.getByRole("dialog").locator("textarea").fill("Verify independently");
    await page.getByRole("button",{name:"Start Antigravity task"}).click();
    await expect(page.locator(".agent-workspace .term-screen:visible")).toContainText("agy-started [--prompt-interactive=Verify independently]");
    await aether.click();
    await expect(page.getByLabel("Antigravity output")).toContainText("Verify independently");
    const tasks = page.getByLabel("Task output",{exact:true});
    await tasks.selectOption(await tasks.locator("option").filter({hasText:"Codex"}).getAttribute("value"));
    await expect(page.getByLabel("Codex output")).not.toContainText("Verify independently");
    await page.getByRole("button",{name:"Open agents",exact:true}).click();
    await page.getByRole("button",{name:"Stop task",exact:true}).click();
    await page.getByRole("button",{name:"Close session",exact:true}).click();
    await page.getByLabel("Coding agent").selectOption("codex");
    await environment.click();
    expect(existsSync(join(home,"ruff"))).toBe(true);
    await expect(setup.getByRole("checkbox",{name:"Ruff"})).toBeDisabled();
    const agents = page.locator('[data-tab="agents"]');
    await agents.click();
    const work = page.locator(".agent-workspace");
    const output = work.locator(".term-screen:visible");
    await expect(work.locator(".term-screen")).toHaveCount(0);
    await work.getByRole("button",{name:"Start new"}).click();
    await expect(output).toContainText("codex-started []");
    await work.getByLabel("Message codex").fill("hello");
    await work.getByRole("button",{name:"Send",exact:true}).click();
    await expect(output).toContainText("codex-reply hello");
    await work.getByLabel("Coding agent").selectOption("opencode");
    await work.getByRole("button",{name:"Resume latest"}).click();
    await expect(output).toContainText("opencode-started [--continue]");
    await work.getByRole("button",{name:"codex",exact:true}).click();
    await expect(output).toContainText("codex-reply hello");
    await expect(output).not.toContainText("opencode");
    if (process.env.DESQLO_DOCS_CAPTURE === "1") {
      await page.setViewportSize({width:960,height:540});
      await work.screenshot({path:fileURLToPath(new URL("../../docs/images/agent-workspace.png",import.meta.url))});
    }
    await page.setViewportSize({width:390,height:760});
    await expect(work.getByLabel("Message codex")).toBeVisible();
    await work.getByRole("button",{name:"Close session"}).click();
    await expect(output).toContainText("opencode-started");
    await environment.click();
    await setup.getByRole("checkbox",{name:"Prettier"}).check();
    await setup.getByRole("button",{name:"Review plan"}).click();
    await setup.getByRole("button",{name:"Apply changes"}).click();
    await expect.poll(()=>existsSync(join(home,"started"))).toBe(true);
    await expect(setup.getByRole("status")).toContainText("prettier · tool 1/1 · step 1/1 · Running");
    await aether.click();
    await expect(activity).toContainText("prettier · tool 1/1 · step 1/1 · Running");
    rmSync(pin);
    await expect(badge).toContainText("View only");
    await expect(page.locator('[data-tab="shell"]')).toHaveCount(0);

    await expect(page.locator(".codex-output")).toHaveText("");
    await expect(page.locator(".codex-output")).toBeHidden();
    await expect(agents).toHaveCount(0);
    await expect(environment).toHaveCount(0);
    await page.waitForTimeout(12500);
    expect(existsSync(join(home,"finished"))).toBe(false);

    // The same gateway login and device pin cannot substitute for the private key.
    await disconnect.click();
    writeFileSync(pin,JSON.stringify(record),{mode:0o600});
    await page.evaluate(() => new Promise((resolve, reject) => {
      const request = indexedDB.deleteDatabase("desqlo-operator");
      request.onsuccess = () => resolve();
      request.onerror = () => reject(request.error);
    }));
    await reconnect();
    await expect(badge).toContainText("View only");
    await expect(page.locator('[data-tab="shell"]')).toHaveCount(0);
  } catch (error) {
    // Distinguish fixture input, process exit and lost output without dumping host logs or credentials.
    console.error("Operator fixture at failure", {
      taskState: await page.getByLabel("Task output",{exact:true}).locator("option:checked")
        .textContent({timeout:1000}).catch(()=>"unavailable"),
      inputRead: existsSync(join(home,"input-read")),
      resultEmitted: existsSync(join(home,"result-emitted")),
      hostExit: host?.exitCode, hostSignal: host?.signalCode,
      gatewayExit: gateway?.exitCode, gatewaySignal: gateway?.signalCode,
    });
    throw error;
  } finally {
    host?.kill();
    gateway?.kill();
    rmSync(home,{recursive:true,force:true});
  }
});

test("browser key and authenticator are both required and revocable", async ({playwright}, testInfo) => {
  await verifyTaskRecovery(playwright, testInfo, {inFlight:false});
});

test("Aether restores in-flight progress and streams the final result after browser exit", async ({playwright}, testInfo) => {
  await verifyTaskRecovery(playwright, testInfo, {inFlight:true});
});

async function verifyTaskRecovery(playwright, testInfo, {inFlight}) {
  const home = mkdtempSync(join(tmpdir(),"desqlo-pin-"));
  const server = process.env.DESQLO_E2E_SERVER || fileURLToPath(new URL("../../target/debug/desqlo-server",import.meta.url));
  const agent = join(dirname(server),"desqlo-agent");
  const db = ["--db",join(home,"gateway.db")];
  const password = randomBytes(24).toString("hex");
  const port = await freePort();
  const base = "http://localhost:"+port;
  const local = "http://127.0.0.1:"+port;
  const pin = join(home, "pin.json");
  let gateway, host, browser, page, card, badge, disconnect;
  const openProfile = async () => {
    const {channel,launchOptions} = testInfo.project.use;
    browser = await playwright.chromium.launchPersistentContext(join(home,"profile"), {
      channel, ...launchOptions, headless:true,
    });
    page = browser.pages()[0] || await browser.newPage();
    await page.goto(base);
    const passwordField = page.locator('[name=password]');
    card = page.locator(".device-card.online");
    await expect(passwordField.or(card)).toBeVisible();
    if (await passwordField.isVisible()) {
      await passwordField.fill(password);
      await page.getByRole("button",{name:"Sign in",exact:true}).click();
    }
    await expect(card).toBeVisible();
    badge = page.locator(".e2ee-badge");
    disconnect = page.getByRole("button",{name:"Disconnect",exact:true});
  };
  try {
    const env = {...process.env, HOME:home, DESQLO_HOST_PROFILE:"paired-mfa", DESQLO_OPERATOR_KEY_FILE:pin};
    const project = join(home,"workspace");
    mkdirSync(project);
    writeFileSync(join(home,"codex"),[
      "#!/bin/sh", 'echo begin', 'echo launch >> "$HOME/count"',
      'while test ! -f "$HOME/closed"; do sleep .1; done',
      ...(inFlight ? [
        'echo progress-while-disconnected', 'touch "$HOME/progress"',
        'while test ! -f "$HOME/resumed"; do sleep .1; done',
        'echo finished-after-reconnect',
      ] : ['echo finished-with-browser-closed']),
      'touch "$HOME/finished"',
    ].join("\n"),{mode:0o700});
    Object.assign(env, {DESQLO_AGENT_WORKSPACE:project, DESQLO_AGENT_BIN_DIR:home,
      DESQLO_AGENT_ALLOW:"codex", DESQLO_TOOL_SETUP:process.env.DESQLO_E2E_SETUP || fileURLToPath(new URL("../../native/server-panel/target/debug/desqlo-desktop", import.meta.url))});
    delete env.DESQLO_OPERATOR_UNTIL;
    execFileSync(server,[...db,"init-admin"],{input:password+"\n"});
    const token = execFileSync(server,[...db,"add-device","--pair","Lab"]);
    gateway = spawn(server,[...db,"serve","--listen","127.0.0.1:"+port,"--rp-origin",base,"--rp-id","localhost"],{env,stdio:"ignore"});
    await expect.poll(()=>fetch(local).then(r=>r.ok).catch(()=>false)).toBe(true);
    const config = ["--config",join(home,"agent.json")];
    const enrollment = execFileSync(agent,[...config,"enroll","--server",local,"--token-stdin"],{input:token,env,encoding:"utf8"});
    host = spawn(agent,[...config,"run","--headless"],{env,stdio:"ignore"});
    await openProfile();
    await expect(card.locator(".agent-inventory")).toHaveCount(0);
    expect(enrollment).toContain(await card.locator(".fp").getAttribute("title"));
    await card.getByRole("button",{name:"Connect"}).click();
    await page.getByRole("button",{name:"Fingerprints match — trust"}).click();
    const reconnect = () => card.getByRole("button",{name:"Connect"}).click();
    await expect(badge).toContainText("View only");
    await disconnect.click();
    await card.getByRole("button",{name:"Operator key"}).click();
    const pairing = await page.getByLabel("Browser pairing code").inputValue();
    expect(pairing).toMatch(/^[A-Za-z0-9_-]{98}$/);
    const wizard = fileURLToPath(new URL("../../scripts",import.meta.url));
    const [record, comparison] = JSON.parse(execFileSync("python3", ["-B","-c",
      "import sys,json;sys.path.insert(0,sys.argv[1]);import setup_wizard as w;r=w.checked_browser(sys.stdin.read(),sys.argv[2]);print(json.dumps([r,w.comparison_code(r)]))",
      wizard,await card.locator(".fp").getAttribute("title")],{input:pairing,encoding:"utf8"}));
    await expect(page.getByRole("dialog")).toContainText(comparison);
    await page.getByRole("button",{name:"Done",exact:true}).click();
    const secret = randomBytes(20);
    writeFileSync(pin,JSON.stringify({...record,totp:secret.toString("base64")}),{mode:0o600});
    const code = (shift=0) => {
      const counter = Buffer.alloc(8);
      counter.writeBigUInt64BE(BigInt(Math.floor(Date.now()/30000)+shift));
      const digest = createHmac("sha1",secret).update(counter).digest();
      return String((digest.readUInt32BE(digest[19]&15)&0x7fffffff)%1000000).padStart(6,"0");
    };
    const unlock = async digits => {
      await card.getByRole("button",{name:"Unlock control"}).click();
      await page.getByLabel("Authenticator code").fill(digits);
      await page.getByRole("button",{name:"Verify and connect"}).click();
    };
    await reconnect();
    await expect(badge).toContainText("View only");
    await disconnect.click();
    let invalid = "000000";
    while ([code(-1),code(),code(1)].includes(invalid)) invalid = String(+invalid+1).padStart(6,"0");
    await unlock(invalid);
    await expect(badge).toContainText("View only");
    await disconnect.click();
    await page.waitForTimeout(10500);
    const used = code();
    await unlock(used);
    await expect(badge).toContainText("Operator until");
    await expect(page.locator('[data-tab="shell"]')).toBeVisible();
    await expect(page.locator('[data-tab="files"]')).toBeVisible();
    await expect(page.locator('[data-tab="environment"]')).toBeVisible();
    await expect(page.locator('[data-tab="agents"]')).toBeVisible();
    await page.locator('[data-tab="aether"]').click();
    await expect(page.getByLabel("Task agent")).toHaveValue("codex");
    await expect(page.getByRole("button",{name:"Start task",exact:true}).first()).toBeEnabled();
    await page.getByRole("button",{name:"Start task",exact:true}).first().click();
    await page.getByRole("dialog").locator("textarea").fill("offline fixture");
    await page.getByRole("button",{name:"Start Codex task"}).click();
    await expect(page.locator(".agent-workspace .term-screen:visible")).toContainText("begin");
    // Terminate the entire disposable browser, including its network process.
    await browser.close();
    writeFileSync(join(home,"closed"),"");
    const checkpoint = inFlight ? "progress" : "finished";
    const marker = inFlight ? "progress-while-disconnected" : "finished-with-browser-closed";
    await expect.poll(()=>existsSync(join(home,checkpoint))).toBe(true);
    await openProfile();
    await reconnect();
    await expect(badge).toContainText("View only");
    await expect(page.getByText(marker,{exact:false})).toHaveCount(0);
    await disconnect.click();
    await page.waitForTimeout(10500);
    await expect.poll(()=>code(),{timeout:35000}).not.toBe(used);
    await unlock(code());
    await expect(badge).toContainText("Operator until");
    await page.locator('[data-tab="aether"]').click();
    const output = page.getByLabel("Codex output");
    const selected = page.getByLabel("Task output",{exact:true}).locator("option:checked");
    await expect(output).toContainText(marker);
    if (inFlight) {
      await expect(selected).toContainText("running");
      writeFileSync(join(home,"resumed"),"");
      await expect(output).toContainText("finished-after-reconnect");
    }
    await expect(selected).toContainText("completed");
    expect(readFileSync(join(home,"count"),"utf8")).toBe("launch\n");
    rmSync(pin);
    await expect(badge).toContainText("View only");
    for (const tab of ["shell","files","environment","agents"]) {
      await expect(page.locator(`[data-tab="${tab}"]`)).toHaveCount(0);
    }
    await disconnect.click();
    writeFileSync(pin,JSON.stringify({...record,totp:secret.toString("base64")}),{mode:0o600});
    await page.waitForTimeout(10500);
    await unlock(used);
    await expect(badge).toContainText("View only");
  } finally {
    await browser?.close();
    host?.kill();
    gateway?.kill();
    rmSync(home,{recursive:true,force:true});
  }
}
