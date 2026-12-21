//! Optional DuckDNS A record refresh for direct HTTPS and reverse proxy gateways.
use std::{
    io::{Read, Write},
    process::{Command, Stdio},
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
        mpsc,
    },
    thread,
    time::Duration,
};

const REFRESH: Duration = Duration::from_secs(300);
const FAILED: &str =
    "DuckDNS update failed. Check the hostname, token, IPv4 connectivity and /usr/bin/curl.";

pub struct Proxy {
    pub url: String,
    updater: Option<Updater>,
}

struct Updater {
    stop: mpsc::Sender<()>,
    worker: Option<thread::JoinHandle<()>>,
    healthy: Arc<AtomicBool>,
}

impl Drop for Updater {
    fn drop(&mut self) {
        let _ = self.stop.send(());
        if let Some(worker) = self.worker.take() {
            let _ = worker.join();
        }
    }
}

impl Proxy {
    pub fn start(host: &str, token: &str) -> Result<Self, String> {
        Self::start_with(host, token, REFRESH, update)
    }

    fn start_with(
        host: &str,
        token: &str,
        interval: Duration,
        mut send: impl FnMut(&str) -> bool + Send + 'static,
    ) -> Result<Self, String> {
        let suffix = host.rsplit('.').next().unwrap_or_default();
        if !super::valid_dns(host)
            || suffix.len() < 2
            || !suffix.bytes().all(|c| c.is_ascii_lowercase())
            || suffix == "localhost"
        {
            return Err("Enter a lowercase DNS hostname without a scheme, path or port.".into());
        }
        let url = format!("https://{host}");
        if token.is_empty() {
            return Ok(Self { url, updater: None });
        }
        let label = host
            .strip_suffix(".duckdns.org")
            .filter(|s| !s.contains('.'))
            .ok_or("A DuckDNS token requires a hostname like desk.duckdns.org.")?;
        if !(8..=128).contains(&token.len())
            || !token
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || b == b'-')
        {
            return Err("Check the DuckDNS token. Paste only the account token.".into());
        }
        // Only the validated label and token enter the config. No redirects, proxy,
        // shell, user curl configuration or credential-bearing command arguments.
        let config =
            format!("url = \"https://www.duckdns.org/update?domains={label}&token={token}\"\n");
        if !send(&config) {
            return Err(FAILED.into());
        }
        let (stop, shutdown) = mpsc::channel();
        let healthy = Arc::new(AtomicBool::new(true));
        let state = Arc::clone(&healthy);
        let worker = thread::Builder::new()
            .name("duckdns".into())
            .spawn(move || {
                while let Err(mpsc::RecvTimeoutError::Timeout) = shutdown.recv_timeout(interval) {
                    state.store(send(&config), Ordering::Relaxed);
                }
            })
            .map_err(|_| "DNS updated once. Could not start refresh. Restart sharing.")?;
        Ok(Self {
            url,
            updater: Some(Updater {
                stop,
                worker: Some(worker),
                healthy,
            }),
        })
    }

    pub fn refresh_failed(&self) -> bool {
        self.updater
            .as_ref()
            .is_some_and(|u| !u.healthy.load(Ordering::Relaxed))
    }

    pub fn status(&self) -> &'static str {
        match &self.updater {
            None => "HTTPS proxy",
            Some(u) if u.healthy.load(Ordering::Relaxed) => "DuckDNS updated",
            Some(_) => "DuckDNS failed · retrying",
        }
    }
}

fn curl() -> Command {
    let mut cmd = Command::new("/usr/bin/curl");
    cmd.env_clear()
        .args([
            "-q",
            "--ipv4",
            "--proto",
            "=https",
            "--silent",
            "--fail",
            "--connect-timeout",
            "5",
            "--max-time",
            "12",
            "--config",
            "-",
        ])
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::null());
    cmd
}

fn update(config: &str) -> bool {
    run(&mut curl(), config)
}

fn run(cmd: &mut Command, config: &str) -> bool {
    let Ok(mut child) = cmd.spawn() else {
        return false;
    };
    let written = child
        .stdin
        .take()
        .is_some_and(|mut pipe| pipe.write_all(config.as_bytes()).is_ok());
    let mut response = Vec::new();
    let read = child
        .stdout
        .take()
        .is_some_and(|pipe| pipe.take(16).read_to_end(&mut response).is_ok());
    child.wait().is_ok_and(|status| status.success())
        && written
        && read
        && matches!(&response[..], b"OK" | b"OK\n" | b"OK\r\n")
}

#[cfg(test)]
mod tests {
    use super::*;
    const TOKEN: &str = "synthetic-123";
    const HOST: &str = "desk.duckdns.org";

    #[test]
    fn static_and_invalid_settings_never_send() {
        let no_send = |_: &str| panic!("unexpected DNS request");
        let p = Proxy::start_with("desk.example.org", "", REFRESH, no_send).unwrap();
        assert_eq!(p.url, "https://desk.example.org");
        assert_eq!(p.status(), "HTTPS proxy");
        for host in [
            "localhost",
            "127.0.0.1",
            "desk.localhost",
            "0x7f.1",
            "bad.example/foo",
            "https://desk.example",
            "host.test:443",
            "a.trycloudflare.com",
        ] {
            assert!(Proxy::start_with(host, "", REFRESH, no_send).is_err());
        }
        for host in [
            "bad.example.org",
            "x.y.duckdns.org",
            "x.duckdns.org.bad.org",
            "a,b.duckdns.org",
        ] {
            assert!(Proxy::start_with(host, TOKEN, REFRESH, no_send).is_err());
        }
        for token in [" ", "testtoken\n", "testtoken&clear=true", "mytoken\"abc"] {
            assert!(Proxy::start_with(HOST, token, REFRESH, no_send).is_err());
        }
    }

    #[test]
    fn update_is_bounded_and_requires_success() {
        let command = curl();
        assert_eq!(command.get_args().next().unwrap(), "-q");
        assert!(!format!("{command:?}").contains(TOKEN));
        for (response, expected) in [
            ("echo OK", true),
            ("echo KO", false),
            ("echo OK; exit 1", false),
            ("echo OK-extra", false),
            ("echo OK; echo 123456789012345678", false),
        ] {
            let mut stub = Command::new("/bin/sh");
            stub.args(["-c", &format!("read -r line || exit 1; {response}")])
                .stdin(Stdio::piped())
                .stdout(Stdio::piped());
            assert_eq!(run(&mut stub, "synthetic\n"), expected);
        }
        let err = Proxy::start_with(HOST, TOKEN, REFRESH, |_| false)
            .err()
            .unwrap();
        assert_eq!(err, FAILED);
        assert!(!err.contains(TOKEN));
    }

    #[test]
    fn refresh_recovers_then_stops_on_drop() {
        let (tx, rx) = mpsc::channel();
        let (advance, gate) = mpsc::channel();
        let mut count = 0;
        let p = Proxy::start_with(HOST, TOKEN, Duration::from_millis(5), move |config| {
            assert_eq!(
                config,
                "url = \"https://www.duckdns.org/update?domains=desk&token=synthetic-123\"\n"
            );
            count += 1;
            tx.send(count).unwrap();
            if count == 3 {
                gate.recv_timeout(Duration::from_secs(2)).unwrap();
            }
            count != 2
        })
        .unwrap();
        for i in 1..=3 {
            assert_eq!(rx.recv_timeout(Duration::from_secs(2)).unwrap(), i);
        }
        assert!(p.status().contains("failed"));
        advance.send(()).unwrap();
        rx.recv_timeout(Duration::from_secs(2)).unwrap();
        assert_eq!(p.status(), "DuckDNS updated");
        drop(p);
        assert!(rx.into_iter().all(|i| i >= 5));
    }
}
