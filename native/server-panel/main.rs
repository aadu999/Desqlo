//! Local-only native Server control. No management listener or remote commands.
mod route;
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
fn named(host: &str, id: &str) -> bool {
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
struct Panel {
    home: PathBuf,
    folder: PathBuf,
    exe: PathBuf,
    bin: PathBuf,
    port: u16,
    server: Option<(Process, File)>,
    tunnel: Option<Tunnel>,
    message: String,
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
        let port = fs::read_to_string(folder.join("ubuntu-pair"))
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
            message: "Local access only. Start a tunnel to share this gateway.".into(),
        }
    }
    fn lock(&self) -> Result<File> {
        if !private(&self.folder, true) || !private(&self.folder.join("gateway.db"), false) {
            return Err("Use Advanced setup to initialize a private gateway first.".into());
        }
        let path = self.folder.join("server.control");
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
            .map_err(|_| "Stop the other Server or installer before continuing.")?;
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
    fn start(&mut self) -> Result<()> {
        if self.server.is_some() {
            return Ok(());
        }
        let lock = self.lock()?;
        let local = format!("127.0.0.1:{}", self.port);
        drop(TcpListener::bind(&local).map_err(|_| "Gateway port is already in use.")?);
        let url = self
            .tunnel
            .as_ref()
            .map(|t| t.url.clone())
            .unwrap_or_else(|| format!("http://localhost:{}", self.port));
        let mut cmd = Command::new(self.bin.join("desqlo-server"));
        let mut proc = Process(
            clean(&mut cmd)
                .arg("--db")
                .arg(self.folder.join("gateway.db"))
                .args([
                    "serve",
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
        let stdout = proc.0.stdout.take().unwrap();
        let (tx, rx) = mpsc::channel();
        thread::spawn(move || {
            for line in BufReader::new(stdout).lines().map_while(io::Result::ok) {
                if line.starts_with("desqlo-server listening on ") {
                    let _ = tx.send(());
                }
            }
        });
        rx.recv_timeout(Duration::from_secs(12))
            .map_err(|_| "Gateway failed to start. Check the database and port.")?;
        self.server = Some((proc, lock));
        Ok(())
    }
    fn halt(&mut self) {
        if let Some(t) = &mut self.tunnel {
            t.active = false;
            t.route.close();
        }
        self.server = None;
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
        let mut child = clean(&mut Command::new("python3"))
            .args(["-I", "-B", "-c", include_str!("reset.py")])
            .arg(self.bin.join("desqlo-server"))
            .arg(self.folder.join("gateway.db"))
            .stdin(Stdio::piped())
            .spawn()
            .map_err(|_| "Python 3 is required for offline reset.")?;
        child
            .stdin
            .take()
            .unwrap()
            .write_all(password.as_bytes())
            .map_err(|e| e.to_string())?;
        if !child.wait().is_ok_and(|s| s.success()) {
            return Err("Password reset failed. Check the local database.".into());
        }
        Ok(())
    }
    fn action(&mut self, action: i32, a: &str, b: &str) -> Result<&'static str> {
        match action {
            1 => {
                self.start()?;
                Ok("Server running on loopback.")
            }
            2 => {
                self.halt();
                Ok("Server stopped. Enrollment saved.")
            }
            3 | 5 => {
                self.share(a, b, action == 5)?;
                Ok("Shared over HTTPS. Sign in and use Unlock control for MFA.")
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
                let arg = self
                    .tunnel
                    .as_ref()
                    .filter(|t| t.active)
                    .map(|t| t.url.clone())
                    .unwrap_or_else(|| format!("http://localhost:{}", self.port));
                if self.server.is_none() {
                    return Err("Start this server first.".into());
                }
                Command::new(if cfg!(target_os = "macos") {
                    "/usr/bin/open"
                } else {
                    "xdg-open"
                })
                .arg(arg)
                .spawn()
                .map_err(|e| e.to_string())?
                .wait()
                .ok();
                Ok("Dashboard opened.")
            }
            9 => {
                let mut c = if cfg!(target_os = "macos") {
                    let mut c = Command::new("/bin/sh");
                    c.current_dir(self.bin.parent().unwrap())
                        .arg("./start-wizard.sh");
                    c
                } else {
                    Command::new("python3")
                };
                if !cfg!(target_os = "macos") {
                    c.args(["-B", "-E", "-s"])
                        .arg(self.bin.join("../lib/desqlo-server-ui/setup_wizard.py"))
                        .args(["--native-frame", "--page", "Server", "--bin-dir"])
                        .arg(&self.bin);
                }
                let mut child = c.spawn().map_err(|e| e.to_string())?;
                thread::spawn(move || {
                    let _ = child.wait();
                });
                Ok("Advanced setup opened.")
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
            Some(t) if t.active => "Shared",
            Some(_) => "Paused",
            None => "Off",
        };
        [
            format!(
                "Server   {state}    •    Port {}    •    Tunnel   {share}",
                self.port
            ),
            self.tunnel
                .as_ref()
                .map(|t| t.url.clone())
                .unwrap_or_else(|| format!("http://localhost:{}", self.port)),
            self.message.clone(),
        ]
    }
}
#[cfg(not(test))]
mod ui;
#[cfg(not(test))]
fn main() {
    unsafe {
        umask(0o077);
        // Finder does not load the shell's Homebrew paths. Set this before creating threads.
        if cfg!(target_os = "macos") {
            let path = env::var("PATH").unwrap_or_default();
            env::set_var("PATH", format!("/opt/homebrew/bin:/usr/local/bin:{path}"));
        }
    }
    if unsafe { getuid() } == 0 {
        eprintln!("Run as a regular user.");
        return;
    }
    ui::run(Panel::new())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::net::TcpStream;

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
        assert!(p.reset("tiny", "tiny").is_err());
        assert!(p.reset("synthetic-new-admin", "other").is_err());
        p.reset("synthetic-new-admin", "synthetic-new-admin")
            .unwrap();
        run(&mut p, 1);
        run(&mut p, 2);
    }
}
