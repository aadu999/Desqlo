//! Private, foreground Tailscale Serve. Never edit background routes or invoke Funnel.
use super::*;
use serde_json::Value;
use std::io::Read;

const LOGIN: &str = "Start Tailscale, sign in and check MagicDNS. No route was changed.";
const CHECK: &str = "Check the Tailscale CLI, HTTPS certificates and Serve permissions.";
const BUSY: &str =
    "Tailscale Serve is already configured. Keep that route or use a separate gateway computer.";

fn command() -> Command {
    let mut cmd = Command::new("tailscale");
    clean(&mut cmd).stdout(Stdio::piped());
    cmd
}

fn query(args: &[&str]) -> Result<Value> {
    let mut child = Process(
        command()
            .args(args)
            .spawn()
            .map_err(|_| "Install the Tailscale CLI and make it available on PATH.")?,
    );
    let out = child.0.stdout.take().unwrap();
    let (tx, rx) = mpsc::channel();
    thread::spawn(move || {
        let mut bytes = Vec::new();
        let limit = 4 * 1024 * 1024;
        if out.take(limit + 1).read_to_end(&mut bytes).is_ok() && bytes.len() <= limit as usize {
            let _ = tx.send(bytes);
        }
    });
    let end = std::time::Instant::now() + Duration::from_secs(5);
    loop {
        if let Some(status) = child.0.try_wait().map_err(|_| CHECK)? {
            if !status.success() {
                return Err(CHECK.into());
            }
            break;
        }
        if std::time::Instant::now() >= end {
            return Err("Tailscale status timed out.".into());
        }
        thread::sleep(Duration::from_millis(40));
    }
    let bytes = rx.recv_timeout(Duration::from_secs(1)).map_err(|_| CHECK)?;
    serde_json::from_slice(&bytes).map_err(|_| CHECK.into())
}

fn hostname(node: &Value) -> Option<&str> {
    let dns = node["DNSName"].as_str()?;
    let host = dns.strip_suffix('.').unwrap_or(dns);
    (host.ends_with(".ts.net") && host.split('.').count() >= 4 && valid_dns(host)).then_some(host)
}

fn status() -> Result<(String, Value)> {
    let data = query(&["status", "--json"])?;
    if data["BackendState"] != "Running" || data["Self"]["Online"] == false {
        return Err(LOGIN.into());
    }
    let url = format!("https://{}", hostname(&data["Self"]).ok_or(LOGIN)?);
    Ok((url, data))
}

fn peers(data: &Value) -> Vec<String> {
    let mut list: Vec<_> = data["Peer"]
        .as_object()
        .into_iter()
        .flat_map(|map| map.values())
        .filter(|node| node["Online"] == true)
        .filter_map(hostname)
        .map(|h| format!("https://{h}"))
        .collect();
    list.sort_unstable();
    list.dedup();
    list
}

fn available() -> Result<()> {
    let c = query(&["serve", "status", "--json"])?;
    if c.is_null() || c.as_object().is_some_and(|obj| obj.is_empty()) {
        Ok(())
    } else {
        Err(BUSY.into())
    }
}

pub(super) fn diagnostics(agent: bool, tunnel: Option<&Tunnel>) -> Result<String> {
    let (origin, data) = status()?;
    let candidates = peers(&data);
    if agent {
        let urls = candidates
            .iter()
            .take(32)
            .map(String::as_str)
            .collect::<Vec<_>>()
            .join("\n");
        return Ok(format!(
            "{} online tailnet peers (up to 32 shown). Verify the address with the Server owner before pairing. These peers may not run Desqlo.\n{urls}",
            candidates.len()
        ));
    }
    let state = match tunnel {
        Some(t) if t.tailnet && t.url == origin => "Desqlo Serve active",
        Some(t) if t.tailnet => {
            return Err(
                "Tailscale hostname changed. Stop sharing and verify the new address.".into(),
            );
        }
        Some(_) => "Cloudflare active or paused",
        None => {
            available()?;
            "No existing Serve configuration"
        }
    };
    Ok(format!(
        "{state} · {} online peers\n{origin}\nHTTPS must be enabled on your tailnet.",
        candidates.len()
    ))
}

pub(super) fn open() -> Result<Tunnel> {
    let (url, _) = status()?;
    available()?;
    let route = Route::new().map_err(|e| e.to_string())?;
    let local = route.url().map_err(|e| e.to_string())?;
    let mut process = Process(
        command()
            .args(["serve", "--https=443", &local])
            .spawn()
            .map_err(|_| CHECK)?,
    );
    let mut out = process.0.stdout.take().unwrap();
    let (tx, rx) = mpsc::channel();
    let expected = url.clone();
    thread::spawn(move || {
        // Serve is foreground-only. Match the exact private HTTPS origin,
        // independent of the CLI's localized explanatory text.
        for line in BufReader::new((&mut out).take(16384))
            .lines()
            .map_while(io::Result::ok)
        {
            if line.trim().trim_end_matches('/') == expected {
                let _ = tx.send(());
                break;
            }
        }
        drop(tx);
        // Keep stdout open so later status messages cannot break the connector.
        let _ = io::copy(&mut out, &mut io::sink());
    });
    rx.recv_timeout(Duration::from_secs(10))
        .map_err(|_| CHECK)?;
    if process.0.try_wait().map_err(|_| CHECK)?.is_some() {
        return Err(CHECK.into());
    }
    Ok(Tunnel {
        process,
        route,
        url,
        quick: false,
        uuid: String::new(),
        active: false,
        tailnet: true,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn only_valid_online_targets() {
        let data = serde_json::json!({"Peer":{
            "a":{"Online":true,"DNSName":"desk.team.ts.net."},
            "b":{"Online":false,"DNSName":"offline.team.ts.net."},
            "c":{"Online":true,"DNSName":"user@wrong.team.ts.net."},
            "d":{"Online":true,"DNSName":"evil.org/path.team.ts.net."},
            "e":{"Online":true,"DNSName":"outside.test."}
        }});
        assert_eq!(peers(&data), vec!["https://desk.team.ts.net"]);
    }
}
