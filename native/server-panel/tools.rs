use super::*;
use data_encoding::HEXLOWER;
use serde_json::{Value, json};
use std::{collections::BTreeMap, io::IsTerminal, os::unix::fs::PermissionsExt, time::Instant};
type Inventory = BTreeMap<String, String>;
const CLIENTS: [&str; 5] = ["codex", "claude", "copilot", "opencode", "agy"];
const PACKAGES: [(&str, &str, &str); 8] = [
    ("freehand", "uv", "freehand-ai"),
    ("codex", "npm", "@openai/codex"),
    ("copilot", "npm", "@github/copilot"),
    ("opencode", "npm", "opencode-ai"),
    ("gemini", "npm", "@google/gemini-cli"),
    ("ruff", "uv", "ruff"),
    ("prettier", "npm", "prettier"),
    ("typescript", "npm", "typescript"),
];
fn executable(p: &Path) -> bool {
    p.is_absolute()
        && p.is_file()
        && p.metadata()
            .is_ok_and(|m| m.permissions().mode() & 0o111 != 0)
}
pub fn find(home: &Path, key: &str) -> String {
    let mut paths = env::split_paths(&env::var_os("PATH").unwrap_or_default())
        .filter(|p| p.is_absolute())
        .collect::<Vec<_>>();
    paths.push(home.join(".local/bin"));
    if CLIENTS.contains(&key) || matches!(key, "gemini" | "freehand") {
        for suffix in [".opencode/bin", ".bun/bin", ".npm-global/bin", ".cargo/bin"] {
            paths.push(home.join(suffix));
        }
        if cfg!(target_os = "macos") {
            paths.extend(["/Applications/ChatGPT.app/Contents/Resources/codex-cli/CodexCLI.app/Contents/MacOS","/Applications/Codex.app/Contents/Resources"].map(PathBuf::from));
        }
    }
    paths
        .into_iter()
        .map(|p| p.join(if key == "typescript" { "tsc" } else { key }))
        .find(|p| executable(p))
        .map(|p| p.display().to_string())
        .unwrap_or_default()
}
fn profile(home: &Path) -> PathBuf {
    home.join(".config/desqlo-freehand/profile.json")
}
fn save_profile(home: &Path, exe: &str, root: &str) -> Result<()> {
    if !executable(Path::new(exe))
        || !Path::new(root).is_absolute()
        || !Path::new(root).is_dir()
        || exe.chars().chain(root.chars()).any(char::is_control)
    {
        return Err("Choose an absolute FreeHand executable and project directory.".into());
    }
    write(
        &profile(home),
        json!({"executable":exe,"workspace":root})
            .to_string()
            .as_bytes(),
        true,
    )
}
fn saved(home: &Path) -> Result<Value> {
    let file = profile(home);
    if !private(&file, false) || !private(file.parent().unwrap(), true) {
        return Err("No private FreeHand profile.".into());
    }
    serde_json::from_slice(&fs::read(file).map_err(|e| e.to_string())?).map_err(|e| e.to_string())
}
pub fn review(home: &Path, args: &[String]) -> Result<()> {
    let [mode, rest @ ..] = args else {
        return Err("Missing mode".into());
    };
    let (target, dir, bundle) = match rest {
        [bundle] if mode == "--configured" => {
            let v = saved(home)?;
            (
                v["executable"].as_str().unwrap_or_default().to_owned(),
                PathBuf::from(v["workspace"].as_str().unwrap_or_default()),
                bundle,
            )
        }
        [target, bundle] if mode != "--configured" => (
            target.clone(),
            env::current_dir().map_err(|e| e.to_string())?,
            bundle,
        ),
        _ => return Err("Supply the approved executable and claimed bundle.".into()),
    };
    let file = Path::new(bundle);
    if !file.is_file()
        || file.metadata().map_err(|e| e.to_string())?.len() > 65536
        || !Path::new(&target).is_absolute()
        || !dir.is_absolute()
    {
        return Err("Invalid task paths.".into());
    }
    let item: Value = serde_json::from_slice(&fs::read(file).map_err(|e| e.to_string())?)
        .map_err(|e| e.to_string())?;
    let id = item["id"].as_str().ok_or("Missing ID")?;
    if !named("task.local", id)
        || item["status"] != "running"
        || ["title", "instructions"]
            .iter()
            .any(|k| item[k].as_str().is_none_or(|v| v.trim().is_empty()))
    {
        return Err("Use a claimed task.".into());
    }
    eprintln!(
        "Review in a disposable VM. Untrusted task: {item}\nTarget {target:?} in {dir:?}. Type the full task ID:"
    );
    let mut line = String::new();
    if !io::stdin().is_terminal() || io::stdin().read_line(&mut line).is_err() || line.trim() != id
    {
        return Err("Cancelled.".into());
    }
    let task = format!(
        "Task: {}\n\n{}",
        item["title"].as_str().unwrap(),
        item["instructions"].as_str().unwrap()
    );
    if mode == "--antigravity-export" {
        return File::create_new(target)
            .and_then(|mut f| write!(f, "{}", json!({"id":id,"untrusted_request":task})))
            .map_err(|e| e.to_string());
    }
    let mut cmd = Command::new(target);
    cmd.current_dir(dir);
    if mode == "--codex" {
        cmd.args(["exec", "--sandbox", "read-only", "-"])
            .stdin(Stdio::piped());
    } else if mode == "--opencode" {
        cmd.args(["run", "--agent", "plan", &task])
            .stdin(Stdio::null());
    } else {
        cmd.args(["-p", &task]).stdin(Stdio::null());
    }
    let mut c = cmd.spawn().map_err(|e| e.to_string())?;
    if let Some(mut pipe) = c.stdin.take() {
        pipe.write_all(task.as_bytes()).map_err(|e| e.to_string())?;
    }
    if c.wait().is_ok_and(|s| s.success()) {
        Ok(())
    } else {
        Err("Task failed.".into())
    }
}
struct Plan {
    approval: String,
    created: Instant,
    inventory: Inventory,
    jobs: Vec<(String, Vec<Vec<String>>)>,
}
pub struct Catalog {
    home: PathBuf,
    base: PathBuf,
    local: bool,
    project: String,
    allowed: Vec<String>,
    plan: Option<Plan>,
}
fn nonce() -> Result<String> {
    Ok(HEXLOWER.encode(&random::<16>()?))
}
impl Catalog {
    pub fn new(home: &Path, local: bool) -> Self {
        Self {
            home: home.into(),
            base: home.join(".local/share/desqlo/tool-installs"),
            local,
            project: env::var("DESQLO_AGENT_WORKSPACE").unwrap_or_default(),
            allowed: env::var("DESQLO_TOOL_ALLOW")
                .unwrap_or_default()
                .split(',')
                .map(|s| s.trim().to_owned())
                .collect(),
            plan: None,
        }
    }
    fn allowed(&self, key: &str) -> bool {
        self.local || self.allowed.iter().any(|s| s == key)
    }
    fn catalog(&self) -> (Inventory, Vec<Value>) {
        let mut inv = Inventory::new();
        for k in ["git", "uv", "npm", "claude", "agy", "cargo", "docker"]
            .into_iter()
            .chain(PACKAGES.map(|p| p.0))
        {
            inv.insert(k.into(), find(&self.home, k));
        }
        let mut needs = vec!["git"];
        let project = Path::new(&self.project);
        if project.is_absolute() {
            for (file, items) in [
                ("Cargo.toml", "cargo"),
                ("package.json", "npm prettier"),
                ("tsconfig.json", "typescript npm"),
                ("Dockerfile", "docker"),
                ("requirements.txt", "ruff uv"),
                ("pyproject.toml", "ruff uv"),
            ] {
                if project.join(file).is_file() {
                    needs.extend(items.split(' '));
                }
            }
        }
        if CLIENTS
            .iter()
            .chain(["freehand", "gemini"].iter())
            .all(|k| inv[*k].is_empty())
        {
            needs.extend(["freehand", "uv"]);
        }
        let mut rows = vec![];
        for (k, path) in &inv {
            let mut reason = "Manual setup".to_string();
            if !path.is_empty() {
                reason = "Detected".into();
            } else if let Some((_, manager, _)) = PACKAGES.iter().find(|p| p.0 == k) {
                reason = if !self.allowed(k) {
                    "Host restricted".into()
                } else if inv[*manager].is_empty() {
                    format!("Needs {manager}")
                } else {
                    String::new()
                };
            }
            rows.push(
                json!({"key":k,"name":k,"reason":reason,"recommended":needs.contains(&k.as_str())}),
            );
        }
        for client in CLIENTS {
            if inv[client].is_empty() {
                continue;
            }
            let key = format!("token/{client}");
            let receipt = self.base.join(format!("{client}.installed"));
            let reason = if private(&receipt, false)
                && fs::read_to_string(receipt).is_ok_and(|v| {
                    Path::new(&v).parent() == Some(&self.base) && Path::new(&v).is_dir()
                }) {
                "Setup recorded"
            } else if !self.allowed(&key) {
                "Host restricted"
            } else if inv["git"].is_empty() {
                "Needs git"
            } else {
                ""
            };
            rows.push(json!({"key":key,"name":format!("TokenEconomizer · {client}"),"reason":reason,"recommended":true}));
        }
        if self.allowed("configure/freehand") {
            rows.push(json!({"key":"configure/freehand","name":"Save FreeHand project","reason":if inv["freehand"].is_empty(){"Needs FreeHand"}else if !project.is_absolute()||!project.is_dir(){"Needs host project"}else{""}}));
        }
        (inv, rows)
    }
    fn steps(&self, key: &str, inv: &Inventory) -> Result<Vec<Vec<String>>> {
        if key == "configure/freehand" {
            return Ok(vec![vec![
                "Save profile".into(),
                inv["freehand"].clone(),
                self.project.clone(),
            ]]);
        }
        if let Some((_, manager, pkg)) = PACKAGES.iter().find(|v| v.0 == key) {
            let args = if *manager == "npm" {
                vec![
                    inv["npm"].clone(),
                    "install".into(),
                    "--global".into(),
                    "--prefix".into(),
                    self.home.join(".local").display().to_string(),
                    "--registry=https://registry.npmjs.org".into(),
                    format!("{pkg}@latest"),
                ]
            } else {
                vec![
                    inv["uv"].clone(),
                    "tool".into(),
                    "install".into(),
                    "--default-index".into(),
                    "https://pypi.org/simple".into(),
                    pkg.to_string(),
                ]
            };
            return Ok(vec![args]);
        }
        let client = key
            .strip_prefix("token/")
            .filter(|s| CLIENTS.contains(s))
            .ok_or("Unknown tool.")?;
        let dest = self
            .base
            .join(format!("{client}-{}", nonce()?))
            .display()
            .to_string();
        let mut steps = vec![
            vec![
                inv["git"].clone(),
                "clone".into(),
                "--no-checkout".into(),
                "https://github.com/microsoft/TokenEconomizer.git".into(),
                dest.clone(),
            ],
            vec![
                inv["git"].clone(),
                "-C".into(),
                dest.clone(),
                "checkout".into(),
                "--detach".into(),
                "7993da53b42288263e2837c96707a2fc30f90066".into(),
            ],
        ];
        let mut add = |args: &[&str]| steps.push(args.iter().map(|s| s.to_string()).collect());
        match client {
            "opencode" => {
                let plugins = self.home.join(".config/opencode/plugins");
                let link = plugins.join("tokeneconomizer.ts");
                if link.symlink_metadata().is_ok() {
                    return Err("Existing OpenCode plugin. Review locally.".into());
                }
                add(&["/bin/mkdir", "-p", &plugins.to_string_lossy()]);
                add(&[
                    "/bin/ln",
                    "-s",
                    &format!("{dest}/plugin/opencode/tokeneconomizer.ts"),
                    &link.to_string_lossy(),
                ]);
            }
            "agy" => {
                let out = format!("{dest}/bundle");
                add(&["/bin/mkdir", "-p", &format!("{out}/lib")]);
                add(&[
                    "/usr/bin/rsync",
                    "-a",
                    "--exclude=lib",
                    &format!("{dest}/plugin/"),
                    &format!("{out}/"),
                ]);
                add(&[
                    "/bin/cp",
                    "-R",
                    &format!("{dest}/tokeneconomizer"),
                    &format!("{out}/lib/"),
                ]);
                add(&[&inv[client], "plugin", "install", &out]);
            }
            _ => {
                add(&[&inv[client], "plugin", "marketplace", "add", &dest]);
                add(&[
                    &inv[client],
                    "plugin",
                    if client == "codex" { "add" } else { "install" },
                    "tokeneconomizer@tokeneconomizer",
                ]);
            }
        }
        Ok(steps)
    }
    fn execute(&self, key: &str, argv: &[String]) -> Result<()> {
        if key == "configure/freehand" {
            return save_profile(&self.home, &argv[1], &argv[2]);
        }
        let mut cmd = Command::new(&argv[0]);
        cmd.args(&argv[1..])
            .current_dir(&self.base)
            .env_clear()
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null());
        for name in [
            "HOME",
            "USER",
            "LANG",
            "LC_ALL",
            "TMPDIR",
            "SHELL",
            "HTTPS_PROXY",
            "HTTP_PROXY",
            "NO_PROXY",
            "PATH",
        ] {
            if let Some(v) = env::var_os(name) {
                cmd.env(name, v);
            }
        }
        cmd.env("GIT_TERMINAL_PROMPT", "0")
            .env("UV_TOOL_BIN_DIR", self.home.join(".local/bin"));
        let mut child = Process(
            cmd.spawn()
                .map_err(|_| "Missing package manager or required utility.")?,
        );
        for _ in 0..3000 {
            if let Ok(Some(status)) = child.0.try_wait() {
                return if status.success() {
                    Ok(())
                } else {
                    Err("Install failed. Earlier changes may remain.".into())
                };
            }
            thread::sleep(Duration::from_millis(100));
        }
        Err("Install timed out.".into())
    }
    fn handle(&mut self, v: Value, report: bool) -> Result<Value> {
        let old = self.plan.take();
        let hist = self.base.join("web-activity.json");
        let mut history: Vec<Value> = if private(&hist, false)
            && hist.metadata().is_ok_and(|m| m.len() <= 8192)
        {
            serde_json::from_slice(&fs::read(hist.clone()).unwrap_or_default()).unwrap_or_default()
        } else {
            vec![]
        };
        history.retain(|r| {
            r.as_object().is_some_and(|o| o.len() == 3)
                && r["time"].is_u64()
                && r["key"].is_string()
                && r["result"].is_string()
        });
        history.truncate(25);
        let (inv, rows) = self.catalog();
        let available = |key: &str| {
            rows.iter()
                .any(|row| row["key"] == key && row["reason"] == "")
        };
        if v == json!({"op":"scan"}) {
            if report {
                println!(
                    "{}",
                    json!({"progress":{"phase":"Checking installed tools and plugin requirements"}})
                );
            }
            return Ok(json!({"tools":rows,"history":history}));
        }
        if v.as_object().is_none_or(|o| o.len() != 2) {
            return Err("Invalid request.".into());
        }
        if v["op"] == "plan" {
            let keys = v["keys"]
                .as_array()
                .filter(|a| !a.is_empty() && a.len() <= 12)
                .ok_or("Select 1–12 tools.")?;
            let mut jobs = vec![];
            let mut preview = vec![];
            for val in keys {
                let key = val
                    .as_str()
                    .filter(|s| available(s))
                    .ok_or("Tool unavailable or restricted by host.")?;
                if jobs.iter().any(|(k, _)| k == key) {
                    return Err("Duplicate tool.".into());
                }
                let steps = self.steps(key, &inv)?;
                for step in &steps {
                    preview.push(format!("{step:?}"));
                }
                jobs.push((key.to_string(), steps));
            }
            let approval = nonce()?;
            self.plan = Some(Plan {
                approval: approval.clone(),
                created: Instant::now(),
                inventory: inv,
                jobs,
            });
            return Ok(json!({"approval":approval,"preview":preview}));
        }
        let plan = old
            .filter(|p| {
                v["op"] == "apply"
                    && v["approval"] == p.approval
                    && p.created.elapsed().as_secs() < 90
                    && p.inventory == inv
                    && p.jobs.iter().all(|(k, _)| available(k))
            })
            .ok_or("Review a fresh plan. It changed, expired or was already used.")?;
        mkdir(&self.base)?;
        for (i, (key, steps)) in plan.jobs.iter().enumerate() {
            let event = |step: usize, phase: &str| {
                if report {
                    println!(
                        "{}",
                        json!({"progress":{"key":key,"number":i+1,"total":plan.jobs.len(),"step":step,"steps":steps.len(),"phase":phase}})
                    );
                }
            };
            history.insert(0, json!({"key":key,"time":now(),"result":"Started"}));
            history.truncate(25);
            let save =
                |h: &Vec<Value>| write(&hist, serde_json::to_string(h).unwrap().as_bytes(), true);
            save(&history)?;
            for (j, step) in steps.iter().enumerate() {
                event(j + 1, "Running");
                if let Err(e) = self.execute(key, step) {
                    history[0]["result"] = json!("Failed");
                    save(&history)?;
                    return Err(e);
                }
            }
            let result = if let Some(client) = key.strip_prefix("token/") {
                write(
                    &self.base.join(format!("{client}.installed")),
                    steps[0].last().unwrap().as_bytes(),
                    true,
                )?;
                "Verify in client"
            } else if key == "configure/freehand" {
                "Profile saved"
            } else if find(&self.home, key).is_empty() {
                "Check PATH"
            } else {
                "Detected"
            };
            event(steps.len(), result);
            history[0]["result"] = json!(result);
            save(&history)?;
        }
        Ok(json!({"complete":true,"tools":self.catalog().1,"history":history}))
    }
    pub fn local(&mut self, n: i32, f: &[String], approval: &mut String) -> Result<String> {
        match n {
            30 => {
                self.project = f[1].clone();
                let (found, rows) = self.catalog();
                let mut out = vec![];
                for row in rows {
                    let k = row["key"].as_str().unwrap();
                    let reason = row["reason"].as_str().unwrap();
                    out.push(format!(
                        "{}{} · {}",
                        if row["recommended"] == true {
                            "★ "
                        } else {
                            ""
                        },
                        k,
                        if reason.is_empty() {
                            "Available"
                        } else {
                            reason
                        }
                    ));
                }
                out.push(format!(
                    "Detected launchers: {}",
                    found
                        .iter()
                        .filter(|(_, p)| !p.is_empty())
                        .map(|(k, _)| k.as_str())
                        .collect::<Vec<_>>()
                        .join(", ")
                ));
                Ok(out.join("\n"))
            }
            31 => {
                self.project = f[1].clone();
                let keys = f[0].split(',').map(str::trim).collect::<Vec<_>>();
                let v = self.handle(json!({"op":"plan","keys":keys}), false)?;
                *approval = v["approval"].as_str().unwrap().into();
                Ok(v["preview"]
                    .as_array()
                    .unwrap()
                    .iter()
                    .map(|s| s.as_str().unwrap())
                    .collect::<Vec<_>>()
                    .join("\n"))
            }
            32 => {
                self.handle(json!({"op":"apply","approval":approval}), false)?;
                Ok("Changes applied. Rescan to verify.".into())
            }
            33 => {
                save_profile(&self.home, &f[0], &f[1])?;
                Ok("FreeHand profile saved.".into())
            }
            34 => Ok(format!(
                "Found: {}\nSaved settings: {}",
                find(&self.home, "freehand"),
                saved(&self.home).unwrap_or(Value::Null)
            )),
            35 => Ok(format!(
                "Run in a disposable VM after review:\n{:?} --configured {:?}",
                env::current_exe().unwrap(),
                f[2]
            )),
            36 => Ok(self.handle(json!({"op":"scan"}), false)?["history"].to_string()),
            _ => Err("Unknown tool action.".into()),
        }
    }
}
pub fn session(home: &Path) -> Result<()> {
    let mut cat = Catalog::new(home, false);
    for line in io::stdin().lock().lines().map_while(io::Result::ok) {
        let result = serde_json::from_str(&line)
            .map_err(|_| "Invalid request.".into())
            .and_then(|v| cat.handle(v, true))
            .unwrap_or_else(|e| json!({"error":e}));
        println!("{result}");
    }
    Ok(())
}
