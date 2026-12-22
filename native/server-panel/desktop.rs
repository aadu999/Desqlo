use super::*;
use data_encoding::HEXLOWER;
use std::io::Read;

fn valid_label(s: &str) -> bool {
    !s.trim().is_empty() && s.len() <= 80 && !s.chars().any(char::is_control)
}
// Generate a neutral label only after the private pairing action is confirmed.
// Do not reuse the gateway's hostname or a label from a previous enrollment.
fn remote_label(input: &str) -> Result<String> {
    if input.is_empty() {
        Ok(format!("Computer {}", HEXLOWER.encode(&random::<5>()?)))
    } else if valid_label(input) {
        Ok(input.to_owned())
    } else {
        Err("Enter a name of up to 80 bytes or clear the field.".into())
    }
}

#[cfg(test)]
#[test]
fn optional_remote_label_is_private_and_preserves_validation() {
    let label = remote_label("").unwrap();
    assert!(valid_label(&label));
    assert!(label.starts_with("Computer "));
    assert_eq!(label.len(), "Computer ".len() + 10);
    assert_eq!(remote_label("Test laptop").unwrap(), "Test laptop");
    for invalid in [" ", "Lab\nOffice", &"x".repeat(81)] {
        assert!(remote_label(invalid).is_err());
    }
}

fn admin(p: &Panel, password: &str, confirm: &str) -> Result<()> {
    if password != confirm || password.chars().count() < 12 || password.contains(['\r', '\n', '\0'])
    {
        return Err("Enter matching passwords of at least 12 characters.".into());
    }
    let db = p.db();
    let _lock = p.owner("server")?;
    if db.symlink_metadata().is_ok() {
        return Err("Existing account preserved. Use Reset password to change it.".into());
    }
    let tmp = p
        .folder
        .join(format!("init-{}", HEXLOWER.encode(&random::<12>()?)));
    mkdir(&tmp)?;
    let staged = tmp.join("gateway.db");
    let result = input(
        clean(&mut Command::new(p.bin.join("desqlo-server")))
            .arg("--db")
            .arg(&staged)
            .arg("init-admin"),
        password,
    )
    .and_then(|_| {
        // SQLx can leave committed transactions in the WAL after init-admin.
        // Publish it before the database under the server lock. SQLite rebuilds shm.
        let wal = staged.with_extension("db-wal");
        let dest = db.with_extension("db-wal");
        if dest.symlink_metadata().is_ok() || db.with_extension("db-shm").symlink_metadata().is_ok()
        {
            return Err("Existing database sidecars. Check the gateway folder.".into());
        }
        let copy = wal.exists();
        if copy {
            fs::hard_link(wal, &dest).map_err(|e| e.to_string())?;
        }
        fs::hard_link(&staged, &db).map_err(|e| {
            if copy {
                let _ = fs::remove_file(dest);
            }
            e.to_string()
        })
    });
    let _ = fs::remove_dir_all(tmp);
    result
}
fn token(p: &Panel, name: &str) -> Result<String> {
    if !valid_label(name) {
        return Err("Enter a computer name of up to 80 bytes.".into());
    }
    let db = p.db();
    if !private(&db, false) {
        return Err("Initialize your gateway first.".into());
    }
    let result = input(
        Command::new(p.bin.join("desqlo-server"))
            .arg("--db")
            .arg(db)
            .args(["add-device", "--pair", "--", name]),
        "",
    )?;
    if !result.starts_with("DESQLO_ENROLL_") || result.len() != "DESQLO_ENROLL_".len() + 48 {
        return Err("Unexpected enrollment response.".into());
    }
    Ok(result)
}
pub fn bootstrap(p: &mut Panel, args: &[String]) -> Result<()> {
    let name = args.first().ok_or("Missing name")?;
    if !valid_label(name) {
        return Err("Check the device name.".into());
    }
    let cfg = config(&p.home);
    let marker = p.folder.join("ubuntu-pair");
    if cfg.symlink_metadata().is_ok() || marker.symlink_metadata().is_ok() {
        let fp = fingerprint(&p.bin, &cfg)?;
        if !private(&marker, false)
            || !private(&p.db(), false)
            || fs::read_to_string(marker).unwrap_or_default() != format!("{}\n{fp}\n", p.port)
        {
            return Err("Different enrollment. Use upgrade mode to retain it.".into());
        }
        println!("Existing enrollment preserved. Fingerprint {fp}");
        return Ok(());
    }
    if !p.db().exists() {
        let mut pw = String::new();
        io::stdin()
            .take(8192)
            .read_to_string(&mut pw)
            .map_err(|_| "Password input error")?;
        let (a, b) = pw
            .split_once('\n')
            .ok_or("Password confirmation required")?;
        admin(p, a, b.strip_suffix('\n').unwrap_or(b))?;
    }
    let _lock = p.owner("agent")?;
    p.start()?;
    let fp = enroll_here(p, name, &cfg)?;
    p.halt();
    println!("Enrolled {name}. Fingerprint {fp}");
    Ok(())
}

// The caller owns both the agent and the running gateway. Keep the single-use
// code on the local pipe and never expose it in the UI or process arguments.
fn enroll_here(p: &Panel, name: &str, cfg: &Path) -> Result<String> {
    let secret = token(p, name)?;
    let fp = enroll(
        &p.bin,
        cfg,
        &format!("http://127.0.0.1:{}", p.port),
        &secret,
        name,
    )?;
    write(
        &p.folder.join("ubuntu-pair"),
        format!("{}\n{fp}\n", p.port).as_bytes(),
        false,
    )?;
    Ok(fp)
}

pub struct App {
    pub panel: Panel,
    pub agent: bool,
    process: Option<(Process, File, String)>,
    enrollment_lock: Option<File>,
    pending: Option<(Pending, File)>,
    pub qr: Option<(String, String, bool)>,
    pub events: Vec<String>,
    pub catalog: tools::Catalog,
    pub approval: String,
}
impl App {
    pub fn new(panel: Panel, agent: bool) -> Self {
        let catalog = tools::Catalog::new(&panel.home, true);
        Self {
            panel,
            agent,
            process: None,
            enrollment_lock: None,
            pending: None,
            qr: None,
            events: vec![],
            catalog,
            approval: String::new(),
        }
    }
    fn pin(&self) -> PathBuf {
        self.panel
            .home
            .join(".local/share/desqlo/operator/browser.json")
    }
    pub fn tick(&mut self) {
        self.panel.tick();
        if !self.agent && self.panel.server.is_none() {
            self.process = None;
        }
        if self.pending.as_ref().is_some_and(|(p, _)| p.expired()) {
            self.pending = None;
        }
        if let Some((child, file, _)) = &mut self.process {
            use std::os::unix::fs::FileExt;
            let mut buf = [0; 34];
            if child.0.try_wait().ok().flatten().is_some()
                || (file.read_at(&mut buf, 0).ok() == Some(34) && buf[..17] == buf[17..])
            {
                self.process = None;
                self.panel.message = "Agent stopped. Enrollment retained.".into();
            }
        }
    }
    pub fn snapshot(&self) -> [String; 3] {
        if !self.agent {
            let mut status = self.panel.snapshot();
            if let Some((_, _, mode)) = &self.process {
                status[0].push_str(if mode == "View only" {
                    "    •    Sharing view only"
                } else {
                    "    •    MFA required"
                });
            }
            return status;
        }
        let profile = self
            .process
            .as_ref()
            .map(|(_, _, mode)| mode.as_str())
            .unwrap_or("Stopped");
        let pairing = if private(&self.pin(), false) {
            "Browser paired"
        } else {
            "No paired browser"
        };
        let cfg = config(&self.panel.home);
        let state = if private(&cfg, false) {
            "Enrolled"
        } else {
            "Awaiting enrollment"
        };
        [
            format!("Agent   {profile}     •     {state}"),
            pairing.into(),
            self.panel.message.clone(),
        ]
    }
    // Hold this lock across startup so another launcher cannot claim the Agent
    // between enrollment validation and the first public network side effect.
    fn prepare_share(&self, name: &str, paired: bool) -> Result<(File, Option<PathBuf>)> {
        if self.process.is_some() {
            return Err("Already sharing from this window.".into());
        }
        if paired {
            self.check_pin()?;
        }
        let p = &self.panel;
        if !host_tool(&p.bin, "desqlo-agent").is_file() {
            return Err("This installation lacks the desktop host. Install the desktop bundle before sharing.".into());
        }
        let lock = p
            .owner("agent")
            .map_err(|e| format!("Cannot start sharing. {e}"))?;
        let cfg = config(&p.home);
        let marker = p.folder.join("ubuntu-pair");
        let local = format!("http://127.0.0.1:{}", p.port);
        if cfg.symlink_metadata().is_ok()
            || marker.symlink_metadata().is_ok()
            || p.folder.join("agent-location").symlink_metadata().is_ok()
        {
            // Only launch an identity explicitly bound to this loopback port.
            // Old upgraded installations may have a location file instead of a pair marker.
            let fp = fingerprint(&p.bin, &cfg)?;
            let value: serde_json::Value = serde_json::from_reader(
                File::open(&cfg).map_err(|_| "Cannot read the existing enrollment.")?,
            )
            .map_err(|_| "Invalid enrollment. Existing identity preserved.")?;
            if value["server_url"].as_str() != Some(local.as_str())
                || (marker.symlink_metadata().is_ok()
                    && (!private(&marker, false)
                        || fs::read_to_string(marker).unwrap_or_default()
                            != format!("{}\n{fp}\n", p.port)))
            {
                return Err("This enrollment does not match the local gateway. Use Agent with its original server.".into());
            }
            Ok((lock, None))
        } else {
            if paired {
                return Err("Enroll this computer in view-only mode first.".into());
            }
            if !valid_label(name) {
                return Err("Enter this computer’s name for first setup.".into());
            }
            Ok((lock, Some(cfg)))
        }
    }
    fn share_here(&mut self, name: &str, operator: Option<&[String]>) -> Result<String> {
        let (lock, enroll) = self.prepare_share(name, operator.is_some())?;
        self.panel.start()?;
        self.finish_share(lock, enroll, name, operator)
    }
    fn finish_share(
        &mut self,
        lock: File,
        enroll: Option<PathBuf>,
        name: &str,
        operator: Option<&[String]>,
    ) -> Result<String> {
        if let Some(cfg) = enroll {
            enroll_here(&self.panel, name, &cfg)?;
        }
        if let Some(fields) = operator {
            let mut settings = fields.to_vec();
            settings[0] = "Encrypted Aether".to_string();
            return self.launch_agent(lock, true, &settings);
        }
        self.launch_agent(lock, false, &[])?;
        Ok("View only started. Open the dashboard to check this computer. Stop sharing before displaying private codes.".into())
    }
    fn start_agent(&mut self, paired: bool, fields: &[String]) -> Result<String> {
        let p = &self.panel;
        let _fp = fingerprint(&p.bin, &config(&p.home))?;
        if paired {
            self.check_pin()?;
        }
        let lock = p.owner("agent")?;
        self.launch_agent(lock, paired, fields)
    }
    fn check_pin(&self) -> Result<()> {
        let pin = self.pin();
        if !private(&pin, false) || !private(pin.parent().unwrap(), true) {
            return Err("Pair your browser under Browser MFA first.".into());
        }
        Ok(())
    }
    fn launch_agent(&mut self, lock: File, paired: bool, fields: &[String]) -> Result<String> {
        let pin = self.pin();
        let p = &self.panel;
        let mut cmd = Command::new(host_tool(&p.bin, "desqlo-agent"));
        clean(&mut cmd)
            .arg("--config")
            .arg(config(&p.home))
            .arg("run")
            .env(
                "DESQLO_HOST_PROFILE",
                if paired { "paired-mfa" } else { "observer" },
            )
            .env(
                "DESQLO_DISCOVER_AGENTS",
                match fields.first().map(String::as_str).unwrap_or_default() {
                    "Encrypted Aether" => "encrypted",
                    "Dashboard and Aether" => "1",
                    _ => "0",
                },
            );
        if let Some(d) = p.direct.as_ref().filter(|d| d.relay.is_some())
            && let Some(host) = d.dns.url.strip_prefix("https://")
        {
            cmd.env("DESQLO_ICE_SERVER", host);
        }
        if paired {
            cmd.env("DESQLO_OPERATOR_KEY_FILE", pin)
                .env("DESQLO_TOOL_SETUP", &p.exe);
            for (i, key) in [
                "DESQLO_AGENT_WORKSPACE",
                "DESQLO_AGENT_BIN_DIRS",
                "DESQLO_AGENT_ALLOW",
                "DESQLO_TOOL_ALLOW",
            ]
            .iter()
            .enumerate()
            {
                if !fields[i + 1].trim().is_empty() {
                    cmd.env(key, fields[i + 1].trim());
                }
            }
            if !fields[1].is_empty()
                && (!Path::new(&fields[1]).is_absolute() || !Path::new(&fields[1]).is_dir())
            {
                return Err("Choose an existing absolute project folder.".into());
            }
            if !fields[2].is_empty() && fields[3].trim().is_empty() {
                return Err("Specify allowed coding agents for these directories.".into());
            }
        }
        let child = Process(cmd.spawn().map_err(|e| e.to_string())?);
        self.process = Some((
            child,
            lock,
            if paired { "MFA required" } else { "View only" }.into(),
        ));
        Ok(if paired {
            "Use Unlock control in the paired browser. Normal connections stay view-only."
        } else {
            "View only. Stop sharing before displaying pairing secrets."
        }
        .into())
    }
    pub fn act(&mut self, n: i32, f: &[String]) -> Result<String> {
        let p = &mut self.panel;
        let (a, b, c) = (&f[0], &f[1], &f[2]);
        let cfg = config(&p.home);
        let agent_command = n >= 20 && !matches!(n, 45..=48 | 51..=58);
        if self.agent != agent_command && !matches!(n, 19 | 25..=28) {
            return Err("Choose the appropriate app.".into());
        }
        match n {
            45 => self.share_here(a, None),
            48 => self.share_here("", Some(f)),
            14 => p.start_direct(a, b, c),
            57 => p.start_anywhere(a),
            58 => p.forget_relay(),
            55 | 56 => {
                let name = "This computer";
                let (lock, enroll) = self.prepare_share(name, false)?;
                let guide = if n == 56 {
                    self.panel.start_anywhere(a)?
                } else {
                    self.panel.start_direct(a, b, c)?
                };
                if let Err(e) = self.finish_share(lock, enroll, name, None) {
                    self.panel.halt();
                    if n == 56 {
                        return Err(format!("Anywhere stopped. {e}"));
                    }
                    return Err(format!("Direct HTTPS stopped. DNS records may remain. {e}"));
                }
                Ok(format!("View only started. {guide}"))
            }
            54 => {
                if self.process.is_some() {
                    return Err(
                        "Stop sharing this computer before opening advanced controls.".into(),
                    );
                }
                let mut child = clean(&mut Command::new(&p.exe))
                    .arg("--advanced-host")
                    .spawn()
                    .map_err(|_| "Could not open host settings.")?;
                thread::spawn(move || {
                    let _ = child.wait();
                });
                Ok(
                    "Advanced controls opened. Use Tools, FreeHand or Workspaces where supported."
                        .into(),
                )
            }
            51 => p.start_https(a, b, c),
            52 => {
                if p.proxy.is_none() {
                    return Err("No HTTPS proxy is active.".into());
                }
                p.halt();
                self.process = None;
                Ok("Gateway and DNS refresh stopped. The DNS record remains in place.".into())
            }
            53 => {
                let (proxy, _) = p.proxy.as_ref().ok_or("Start Reverse proxy first.")?;
                self.qr = Some((
                    proxy.url.clone(),
                    "Verify the HTTPS hostname before signing in.".into(),
                    false,
                ));
                Ok("Dashboard address only.".into())
            }
            46 => {
                self.process.take().ok_or(
                    "This Server window is not sharing. If Agent is running, stop it there.",
                )?;
                Ok("Screen sharing stopped. The gateway and enrollment are unchanged.".into())
            }
            47 => fingerprint(&p.bin, &cfg),
            1 => {
                let port = a
                    .parse::<u16>()
                    .ok()
                    .filter(|v| *v >= 1024)
                    .ok_or("Port must be 1024–65535.")?;
                if port != p.port && (p.server.is_some() || p.folder.join("ubuntu-pair").exists()) {
                    return Err("Keep the original paired port.".into());
                }
                let previous = std::mem::replace(&mut p.port, port);
                let result = p.action(n, a, b).map(str::to_owned);
                if result.is_err() {
                    p.port = previous;
                }
                result
            }
            3 | 5 => p.action(n, a, b).map(str::to_owned),
            17 => {
                let direct = p
                    .direct
                    .as_ref()
                    .ok_or("Start Anywhere or Direct HTTPS first.")?;
                direct.ready()?;
                self.qr = Some((direct.dns.url.clone(),
                    "Verify the HTTPS address from another network. Never bypass certificate warnings.".into(),false));
                Ok("Dashboard address only. Sign in as usual.".into())
            }
            2 | 4 | 6 | 7 | 8 | 15 => {
                let message = p.action(n, a, b)?;
                if p.server.is_none() {
                    self.process = None;
                }
                Ok(message.into())
            }
            9 => {
                admin(p, a, b)?;
                Ok("Account created. Start the gateway.".into())
            }
            10 => {
                if self.process.is_some() {
                    return Err(
                        "Stop sharing in This computer before displaying a private code.".into(),
                    );
                }
                let _lock = p.owner("agent")?;
                let name = remote_label(a)?;
                self.qr = Some((
                    token(p, &name)?,
                    format!("{name} · One-time code valid for five minutes"),
                    false,
                ));
                self.enrollment_lock = Some(_lock);
                Ok("Pairing code created.".into())
            }
            11..=13 => {
                if !["OpenAI", "Anthropic", "Gemini", "NVIDIA", "Groq"].contains(&a.as_str()) {
                    return Err("Choose a provider.".into());
                }
                let dir = p.home.join(".local/share/desqlo/providers");
                mkdir(&dir)?;
                let model = dir.join(format!("{a}.model"));
                let key = dir.join(format!("{a}.key"));
                if n == 13 {
                    for x in [model, key] {
                        if private(&x, false) {
                            fs::remove_file(x).map_err(|e| e.to_string())?;
                        }
                    }
                    return Ok("Provider removed.".into());
                }
                if n == 11 {
                    if !private(&model, false) || !private(&key, false) {
                        return Ok(format!("{a} is not configured."));
                    }
                    return Ok(format!(
                        "{a} · {} · Key saved",
                        fs::read_to_string(model).unwrap_or_default()
                    ));
                }
                if b.is_empty()
                    || b.len() > 128
                    || !b.bytes().all(|x| x.is_ascii_graphic())
                    || c.len() > 4096
                    || !c.bytes().all(|x| x.is_ascii_graphic())
                    || c.is_empty() && !private(&key, false)
                {
                    return Err("Enter a model ID and API key without whitespace.".into());
                }
                if !c.is_empty() {
                    write(&key, c.as_bytes(), true)?;
                }
                write(&model, b.as_bytes(), true)?;
                Ok(format!("{a} saved. Reopen Ask Desqlo."))
            }
            19 => Ok(if self.events.is_empty() {
                "No activity since opening this window.".into()
            } else {
                self.events.join("\n")
            }),
            20 => {
                let _lock = p.owner("agent")?;
                enroll(&p.bin, &cfg, a, b, c)
            }
            21 => fingerprint(&p.bin, &cfg),
            22 => self.start_agent(false, f),
            23 => self.start_agent(true, f),
            24 => {
                self.process = None;
                Ok("Agent stopped. Pairing retained.".into())
            }
            25 => {
                if self.process.is_some() {
                    return Err("Stop screen sharing before pairing a browser.".into());
                }
                self.pending = None;
                let lock = p.owner("agent")?;
                let pin = p.home.join(".local/share/desqlo/operator/browser.json");
                if pin.symlink_metadata().is_ok() {
                    return Err(
                        "Browser already paired. Revoke explicitly before replacing it.".into(),
                    );
                }
                let (record, check) = browser(a, &fingerprint(&p.bin, &cfg)?)?;
                let pending = Pending::new(record)?;
                self.qr = Some((
                    pending.uri(),
                    format!(
                        "Match {check} with the browser before scanning. Never share this secret."
                    ),
                    true,
                ));
                self.pending = Some((pending, lock));
                Ok("Verify the local authenticator code.".into())
            }
            26 => {
                let (pending, _guard) = self.pending.take().ok_or("Pairing expired.")?;
                pending.save(&self.pin(), a.trim())?;
                Ok("Browser paired. Start with MFA and use a fresh code.".into())
            }
            27 => {
                self.process = None;
                self.pending = None;
                let _lock = p.owner("agent")?;
                fs::remove_file(self.pin()).map_err(|_| "No browser to revoke.")?;
                Ok("Browser revoked. Agent stopped.".into())
            }
            28 => {
                if self.enrollment_lock.take().is_some() {
                    return Ok("Enrollment code closed.".into());
                }
                if self.pending.is_none() {
                    return Ok("Dashboard QR closed.".into());
                }
                self.pending = None;
                Ok("Pairing cancelled.".into())
            }
            29 => {
                let mut cmd = if cfg!(target_os = "macos") {
                    let mut cmd = Command::new("/bin/launchctl");
                    cmd.args([
                        "bootout",
                        &format!("gui/{}/one.desqlo.agent", unsafe { getuid() }),
                    ]);
                    cmd
                } else {
                    let mut cmd = Command::new("systemctl");
                    cmd.args(["--user", "stop", "desqlo-agent.service"]);
                    cmd
                };
                if !cmd.status().is_ok_and(|s| s.success()) {
                    return Err("No login service stopped.".into());
                }
                Ok("Login agent stopped.".into())
            }
            30..=36 => self.catalog.local(n, f, &mut self.approval),
            40..=43 => workspace::action(p, n, f),
            _ => Err("Unknown action.".into()),
        }
    }
}
