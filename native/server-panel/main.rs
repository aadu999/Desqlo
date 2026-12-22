//! Local-only native Server control. No management listener or remote commands.
mod anywhere;
mod ddns;
mod desktop;
mod identity;
mod route;
mod tools;
mod workspace;
use identity::*;
use route::Route;
use std::{
    env,
    fs::{self, File, OpenOptions},
    io::{self, BufRead, BufReader, Write},
    net::TcpListener,
    os::unix::fs::{MetadataExt, OpenOptionsExt},
    path::{Path, PathBuf},
    process::{Child, Command, Stdio},
    sync::mpsc,
    thread,
    time::Duration,
};
type Result<T> = std::result::Result<T, String>;
unsafe extern "C" {
    fn getuid() -> u32;
    fn umask(mask: u32) -> u32;
    fn kill(pid: i32, sig: i32) -> i32;
}
fn private(p: &Path, dir: bool) -> bool {
    p.symlink_metadata().is_ok_and(|m| {
        m.uid() == unsafe { getuid() }
            && m.mode() & 0o077 == 0
            && if dir {
                m.is_dir()
            } else {
                m.is_file() && m.nlink() == 1
            }
    })
}
fn stop(p: &mut Child) {
    if p.try_wait().ok().flatten().is_none() {
        // Only signal an owned, unreaped child.
        unsafe {
            kill(p.id() as i32, 15);
        }
        for _ in 0..120 {
            if p.try_wait().ok().flatten().is_some() {
                return;
            }
            thread::sleep(Duration::from_millis(50));
        }
        let _ = p.kill();
        let _ = p.wait();
    }
}
// Some xdg-open handlers wait for the entire browser session. Reap on a
// separate thread and only allow a short grace period for immediate errors.
fn launch_browser(command: &mut Command) -> Result<&'static str> {
    let mut child = command
        .stdin(Stdio::null())
        .spawn()
        .map_err(|_| "Could not open your browser. Check the default browser setting.")?;
    let (tx, rx) = mpsc::channel();
    thread::spawn(move || {
        let _ = tx.send(child.wait());
    });
    match rx.recv_timeout(Duration::from_millis(25)) {
        Ok(Ok(status)) if status.success() => Ok("Dashboard opened."),
        Err(mpsc::RecvTimeoutError::Timeout) => Ok("Dashboard sent to your browser."),
        _ => Err("Could not open your browser. Use the dashboard address above.".into()),
    }
}
struct Process(Child);
impl Drop for Process {
    fn drop(&mut self) {
        stop(&mut self.0);
    }
}
fn origin(line: &str) -> Option<String> {
    line.split_whitespace()
        .find(|s| {
            s.strip_prefix("https://")
                .and_then(|s| s.strip_suffix(".trycloudflare.com"))
                .is_some_and(|name| {
                    !name.is_empty()
                        && name.len() <= 63
                        && name
                            .bytes()
                            .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == b'-')
                })
        })
        .map(str::to_owned)
}
fn valid_dns(host: &str) -> bool {
    host.len() <= 253
        && host.contains('.')
        && !host.ends_with(".trycloudflare.com")
        && host.split('.').all(|s| {
            !s.is_empty()
                && s.len() <= 63
                && !s.starts_with('-')
                && !s.ends_with('-')
                && s.bytes()
                    .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == b'-')
        })
}
fn named(host: &str, id: &str) -> bool {
    valid_dns(host)
        && id.len() == 36
        && id.bytes().enumerate().all(|(i, c)| {
            if [8, 13, 18, 23].contains(&i) {
                c == b'-'
            } else {
                c.is_ascii_hexdigit()
            }
        })
}
fn clean(cmd: &mut Command) -> &mut Command {
    for (k, _) in env::vars_os() {
        if k.to_string_lossy().starts_with("DESQLO_") || k.to_string_lossy().starts_with("TUNNEL_")
        {
            cmd.env_remove(k);
        }
    }
    cmd.stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
}
struct Tunnel {
    process: Process,
    route: Route,
    url: String,
    quick: bool,
    uuid: String,
    active: bool,
}
impl Tunnel {
    fn open(folder: &Path, home: &Path, host: &str, id: &str) -> Result<Self> {
        let quick = host.is_empty() && id.is_empty();
        if !quick && !named(host, id) {
            return Err(
                "Enter a DNS hostname and tunnel UUID, or clear both for a Quick Tunnel.".into(),
            );
        }
        let route = Route::new().map_err(|e| e.to_string())?;
        let url = route.url().map_err(|e| e.to_string())?;
        let managed = home.join(".local/share/desqlo/connectors/cloudflared");
        let mut cmd = if private(&managed, false) {
            Command::new(managed)
        } else {
            let binary = env::split_paths(&env::var_os("PATH").unwrap_or_default())
                .filter(|p| p.is_absolute())
                .map(|p| p.join("cloudflared"))
                .find(|p| p.is_file())
                .ok_or("Install cloudflared and reopen Server.")?;
            Command::new(binary)
        };
        clean(&mut cmd)
            .env_clear()
            .env("HOME", home)
            .env("PATH", "/usr/bin:/bin")
            .arg("tunnel")
            .arg("--no-autoupdate")
            .stderr(Stdio::piped());
        if quick {
            if ["config.yml", "config.yaml"]
                .iter()
                .any(|f| home.join(".cloudflared").join(f).exists())
            {
                return Err("A Cloudflare config exists. Use a named tunnel.".into());
            }
            cmd.args(["--url", &url]);
        } else {
            let cred = home.join(format!(".cloudflared/{id}.json"));
            if !private(&cred, false) {
                return Err(
                    "Missing private ~/.cloudflared/<UUID>.json credentials (mode 600).".into(),
                );
            }
            let path = folder.join("panel-ingress.yml");
            let tmp = folder.join(format!(".ingress-{}", std::process::id()));
            let mut f = File::create_new(&tmp).map_err(|e| e.to_string())?;
            writeln!(f,"tunnel: {id}\ncredentials-file: {:?}\ningress:\n  - hostname: {host}\n    service: {url}\n  - service: http_status:404",cred).and_then(|_|fs::rename(tmp,&path)).map_err(|e|e.to_string())?;
            cmd.arg("--config").arg(path).args(["run", id]);
        }
        let mut process = Process(
            cmd.spawn()
                .map_err(|_| "Install cloudflared and reopen Server.")?,
        );
        let err = process.0.stderr.take().unwrap();
        let (tx, rx) = mpsc::channel();
        thread::spawn(move || {
            let mut sent = false;
            for line in BufReader::new(err).lines().map_while(io::Result::ok) {
                if sent {
                    continue;
                }
                if let Some(value) = if quick {
                    origin(&line)
                } else {
                    line.contains("Registered tunnel connection")
                        .then(String::new)
                } {
                    let _ = tx.send(value);
                    sent = true;
                }
            }
        });
        let found = rx
            .recv_timeout(Duration::from_secs(40))
            .map_err(|_| "No Cloudflare connection. Check network and tunnel credentials.")?;
        Ok(Self {
            process,
            route,
            url: if quick {
                found
            } else {
                format!("https://{host}")
            },
            quick,
            uuid: id.to_owned(),
            active: false,
        })
    }
}
#[derive(Clone, Copy, PartialEq)]
enum Certificate {
    Loaded,
    Retry,
    StorageError,
}
enum RouteEvent {
    Tls(Certificate),
    Relay(bool),
}
struct DirectHttps {
    relay: Option<anywhere::Relay>,
    dns: ddns::Proxy,
    certificate: Option<Certificate>,
    events: Option<mpsc::Receiver<RouteEvent>>,
    port: u16,
    cache: PathBuf,
}
impl DirectHttps {
    fn ready(&self) -> Result<()> {
        if let Some(relay) = &self.relay {
            if relay.connected != Some(true) {
                return Err(
                    "Waiting for your Desqlo relay. Check the network and relay service.".into(),
                );
            }
            if self.certificate != Some(Certificate::Loaded) {
                return Err(
                    "Waiting for HTTPS. Check certificate storage and public DNS on your relay."
                        .into(),
                );
            }
        }
        match self.certificate {
            Some(Certificate::Loaded) => Ok(()),
            Some(Certificate::StorageError) => Err("Check certificate storage permissions and restart Direct HTTPS.".into()),
            _ => Err("Wait for the certificate to load before opening the dashboard. Check DNS and TCP 443 forwarding if this persists.".into()),
        }
    }
}
struct Panel {
    home: PathBuf,
    folder: PathBuf,
    exe: PathBuf,
    bin: PathBuf,
    port: u16,
    server: Option<(Process, File)>,
    tunnel: Option<Tunnel>,
    proxy: Option<(ddns::Proxy, Route)>,
    direct: Option<DirectHttps>,
    message: String,
}
fn location(folder: &Path, name: &str) -> Option<PathBuf> {
    let path = folder.join(name);
    if !private(folder, true) || !private(&path, false) {
        return None;
    }
    let target = PathBuf::from(fs::read_to_string(path).ok()?.trim_end());
    target.is_absolute().then_some(target)
}
impl Panel {
    fn new() -> Self {
        let home = PathBuf::from(env::var_os("HOME").unwrap());
        let folder = home.join(".local/share/desqlo/quickstart");
        let exe = env::current_exe().unwrap();
        let bin = if cfg!(target_os = "macos") {
            exe.parent().unwrap().join("../Resources/bin")
        } else {
            exe.parent().unwrap().to_owned()
        };
        let port = fs::read_to_string(folder.join(
            if location(&folder, "gateway-location").is_some() {
                "gateway-port"
            } else {
                "ubuntu-pair"
            },
        ))
        .ok()
        .and_then(|s| s.lines().next()?.parse().ok())
        .filter(|v| *v >= 1024)
        .unwrap_or(8090);
        Self {
            home,
            folder,
            exe,
            bin,
            port,
            server: None,
            tunnel: None,
            proxy: None,
            direct: None,
            message: "Start the server to open your dashboard in a browser.".into(),
        }
    }
    fn db(&self) -> PathBuf {
        location(&self.folder, "gateway-location").unwrap_or_else(|| self.folder.join("gateway.db"))
    }
    fn lock(&self) -> Result<File> {
        if !private(&self.folder, true) || !private(&self.db(), false) {
            return Err("Create the local admin password in Account first.".into());
        }
        self.owner("server")
    }
    fn owner(&self, role: &str) -> Result<File> {
        mkdir(&self.folder)?;
        let path = self.folder.join(format!("{role}.control"));
        let mut file = OpenOptions::new()
            .read(true)
            .write(true)
            .create(true)
            .truncate(false)
            .mode(0o600)
            .custom_flags(if cfg!(target_os = "macos") {
                0x100
            } else {
                0x20000
            })
            .open(&path)
            .map_err(|e| e.to_string())?;
        if !private(&path, false) {
            return Err("Unsafe gateway control file.".into());
        }
        file.try_lock()
            .map_err(|_| "This process is owned by another launcher. Stop it there first.")?;
        let mut id = [0; 17];
        id[0] = b'L';
        use std::io::Read;
        File::open("/dev/urandom")
            .and_then(|mut r| r.read_exact(&mut id[1..]))
            .and_then(|_| file.set_len(0))
            .and_then(|_| file.write_all(&id))
            .map_err(|e| e.to_string())?;
        Ok(file)
    }
    fn start_direct(&mut self, host: &str, port: &str, token: &str) -> Result<String> {
        if self.server.is_some()
            || self.tunnel.is_some()
            || self.proxy.is_some()
            || self.direct.is_some()
        {
            return Err(
                "Stop the gateway and end other connectors before starting Direct HTTPS.".into(),
            );
        }
        let port = port
            .parse::<u16>()
            .ok()
            .filter(|p| *p >= 1024 && *p != self.port)
            .ok_or("Use a separate HTTPS port between 1024 and 65535.")?;
        let lock = self.lock()?;
        let cache = self.folder.join("acme");
        if !cache.is_absolute() {
            return Err("A private absolute certificate directory is required.".into());
        }
        mkdir(&cache)?;
        self.check_local_port()?;
        // Verify both requested sockets before publishing any public DNS update.
        let unavailable =
            |_| "HTTPS port is busy. Choose another port and update TCP 443 forwarding.";
        drop(TcpListener::bind(("127.0.0.1", port)).map_err(unavailable)?);
        #[cfg(not(test))]
        drop(TcpListener::bind(("0.0.0.0", port)).map_err(unavailable)?);
        let dns = ddns::Proxy::start(host, token)?;
        self.direct = Some(DirectHttps {
            relay: None,
            dns,
            port,
            cache,
            certificate: None,
            events: None,
        });
        if let Err(e) = self.start_locked(lock) {
            self.halt();
            return Err(if token.is_empty() {
                e
            } else {
                format!("{e} DuckDNS was updated. The DNS record remains.")
            });
        }
        Ok(format!(
            "HTTPS verification pending. Forward TCP 443 to this computer on port {port}. Check the dashboard from a different network before pairing. Never bypass certificate warnings."
        ))
    }
    // Only the proxy ingress is reachable through the configured reverse proxy.
    // Closing it must never leave a route to a subsequently started local gateway.
    fn start_https(&mut self, host: &str, port: &str, token: &str) -> Result<String> {
        if self.server.is_some()
            || self.tunnel.is_some()
            || self.proxy.is_some()
            || self.direct.is_some()
        {
            return Err("Stop the gateway and end any connector before starting HTTPS.".into());
        }
        let port = port
            .parse::<u16>()
            .ok()
            .filter(|p| *p >= 1024 && *p != self.port)
            .ok_or("Choose a separate proxy port from 1024 to 65535.".to_string())?;
        let lock = self.lock()?;
        let ingress = Route::on_port(port).map_err(|_| "Proxy port is in use.")?;
        drop(TcpListener::bind(("127.0.0.1", self.port)).map_err(|_| "Gateway port is in use.")?);
        let proxy = ddns::Proxy::start(host, token)?;
        // A reverse proxy configuration can outlive this app, even across reboots.
        // Keep its upstream out of the local gateway's selectable ports.
        write(
            &self.folder.join(format!("proxy-port-{port}")),
            b"reserved\n",
            true,
        )?;
        self.proxy = Some((proxy, ingress));
        if let Err(e) = self.start_locked(lock) {
            self.halt();
            return Err(e);
        }
        Ok(format!(
            "Forward HTTPS and WebSockets to 127.0.0.1:{port} with your TLS proxy. Verify the public URL before pairing."
        ))
    }
    fn start(&mut self) -> Result<()> {
        if self.server.is_some() {
            return Ok(());
        }
        self.start_locked(self.lock()?)
    }
    fn check_local_port(&self) -> Result<()> {
        if self
            .folder
            .join(format!("proxy-port-{}", self.port))
            .try_exists()
            .map_err(|_| "Cannot verify port ownership.")?
        {
            return Err(
                "This port is reserved for a reverse proxy. Choose another local port.".into(),
            );
        }
        drop(
            TcpListener::bind(("127.0.0.1", self.port))
                .map_err(|_| "Gateway port is already in use.")?,
        );
        Ok(())
    }
    fn start_locked(&mut self, lock: File) -> Result<()> {
        self.check_local_port()?;
        let local = format!("127.0.0.1:{}", self.port);
        let url = self
            .tunnel
            .as_ref()
            .map(|t| t.url.clone())
            .or_else(|| self.proxy.as_ref().map(|(p, _)| p.url.clone()))
            .or_else(|| self.direct.as_ref().map(|d| d.dns.url.clone()))
            .unwrap_or_else(|| format!("http://localhost:{}", self.port));
        let mut cmd = Command::new(self.bin.join("desqlo-server"));
        cmd.arg("--db").arg(self.db()).arg("serve");
        if let Some(direct) = &self.direct {
            let addr = if let Some(relay) = &direct.relay {
                cmd.arg("--relay-file").arg(&relay.file);
                "127.0.0.1"
            } else {
                "0.0.0.0"
            };
            cmd.arg("--direct-https")
                .arg(format!("{addr}:{}", direct.port))
                .arg("--acme-cache")
                .arg(&direct.cache);
        }
        let mut proc = Process(
            clean(&mut cmd)
                .args([
                    "--listen",
                    &local,
                    "--rp-id",
                    url.strip_prefix("https://").unwrap_or("localhost"),
                    "--rp-origin",
                    &url,
                ])
                .env("DESQLO_REQUIRE_STEPUP", "true")
                .stdout(Stdio::piped())
                .spawn()
                .map_err(|e| e.to_string())?,
        );
        let (notify, events) = mpsc::channel();
        if let Some(direct) = &mut self.direct {
            direct.events = Some(events);
        }
        let stdout = proc.0.stdout.take().unwrap();
        let (tx, rx) = mpsc::channel();
        thread::spawn(move || {
            for line in BufReader::new(stdout).lines().map_while(io::Result::ok) {
                if line.starts_with("desqlo-server listening on ") {
                    let _ = tx.send(());
                } else if line == "desqlo-relay connected" || line == "desqlo-relay reconnecting" {
                    let _ = notify.send(RouteEvent::Relay(line == "desqlo-relay connected"));
                } else if line == "desqlo-https certificate-loaded" {
                    let _ = notify.send(RouteEvent::Tls(Certificate::Loaded));
                } else if line == "desqlo-https cache-error" {
                    let _ = notify.send(RouteEvent::Tls(Certificate::StorageError));
                } else if line == "desqlo-https certificate-error" {
                    let _ = notify.send(RouteEvent::Tls(Certificate::Retry));
                }
            }
        });
        rx.recv_timeout(Duration::from_secs(12))
            .map_err(|_| "Gateway failed to start. Check the database and port.")?;
        self.server = Some((proc, lock));
        Ok(())
    }
    fn halt(&mut self) {
        if let Some((proxy, ingress)) = self.proxy.take() {
            drop(ingress);
            drop(proxy);
        }
        if let Some(t) = &mut self.tunnel {
            t.active = false;
            t.route.close();
        }
        self.server = None;
        self.direct = None;
    }
    fn share(&mut self, host: &str, id: &str, restart: bool) -> Result<()> {
        if self.tunnel.as_ref().is_some_and(|t| {
            t.uuid != id
                || (t.quick && !host.is_empty())
                || (!t.quick && t.url != format!("https://{host}"))
        }) {
            return Err(
                "Stop the named tunnel or end the Quick test before changing hostname.".into(),
            );
        }
        if self.tunnel.as_ref().is_some_and(|t| !t.quick && restart) {
            self.halt();
            self.tunnel = None;
        }
        if self.tunnel.is_none() {
            if self.server.is_none() {
                drop(self.lock()?);
            }
            let t = Tunnel::open(&self.folder, &self.home, host, id)?;
            self.halt();
            self.tunnel = Some(t);
        }
        if restart {
            self.halt();
        }
        self.start()?;
        let t = self.tunnel.as_mut().unwrap();
        t.active = true;
        if !t.quick {
            let tmp = self
                .folder
                .join(format!("named-{}.tmp", std::process::id()));
            File::create_new(&tmp)
                .and_then(|mut f| writeln!(f, "{host}\n{id}"))
                .and_then(|_| fs::rename(tmp, self.folder.join("named-tunnel")))
                .map_err(|_| "Running, but could not save the named tunnel.")?;
        }
        Ok(())
    }
    fn reset(&self, password: &str, confirm: &str) -> Result<()> {
        if password != confirm {
            return Err("Passwords did not match.".into());
        }
        if password.chars().count() < 12 || password.contains(['\r', '\n', '\0']) {
            return Err("Use at least 12 characters on one line.".into());
        }
        let _guard = self.lock()?;
        drop(
            TcpListener::bind(("127.0.0.1", self.port))
                .map_err(|_| "Stop the running gateway first.")?,
        );
        input(
            clean(&mut Command::new(self.bin.join("desqlo-server")))
                .arg("--db")
                .arg(self.db())
                .arg("reset-admin"),
            password,
        )?;
        Ok(())
    }
    fn action(&mut self, action: i32, a: &str, b: &str) -> Result<&'static str> {
        if (self.proxy.is_some() || self.direct.is_some()) && matches!(action, 1 | 3..=6) {
            return Err("Stop the active HTTPS gateway first.".into());
        }
        match action {
            15 => {
                if self.direct.as_ref().is_some_and(|d| d.relay.is_some()) {
                    self.halt();
                    return Ok("Anywhere stopped. Your saved relay and pairing are unchanged.");
                }
                if self.direct.is_none() {
                    return Err("No Direct HTTPS gateway is running here.".into());
                }
                self.halt();
                Ok(
                    "Direct HTTPS stopped. Remove the router forwarding rule if no longer needed. DNS records remain.",
                )
            }
            1 => {
                self.start()?;
                Ok("Ready. Open the dashboard to see your computers.")
            }
            2 => {
                self.halt();
                Ok("Server stopped. Your paired computers are saved.")
            }
            3 | 5 => {
                self.share(a, b, action == 5)?;
                Ok(if self.tunnel.as_ref().is_some_and(|t| t.quick) {
                    "Quick URL assigned. Open the dashboard to verify access. If DNS fails or Cloudflare shows 1016, keep Server open and retry in a few minutes. Ending the test changes the URL."
                } else {
                    "Connector started. Open the dashboard to verify access before pairing."
                })
            }
            4 => {
                if let Some(t) = &mut self.tunnel {
                    t.active = false;
                    t.route.close();
                    if t.quick {
                        return Ok(
                            "Sharing stopped. Quick connector retained to preserve the URL.",
                        );
                    }
                    self.tunnel = None;
                }
                Ok("Tunnel stopped. Named hostname saved.")
            }
            6 => {
                self.halt();
                self.tunnel = None;
                Ok("Connector closed. A new Quick Tunnel gets a different URL.")
            }
            7 => {
                self.reset(a, b)?;
                Ok("Password reset. Sign in again. Device and MFA pairing preserved.")
            }
            8 => {
                if let Some(d) = &self.direct {
                    d.ready()?;
                }
                let arg = self
                    .tunnel
                    .as_ref()
                    .filter(|t| t.active)
                    .map(|t| t.url.clone())
                    .or_else(|| self.proxy.as_ref().map(|(p, _)| p.url.clone()))
                    .or_else(|| self.direct.as_ref().map(|d| d.dns.url.clone()))
                    .unwrap_or_else(|| format!("http://localhost:{}", self.port));
                if self.server.is_none() {
                    return Err("Start this server first.".into());
                }
                let opener = if cfg!(target_os = "macos") {
                    "/usr/bin/open"
                } else {
                    "xdg-open"
                };
                launch_browser(Command::new(opener).arg(arg))
            }
            _ => Err("Unknown command".into()),
        }
    }
    fn tick(&mut self) {
        use std::os::unix::fs::FileExt;
        if let Some((process, control)) = &mut self.server {
            let mut data = [0; 34];
            if process.0.try_wait().ok().flatten().is_some()
                || (control.read_at(&mut data, 0).ok() == Some(34) && data[..17] == data[17..])
            {
                self.halt();
                self.message = "Server stopped. Sharing disabled.".into();
            }
        }
        if self
            .direct
            .as_ref()
            .and_then(|d| d.relay.as_ref())
            .is_some_and(anywhere::Relay::expired)
        {
            self.halt();
            self.message="Relay authentication timed out. Sharing stopped and the previous setup was preserved.".into();
            return;
        }
        if let Some(direct) = &mut self.direct
            && let Some(events) = &direct.events
        {
            for event in events.try_iter() {
                let event = match event {
                    RouteEvent::Tls(event) => event,
                    RouteEvent::Relay(up) => {
                        if let Some(relay) = &mut direct.relay {
                            if up && relay.authenticated().is_err() {
                                self.halt();
                                self.message =
                                    "Unable to save the relay file. Sharing stopped.".into();
                                return;
                            }
                            relay.connected = Some(up);
                            self.message=if !up {"Relay disconnected. Retrying automatically. Check your network and relay setup."}
                            else if direct.certificate==Some(Certificate::Loaded) {"Anywhere ready. Scan Dashboard QR to connect."}
                            else {"Relay connected. Waiting for HTTPS."}.into();
                        }
                        continue;
                    }
                };
                if direct.certificate == Some(Certificate::StorageError)
                    || direct.certificate == Some(event)
                {
                    continue;
                }
                direct.certificate = Some(event);
                self.message = match event {
                    Certificate::Loaded if direct.relay.is_some()=>if direct.relay.as_ref().is_some_and(|r|r.connected==Some(true)){"Anywhere ready. Scan Dashboard QR to connect."}else{"Waiting for your relay."},
                    Certificate::Retry if direct.relay.is_some()=>"Certificate request failed. Check DNS and public TCP 443 on the relay. Server will retry.",
                    Certificate::Loaded => "Certificate loaded. Choose Dashboard QR and verify from another network before pairing.",
                    Certificate::Retry => "Certificate request failed. Check the DNS address and TCP 443 forwarding. Server will retry.",
                    Certificate::StorageError => "Cannot save the certificate or account. Check disk space and private cache permissions, then restart Direct HTTPS.",
                }.into();
            }
        }
        if let Some((_, route)) = &mut self.proxy {
            route.tick(self.server.as_ref().map(|_| self.port));
        }
        if let Some(t) = &mut self.tunnel {
            if t.process.0.try_wait().ok().flatten().is_some() {
                self.tunnel = None;
                self.message =
                    "Connector exited. Check Cloudflare. Quick URLs cannot be recovered.".into();
            } else {
                t.route.tick(t.active.then_some(self.port));
            }
        }
    }
    fn snapshot(&self) -> [String; 3] {
        let state = if self.server.is_some() {
            "Running"
        } else {
            "Stopped"
        };
        let share = match &self.tunnel {
            Some(t) if t.active => "Forwarding",
            Some(_) => "Paused",
            None => match &self.direct {
                Some(d) if d.relay.as_ref().is_some_and(|r| r.connected == Some(false)) => {
                    "Relay retry"
                }
                Some(d) if d.relay.as_ref().is_some_and(|r| r.connected.is_none()) => {
                    "Connecting relay"
                }
                Some(d) if d.relay.is_some() && d.certificate == Some(Certificate::Loaded) => {
                    "Anywhere"
                }
                Some(d) if d.dns.refresh_failed() => "Direct · DNS retry",
                Some(d) => match d.certificate {
                    None => "Requesting TLS",
                    Some(Certificate::Retry) => "TLS retry",
                    Some(Certificate::StorageError) => "Check TLS storage",
                    Some(Certificate::Loaded) => "Direct HTTPS",
                },
                None => self.proxy.as_ref().map_or("Off", |(p, _)| p.status()),
            },
        };
        [
            format!(
                "Server   {state}    •    Port {}    •    Route   {share}",
                self.port
            ),
            self.tunnel
                .as_ref()
                .map(|t| t.url.clone())
                .or_else(|| self.proxy.as_ref().map(|(p, _)| p.url.clone()))
                .or_else(|| self.direct.as_ref().map(|d| d.dns.url.clone()))
                .unwrap_or_else(|| format!("http://localhost:{}", self.port)),
            self.message.clone(),
        ]
    }
}
mod ui;
#[cfg(not(test))]
fn main() {
    unsafe {
        umask(0o077);
        // Finder does not load the shell's Homebrew paths. Set this before creating threads.
        let old = env::var_os("PATH").unwrap_or_default();
        let mut paths: Vec<_> = env::split_paths(&old).filter(|p| p.is_absolute()).collect();
        if let Some(home) = env::var_os("HOME") {
            paths.push(PathBuf::from(home).join(".local/bin"));
        }
        if cfg!(target_os = "macos") {
            paths.extend([
                PathBuf::from("/opt/homebrew/bin"),
                PathBuf::from("/usr/local/bin"),
            ]);
        }
        env::set_var("PATH", env::join_paths(paths).unwrap());
    }
    if unsafe { getuid() } == 0 {
        eprintln!("Run as a regular user.");
        std::process::exit(1);
    }
    let mut panel = Panel::new();
    let args: Vec<_> = env::args().skip(1).collect();
    let result = match args.first().map(String::as_str) {
        Some("--web-session") => tools::session(&panel.home),
        Some("--bootstrap") => desktop::bootstrap(&mut panel, &args[1..]),
        Some("--workspace") => workspace::run(&panel, &args[1..]),
        Some("--configured" | "--freehand" | "--opencode" | "--codex" | "--antigravity-export") => {
            tools::review(&panel.home, &args)
        }
        _ => {
            ui::run(panel);
            Ok(())
        }
    };
    if let Err(e) = result {
        eprintln!("{e}");
        std::process::exit(1)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::net::TcpStream;

    #[test]
    fn browser_lifetime_does_not_block_gateway_controls() {
        let mut missing = Command::new("/dev/null/no-opener");
        assert!(launch_browser(&mut missing).is_err());
        let start = std::time::Instant::now();
        let mut slow = Command::new("/bin/sleep");
        slow.arg("2");
        assert_eq!(
            launch_browser(&mut slow).unwrap(),
            "Dashboard sent to your browser."
        );
        assert!(start.elapsed() < Duration::from_secs(1));
    }

    #[test]
    fn strict_cloudflare_identifiers() {
        let id = "de11aaaa-5555-4444-aaaa-bbbbbbbbbbbb";
        assert!(named("access.example.org", id));
        for invalid in [
            "single",
            "bad.example\nroute: 1",
            "-bad.example",
            "bad.example:443",
            "x.trycloudflare.com",
        ] {
            assert!(!named(invalid, id));
        }
        assert!(!named("access.example.org", "../../escape"));
        assert_eq!(
            origin("| https://unit-test.trycloudflare.com |").unwrap(),
            "https://unit-test.trycloudflare.com"
        );
        assert!(origin("https://unit-test.trycloudflare.com.example").is_none());
    }

    #[test]
    fn pause_disconnects_streams_and_refuses_new_traffic() {
        use std::io::Read;
        let receiver = TcpListener::bind(("127.0.0.1", 0)).unwrap();
        let mut route = Route::new().unwrap();
        let port = receiver.local_addr().unwrap().port();
        let url = route.url().unwrap();
        let connect = || {
            let stream = TcpStream::connect(&url[7..]).unwrap();
            stream
                .set_read_timeout(Some(Duration::from_secs(2)))
                .unwrap();
            stream
        };
        let mut incoming = connect();
        route.tick(Some(port));
        let (mut service, _) = receiver.accept().unwrap();
        service.write_all(b"test").unwrap();
        let mut buf = [0; 4];
        incoming.read_exact(&mut buf).unwrap();
        assert_eq!(&buf, b"test");
        route.close();
        assert_eq!(incoming.read(&mut buf).unwrap(), 0);
        let mut refused = connect();
        route.tick(None);
        assert_eq!(refused.read(&mut buf).unwrap(), 0);
        receiver.set_nonblocking(true).unwrap();
        assert!(receiver.accept().is_err());
        let _client = connect();
        route.tick(Some(port));
        assert!(receiver.accept().is_ok());
    }

    // Run only through the disposable fixture in verify.py.
    #[test]
    #[ignore]
    fn lifecycle_fixture() {
        assert_eq!(env::var("DESQLO_PANEL_FIXTURE").unwrap(), "isolated");
        unsafe {
            umask(0o077);
        }
        let mut p = Panel::new();
        p.bin = p.home.join("bin");
        let cfg = config(&p.home);
        let marker = p.folder.join("ubuntu-pair");
        let args = ["Lab".to_owned(), String::new(), String::new()];
        let mut app = desktop::App::new(p, false);
        assert!(app.act(8, &args).is_err());
        assert!(app.panel.server.is_none());
        assert!(app.act(45, &args).is_err()); // stale marker, no config
        assert!(!cfg.exists());
        fs::remove_file(&marker).unwrap();
        // A rejected port edit must not leak into a later one-click share.
        let previous = app.panel.port;
        let mut occupied = TcpListener::bind(("127.0.0.1", 0)).unwrap();
        if occupied.local_addr().unwrap().port() == previous {
            occupied = TcpListener::bind(("127.0.0.1", 0)).unwrap();
        }
        let port = occupied.local_addr().unwrap().port();
        let edit = [port.to_string(), String::new(), String::new()];
        assert_eq!(
            app.act(1, &edit).unwrap_err(),
            "Gateway port is already in use."
        );
        assert_eq!(app.panel.port, previous);
        assert!(app.panel.server.is_none());
        drop(occupied);
        let other = app.panel.owner("agent").unwrap();
        assert!(app.act(45, &args).is_err());
        drop(other);
        app.act(45, &args).unwrap();
        for _ in 0..100 {
            if app.panel.home.join("observer").exists() {
                break;
            }
            thread::sleep(Duration::from_millis(20));
        }
        assert!(app.panel.home.join("observer").exists());
        assert!(app.snapshot()[0].contains("Sharing view only"));
        assert!(app.act(10, &args).is_err());
        assert!(app.act(23, &args).is_err());
        let enrolled = fs::read(&cfg).unwrap();
        app.act(46, &args).unwrap();
        assert!(app.panel.server.is_some());
        app.act(45, &args).unwrap();
        assert_eq!(fs::read(&cfg).unwrap(), enrolled);
        app.act(2, &args).unwrap();
        assert!(!app.snapshot()[0].contains("Sharing view only"));
        let settings = [
            String::new(),
            app.panel.home.display().to_string(),
            String::new(),
            "codex".into(),
            String::new(),
        ];
        assert!(app.act(48, &settings).is_err());
        let pin = app
            .panel
            .home
            .join(".local/share/desqlo/operator/browser.json");
        write(&pin, b"fixture", false).unwrap();
        app.act(48, &settings).unwrap();
        assert!(app.act(25, &settings).is_err());
        for _ in 0..100 {
            if app.panel.home.join("paired").exists() {
                break;
            }
            thread::sleep(Duration::from_millis(20));
        }
        assert!(app.panel.home.join("paired").exists());
        assert!(app.snapshot()[0].contains("MFA required"));
        app.act(27, &args).unwrap();
        assert!(!pin.exists());
        app.act(2, &args).unwrap();
        let direct = [
            "desk.example.org".to_owned(),
            env::var("FIXTURE_TLS_PORT").unwrap(),
            String::new(),
        ];
        assert!(app.act(55, &args).is_err());
        assert!(
            app.panel
                .start_direct("desk.example.org", &app.panel.port.to_string(), "")
                .is_err()
        );
        let busy = TcpListener::bind(("127.0.0.1", 0)).unwrap();
        let port = busy.local_addr().unwrap().port().to_string();
        assert!(
            app.panel
                .start_direct("desk.example.org", &port, "")
                .unwrap_err()
                .contains("HTTPS port is busy")
        );
        drop(busy);
        let lock = app.panel.owner("agent").unwrap();
        assert!(app.act(55, &direct).is_err());
        assert!(!app.panel.home.join("direct-start").exists());
        drop(lock);
        app.act(14, &direct).unwrap();
        assert!(app.panel.direct.is_some());
        assert!(app.act(17, &args).is_err());
        assert!(app.act(8, &args).is_err());
        app.tick();
        assert!(app.snapshot()[0].contains("Direct HTTPS"));
        assert!(app.snapshot()[2].contains("Certificate loaded"));
        assert!(!app.snapshot()[0].contains("Sharing view only"));
        assert!(app.act(3, &args).is_err());
        assert!(app.act(55, &direct).is_err());
        assert!(app.act(51, &direct).is_err());
        assert!(app.act(17, &args).is_ok());
        assert_eq!(app.qr.take().unwrap().0, "https://desk.example.org");
        app.act(15, &args).unwrap();
        app.act(55, &direct).unwrap();
        assert!(app.qr.is_none());
        app.tick();
        app.act(17, &args).unwrap();
        assert_eq!(app.qr.take().unwrap().0, "https://desk.example.org");
        assert!(app.snapshot()[0].contains("Sharing view only"));
        assert_eq!(fs::read(&cfg).unwrap(), enrolled);
        app.act(15, &args).unwrap();
        assert!(app.panel.server.is_none() && app.panel.tunnel.is_none());

        let import = app.panel.home.join("setup.json");
        let relay_args = [
            import.to_string_lossy().into_owned(),
            String::new(),
            String::new(),
        ];
        let reuse = [String::new(), String::new(), String::new()];
        let token = data_encoding::BASE64.encode(&[11; 32]);
        let fixture = serde_json::json!({"version":1,"port":9443,"host":"desk.example.org","certificate":data_encoding::BASE64.encode(&[48;128]),"token":token});
        assert!(app.act(56, &reuse).is_err());
        write(&import, b"invalid", false).unwrap();
        assert!(app.act(56, &relay_args).is_err());
        write(&import, fixture.to_string().as_bytes(), true).unwrap();
        use std::os::unix::fs::PermissionsExt;
        fs::set_permissions(&import, fs::Permissions::from_mode(0o644)).unwrap();
        assert!(app.act(56, &relay_args).is_err());
        fs::set_permissions(&import, fs::Permissions::from_mode(0o600)).unwrap();
        let fail = app.panel.home.join("relay-fail");
        fs::write(&fail, "").unwrap();
        assert!(app.act(56, &relay_args).is_err());
        assert!(!app.panel.has_relay());
        fs::remove_file(fail).unwrap();
        app.act(56, &relay_args).unwrap();
        assert!(!app.panel.has_relay());
        assert!(app.act(17, &reuse).is_err());
        app.tick();
        assert!(app.panel.has_relay());
        assert!(app.snapshot()[0].contains("Anywhere"));
        assert!(app.snapshot()[0].contains("Sharing view only"));
        assert!(!app.snapshot().join("").contains(&token));
        app.act(17, &reuse).unwrap();
        assert_eq!(app.qr.take().unwrap().0, "https://desk.example.org");
        assert!(app.act(58, &reuse).is_err());
        app.act(15, &reuse).unwrap();
        let saved = app.panel.folder.join("relay.json");
        let original = fs::read(&saved).unwrap();
        fs::write(app.panel.home.join("relay-offline"), "").unwrap();
        let mut replacement = fixture.clone();
        replacement["port"] = serde_json::json!(9444);
        write(&import, replacement.to_string().as_bytes(), true).unwrap();
        for timeout in [false, true] {
            app.act(56, &relay_args).unwrap();
            app.tick();
            assert_eq!(fs::read(&saved).unwrap(), original);
            let relay = app.panel.direct.as_mut().unwrap().relay.as_mut().unwrap();
            let stage = relay.file.clone();
            assert!(private(&stage, false));
            if timeout {
                relay.deadline = Some(std::time::Instant::now());
                app.tick();
                assert!(app.snapshot()[2].contains("timed out"));
            } else {
                app.act(15, &reuse).unwrap();
            }
            assert!(app.panel.server.is_none() && !app.snapshot()[0].contains("Sharing view only"));
            assert!(!stage.exists());
            assert_eq!(fs::read(&saved).unwrap(), original);
        }
        fs::remove_file(import).unwrap();
        app.act(57, &reuse).unwrap();
        app.tick();
        assert!(app.snapshot()[0].contains("Relay retry"));
        assert!(app.act(17, &reuse).is_err());
        assert!(app.act(8, &reuse).is_err());
        app.act(15, &reuse).unwrap();
        app.act(58, &reuse).unwrap();
        assert!(!app.panel.has_relay());
        assert_eq!(fs::read(&cfg).unwrap(), enrolled);
        fs::write(app.panel.home.join("cache-error"), "").unwrap();
        app.act(14, &direct).unwrap();
        app.tick();
        assert!(app.snapshot()[0].contains("Check TLS storage"));
        assert!(app.act(17, &args).is_err());
        app.act(15, &args).unwrap();
        fs::remove_file(app.panel.home.join("direct-start")).unwrap();
        let remote = br#"{"server_url":"https://other.example.org"}"#;
        fs::write(&cfg, remote).unwrap();
        assert!(app.act(45, &args).is_err());
        assert!(app.act(55, &direct).is_err());
        assert!(app.panel.direct.is_none());
        assert!(!app.panel.home.join("direct-start").exists());
        assert!(app.panel.server.is_none() && app.panel.tunnel.is_none());
        assert_eq!(fs::read(&cfg).unwrap(), remote);
        let mut p = app.panel;
        let run = |p: &mut Panel, n| p.action(n, "", "").unwrap();
        run(&mut p, 1);
        assert!(
            p.reset("synthetic-new-admin", "synthetic-new-admin")
                .is_err()
        );
        run(&mut p, 3);
        let quick = p.tunnel.as_ref().unwrap().process.0.id();
        run(&mut p, 4);
        assert!(!p.tunnel.as_ref().unwrap().active);
        run(&mut p, 3);
        run(&mut p, 5);
        assert_eq!(p.tunnel.as_ref().unwrap().process.0.id(), quick);
        assert_eq!(
            p.tunnel.as_ref().unwrap().url,
            "https://fixture.trycloudflare.com"
        );
        run(&mut p, 6);
        let host = "desk.example.org";
        let id = "de11aaaa-5555-4444-aaaa-bbbbbbbbbbbb";
        p.action(3, host, id).unwrap();
        let pid = p.tunnel.as_ref().unwrap().process.0.id();
        p.action(5, host, id).unwrap();
        assert_ne!(pid, p.tunnel.as_ref().unwrap().process.0.id());
        assert_eq!(p.tunnel.as_ref().unwrap().url, "https://desk.example.org");
        run(&mut p, 4);
        assert!(p.tunnel.is_none());
        run(&mut p, 2);
        let ingress = TcpListener::bind(("127.0.0.1", 0)).unwrap();
        let port = ingress.local_addr().unwrap().port();
        assert!(p.start_https(host, &port.to_string(), "").is_err());
        drop(ingress);
        assert!(p.start_https(host, &p.port.to_string(), "").is_err());
        p.start_https(host, &port.to_string(), "").unwrap();
        assert_eq!(p.snapshot()[1], "https://desk.example.org");
        assert!(p.action(3, "", "").is_err() && p.start_direct(host, "8443", "").is_err());
        let mut conn = TcpStream::connect(("127.0.0.1", port)).unwrap();
        conn.set_read_timeout(Some(Duration::from_secs(3))).unwrap();
        conn.write_all(b"GET / HTTP/1.1\r\nHost: desk.example.org\r\nConnection: close\r\n\r\n")
            .unwrap();
        p.tick();
        let mut status = [0; 12];
        std::io::Read::read_exact(&mut conn, &mut status).unwrap();
        assert_eq!(&status, b"HTTP/1.1 200");
        run(&mut p, 2);
        assert!(p.proxy.is_none());
        let original = p.port;
        p.port = port;
        assert!(p.start().is_err());
        p.port = original;
        run(&mut p, 1);
        assert!(TcpStream::connect(("127.0.0.1", port)).is_err());
        run(&mut p, 2);
        assert!(p.reset("tiny", "tiny").is_err());
        assert!(p.reset("synthetic-new-admin", "other").is_err());
        p.reset("synthetic-new-admin", "synthetic-new-admin")
            .unwrap();
        run(&mut p, 1);
        run(&mut p, 2);
    }
}
