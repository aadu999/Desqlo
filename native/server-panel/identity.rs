use super::*;
use data_encoding::{BASE32_NOPAD, BASE64, BASE64URL_NOPAD, HEXLOWER};
use hmac::{Hmac, KeyInit, Mac};
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use std::io::Read;

pub fn now() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap_or_default()
        .as_secs()
}
pub fn random<const N: usize>() -> Result<[u8; N]> {
    let mut buf = [0; N];
    File::open("/dev/urandom")
        .and_then(|mut f| f.read_exact(&mut buf))
        .map_err(|e| e.to_string())?;
    Ok(buf)
}
pub fn mkdir(path: &Path) -> Result<()> {
    fs::create_dir_all(path).map_err(|e| e.to_string())?;
    if !private(path, true) {
        return Err(format!(
            "Expected an owner-only directory: {}",
            path.display()
        ));
    }
    Ok(())
}
pub fn write(path: &Path, data: &[u8], replace: bool) -> Result<()> {
    let dir = path.parent().ok_or("Expected a private directory")?;
    mkdir(dir)?;
    let tmp = dir.join(HEXLOWER.encode(&random::<16>()?));
    let mut f = File::create_new(&tmp).map_err(|e| e.to_string())?;
    let result = f.write_all(data).and_then(|_| f.sync_all()).and_then(|_| {
        if replace {
            fs::rename(&tmp, path)
        } else {
            fs::hard_link(&tmp, path)
        }
    });
    let _ = fs::remove_file(tmp);
    result.map_err(|e| e.to_string())
}
pub fn origin_checked(text: &str) -> Result<String> {
    let raw = text.trim().trim_end_matches('/');
    let msg = "Use HTTPS or local HTTP without a path, query or credentials.";
    let url = url::Url::parse(raw).map_err(|_| msg)?;
    if !raw.is_ascii()
        || raw.contains(['@', '%', '?', '#', '\\'])
        || raw.bytes().any(|x| x <= 32)
        || url.path() != "/"
        || url.port() == Some(0)
        || !(url.scheme() == "https"
            || url.scheme() == "http"
                && matches!(url.host_str(), Some("localhost" | "127.0.0.1" | "[::1]")))
        || raw
            .split_once("://")
            .is_none_or(|(_, rest)| rest.contains('/'))
    {
        return Err(msg.into());
    }
    Ok(url.origin().ascii_serialization())
}
pub fn config(home: &Path) -> PathBuf {
    if let Some(path) = location(
        &home.join(".local/share/desqlo/quickstart"),
        "agent-location",
    ) {
        return path;
    }
    let folder = if cfg!(target_os = "macos") {
        home.join("Library/Application Support")
    } else {
        env::var_os("XDG_CONFIG_HOME")
            .map(PathBuf::from)
            .filter(|p| p.is_absolute())
            .unwrap_or_else(|| home.join(".config"))
    };
    folder.join("desqlo-agent/config.json")
}
pub fn input(cmd: &mut Command, secret: &str) -> Result<String> {
    let mut c = cmd
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()
        .map_err(|e| e.to_string())?;
    let sent = c.stdin.take().unwrap().write_all(secret.as_bytes());
    let result = c.wait_with_output().map_err(|e| e.to_string())?;
    if !result.status.success() || sent.is_err() {
        return Err("Command failed. Check the gateway, account and one-time code.".into());
    }
    Ok(String::from_utf8_lossy(&result.stdout).trim().to_string())
}
// A system Server installation owns a private copy of its matching host.
// An independently installed Agent can be upgraded on a different schedule.
pub fn host_tool(bin: &Path, name: &str) -> PathBuf {
    let exe = env::current_exe().ok();
    host_path(bin, name, exe.as_deref())
}

fn host_path(bin: &Path, name: &str, exe: Option<&Path>) -> PathBuf {
    if bin == Path::new("/usr/bin") && exe == Some(Path::new("/usr/bin/desqlo-server-setup")) {
        Path::new("/usr/lib/desqlo-server").join(name)
    } else {
        bin.join(name)
    }
}

#[test]
fn packaged_host_is_private_to_server() {
    let bin = Path::new("/usr/bin");
    let name = "desqlo-agent";
    assert_eq!(
        host_path(bin, name, Some(&bin.join("desqlo-server-setup"))),
        Path::new("/usr/lib/desqlo-server/desqlo-agent")
    );
    assert_eq!(
        host_path(bin, name, Some(&bin.join("desqlo-agent-setup"))),
        bin.join(name)
    );
    let personal = Path::new("/home/synthetic/.local/bin");
    assert_eq!(
        host_path(personal, name, Some(&personal.join("desqlo-server-setup"))),
        personal.join(name)
    );
}

pub fn fingerprint(bin: &Path, cfg: &Path) -> Result<String> {
    if !private(cfg, false) {
        return Err("Enroll this computer first. Check private configuration permissions.".into());
    }
    input(
        Command::new(host_tool(bin, "desqlo-agent"))
            .arg("--config")
            .arg(cfg)
            .arg("fingerprint"),
        "",
    )
}
pub fn enroll(bin: &Path, cfg: &Path, origin: &str, token: &str, name: &str) -> Result<String> {
    let origin = origin_checked(origin)?;
    let token = token.trim();
    if !token
        .strip_prefix("DESQLO_ENROLL_")
        .is_some_and(|s| s.len() == 48 && s.bytes().all(|c| c.is_ascii_hexdigit()))
    {
        return Err("Enter the complete one-use enrollment code.".into());
    }
    if cfg.symlink_metadata().is_ok() {
        return Err("Already enrolled. Existing identity retained.".into());
    }
    mkdir(cfg.parent().unwrap())?;
    let mut cmd = Command::new(host_tool(bin, "desqlo-agent"));
    cmd.arg("--config")
        .arg(cfg)
        .args(["enroll", "--server", &origin, "--token-stdin"]);
    if !name.is_empty() {
        cmd.args(["--name", name]);
    }
    input(&mut cmd, token)?;
    fingerprint(bin, cfg)
}
pub fn browser(text: &str, fp: &str) -> Result<(Value, String)> {
    let msg = "Invalid browser key. Copy the full Operator key.";
    let text = text.trim();
    if text.len() > 1024 {
        return Err(msg.into());
    }
    let mut bytes = vec![1];
    if text.starts_with('{') {
        let value: Value = serde_json::from_str(text).map_err(|_| msg)?;
        if value.as_object().map(|x| x.len()) != Some(2) {
            return Err(msg.into());
        }
        for name in ["device", "operator"] {
            let key = BASE64
                .decode(value[name].as_str().ok_or(msg)?.as_bytes())
                .map_err(|_| msg)?;
            if key.len() != 32 {
                return Err(msg.into());
            }
            bytes.extend(key);
        }
    } else {
        bytes = BASE64URL_NOPAD.decode(text.as_bytes()).map_err(|_| msg)?;
        if bytes.len() != 73 || bytes[0] != 1 || Sha256::digest(&bytes[..65])[..8] != bytes[65..] {
            return Err(msg.into());
        }
        bytes.truncate(65);
    }
    if HEXLOWER.encode(&Sha256::digest(&bytes[1..33])) != fp.replace(':', "") {
        return Err("This browser selected a different device.".into());
    }
    let comparison = Sha256::digest(&bytes)[..8]
        .chunks(2)
        .map(|x| HEXLOWER.encode(x))
        .collect::<Vec<_>>()
        .join(" ");
    Ok((
        json!({"device":BASE64.encode(&bytes[1..33]),"operator":BASE64.encode(&bytes[33..])}),
        comparison,
    ))
}
fn code(seed: &[u8; 20], step: u64) -> String {
    let mut mac = Hmac::<sha1::Sha1>::new_from_slice(seed).unwrap();
    mac.update(&step.to_be_bytes());
    let hash = mac.finalize().into_bytes();
    let offset = (hash[19] & 15) as usize;
    format!(
        "{:06}",
        (u32::from_be_bytes(hash[offset..offset + 4].try_into().unwrap()) & 0x7fffffff) % 1000000
    )
}
pub struct Pending {
    record: Value,
    seed: [u8; 20],
    until: std::time::Instant,
}
impl Pending {
    pub fn new(record: Value) -> Result<Self> {
        Ok(Self {
            record,
            seed: random()?,
            until: std::time::Instant::now() + Duration::from_secs(180),
        })
    }
    pub fn expired(&self) -> bool {
        std::time::Instant::now() >= self.until
    }
    pub fn uri(&self) -> String {
        format!(
            "otpauth://totp/Desqlo:Operator?secret={}&issuer=Desqlo&algorithm=SHA1&digits=6&period=30",
            BASE32_NOPAD.encode(&self.seed)
        )
    }
    pub fn save(&self, path: &Path, digits: &str) -> Result<()> {
        let step = now() / 30;
        if self.expired()
            || digits.len() != 6
            || code(&self.seed, step)
                .bytes()
                .zip(digits.bytes())
                .fold(0u8, |diff, (a, b)| diff | (a ^ b))
                != 0
        {
            return Err("Code did not match or expired. Check your clock and try again.".into());
        }
        if path.symlink_metadata().is_ok() {
            return Err("Revoke the current browser first.".into());
        }
        let mut record = self.record.clone();
        record["totp"] = json!(BASE64.encode(&self.seed));
        write(
            &path.with_extension("json.attempts"),
            &[step.to_be_bytes(), [0u8; 8]].concat(),
            true,
        )?;
        write(path, record.to_string().as_bytes(), false)
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn checked_pair() {
        let mut raw = vec![1];
        raw.extend([5; 64]);
        raw.extend_from_within(0..0);
        let sum = Sha256::digest(&raw);
        raw.extend(&sum[..8]);
        let fp = HEXLOWER.encode(&Sha256::digest([5; 32]));
        let key = BASE64URL_NOPAD.encode(&raw);
        let (v, _) = browser(&key, &fp).unwrap();
        assert!(browser(&v.to_string(), &fp).is_ok());
        assert!(browser(&key, "bad").is_err());
        raw[72] ^= 1;
        assert!(browser(&BASE64URL_NOPAD.encode(&raw), &fp).is_err());
        assert_eq!(code(b"12345678901234567890", 1), "287082");
    }
    #[test]
    fn checked_urls() {
        for url in [
            "https://a/b",
            "https://a@b",
            "http://public.test",
            "https://test?x=1",
            "http://localhost:0",
        ] {
            assert!(origin_checked(url).is_err());
        }
        assert!(origin_checked("http://127.0.0.1:8090").is_ok());
    }
}
