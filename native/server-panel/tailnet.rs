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

fn capture(args: &[&str]) -> Result<Vec<u8>> {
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
            return Err("Tailscale command timed out.".into());
        }
        thread::sleep(Duration::from_millis(40));
    }
    rx.recv_timeout(Duration::from_secs(1))
        .map_err(|_| CHECK.into())
}

fn query(args: &[&str]) -> Result<Value> {
    let bytes = capture(args)?;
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

// Resolve through the current Tailscale peer table only. Passing the selected
// literal to the CLI prevents DNS fallback if a peer disappears during a probe.
fn target(data: &Value, input: &str) -> Option<std::net::IpAddr> {
    let name = input.strip_prefix("https://").unwrap_or(input);
    let mut matches = data["Peer"]
        .as_object()?
        .values()
        .filter(|node| node["Online"] == true && hostname(node) == Some(name));
    let node = matches.next()?;
    if matches.next().is_some() || hostname(&data["Self"]) == Some(name) {
        return None;
    }
    node["TailscaleIPs"]
        .as_array()?
        .iter()
        .filter_map(|v| v.as_str()?.parse().ok())
        .find(|ip| match ip {
            std::net::IpAddr::V4(v) => matches!(v.octets(), [100, 64..=127, _, _]),
            std::net::IpAddr::V6(v) => v.segments()[..3] == [0xfd7a, 0x115c, 0xa1e0],
        })
}

const UNKNOWN: &str = "Unknown path. Check that the peer is online and retry.";
fn path_label(output: &str) -> &'static str {
    // Use the latest pong. A relayed first packet can establish a direct path.
    // Never return raw CLI output, which can include the peer's public endpoint.
    let Some(via) = output
        .lines()
        .rev()
        .find(|l| l.starts_with("pong from "))
        .and_then(|l| l.rsplit_once(") via "))
        .and_then(|(_, rest)| rest.split_once(" in "))
        .map(|(via, _)| via)
    else {
        return UNKNOWN;
    };
    if via.parse::<std::net::SocketAddr>().is_ok() {
        "Direct peer-to-peer"
    } else if via.starts_with("DERP(") && via.ends_with(')') {
        "DERP relay"
    } else if via.starts_with("peer-relay(") && via.ends_with(')') {
        "Peer relay"
    } else {
        UNKNOWN
    }
}

pub(super) fn probe(input: &str) -> Result<String> {
    let (_, data) = status()?;
    let input = input.trim();
    let address = target(&data, input).ok_or("Choose a unique online peer from Check network.")?;
    let output = capture(&[
        "ping",
        "--until-direct=false",
        "--timeout=1s",
        "-c",
        "2",
        &address.to_string(),
    ])
    .map_err(|_| UNKNOWN)?;
    let label = path_label(&String::from_utf8_lossy(&output));
    Ok(format!(
        "{input} · {label}\nThis checks the Tailscale path from this computer. Desqlo still uses the gateway."
    ))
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
    let names = candidates
        .iter()
        .take(32)
        .map(|url| url.trim_start_matches("https://"))
        .collect::<Vec<_>>()
        .join("\n");
    Ok(format!(
        "{state} · {} online peers (up to 32 shown)\n{origin}\nEnable HTTPS on your tailnet. Copy a peer name to check its path.\n{names}",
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

    #[test]
    fn probe_requires_unique_online_peer_and_overlay_address() {
        let mut data = serde_json::json!({"Peer":{
            "a":{"Online":true,"DNSName":"desk.lab.ts.net.","TailscaleIPs":["203.0.113.10","100.64.0.5"]},
            "b":{"Online":false,"DNSName":"away.lab.ts.net.","TailscaleIPs":["100.64.0.6"]},
            "c":{"Online":true,"DNSName":"ipv6.lab.ts.net.","TailscaleIPs":["fd7a:115c:a1e0::1"]},
        }});
        assert_eq!(
            target(&data, "https://desk.lab.ts.net")
                .unwrap()
                .to_string(),
            "100.64.0.5"
        );
        assert!(target(&data, "ipv6.lab.ts.net").unwrap().is_ipv6());
        for input in [
            "away.lab.ts.net",
            "100.64.0.5",
            "--help",
            "desk.lab.ts.net/path",
            "unknown.lab.ts.net",
        ] {
            assert!(target(&data, input).is_none());
        }
        data["Peer"]["d"] = data["Peer"]["a"].clone();
        assert!(target(&data, "desk.lab.ts.net").is_none());
    }

    #[test]
    fn reports_last_known_ping_format_without_revealing_addresses() {
        let relay = "pong from node (100.64.0.1) via DERP(lhr) in 42ms";
        let direct = "pong from node (100.64.0.1) via 192.0.2.2:41641 in 8ms";
        assert_eq!(path_label(relay), "DERP relay");
        assert_eq!(
            path_label(&format!("{relay}\n{direct}")),
            "Direct peer-to-peer"
        );
        assert_eq!(
            path_label(&direct.replace("192.0.2.2", "[2001:db8::1]")),
            "Direct peer-to-peer"
        );
        assert_eq!(
            path_label(&relay.replace("DERP", "peer-relay")),
            "Peer relay"
        );
        assert_eq!(path_label(&relay.replace("DERP", "unexpected")), UNKNOWN);
        assert_eq!(path_label("timeout"), UNKNOWN);
    }
}
