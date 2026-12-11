use std::fs;
use std::io::Write;
use std::path::{Path, PathBuf};

use anyhow::{Context, Result, anyhow, bail};
use base64::Engine as _;
use base64::engine::general_purpose::STANDARD as B64;
use desqlo_proto::{SigningKey, ed25519_fingerprint};
use serde::{Deserialize, Serialize};

/// Persistent agent identity and server binding, stored as JSON with `0600` permissions.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct AgentConfig {
    /// Server base URL (`https://host`, `http://127.0.0.1:8090`, or `ws(s)://...`).
    pub server_url: String,
    pub device_id: String,
    pub ed25519_sk_b64: String,
    pub ed25519_pk_b64: String,
    /// XDG portal restore token so GNOME/KDE Wayland does not re-prompt for consent.
    #[serde(default)]
    pub wayland_restore_token: Option<String>,
}

impl AgentConfig {
    /// Default config location: `$XDG_CONFIG_HOME/desqlo-agent/config.json`
    /// (`~/Library/Application Support/desqlo-agent/config.json` on macOS).
    pub fn default_path() -> Result<PathBuf> {
        let base =
            dirs::config_dir().ok_or_else(|| anyhow!("cannot determine config directory"))?;
        Ok(base.join("desqlo-agent").join("config.json"))
    }

    pub fn load(path: &Path) -> Result<Self> {
        let raw = fs::read_to_string(path)
            .with_context(|| format!("reading agent config {}", path.display()))?;
        let cfg: Self = serde_json::from_str(&raw)
            .with_context(|| format!("parsing agent config {}", path.display()))?;
        cfg.signing_key()?;
        Ok(cfg)
    }

    /// Atomically writes the config with owner-only (`0600`) permissions.
    pub fn save(&self, path: &Path) -> Result<()> {
        let dir = path
            .parent()
            .ok_or_else(|| anyhow!("config path has no parent directory"))?;
        fs::create_dir_all(dir).with_context(|| format!("creating {}", dir.display()))?;
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let _ = fs::set_permissions(dir, fs::Permissions::from_mode(0o700));
        }

        let tmp = path.with_extension("json.tmp");
        let json = serde_json::to_vec_pretty(self)?;
        {
            let mut opts = fs::OpenOptions::new();
            opts.write(true).create(true).truncate(true);
            #[cfg(unix)]
            {
                use std::os::unix::fs::OpenOptionsExt;
                opts.mode(0o600);
            }
            let mut file = opts
                .open(&tmp)
                .with_context(|| format!("writing {}", tmp.display()))?;
            file.write_all(&json)?;
            file.sync_all()?;
        }
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            fs::set_permissions(&tmp, fs::Permissions::from_mode(0o600))?;
        }
        fs::rename(&tmp, path).with_context(|| format!("replacing {}", path.display()))?;
        Ok(())
    }

    pub fn signing_key(&self) -> Result<SigningKey> {
        let sk = B64
            .decode(self.ed25519_sk_b64.trim())
            .context("decoding ed25519_sk_b64")?;
        let seed: [u8; 32] = sk
            .try_into()
            .map_err(|_| anyhow!("ed25519 secret key must be 32 bytes"))?;
        let key = SigningKey::from_bytes(&seed);
        if B64.encode(key.verifying_key().to_bytes()) != self.ed25519_pk_b64.trim() {
            bail!("ed25519 public key does not match the stored secret key");
        }
        Ok(key)
    }

    pub fn fingerprint(&self) -> Result<String> {
        Ok(ed25519_fingerprint(
            &self.signing_key()?.verifying_key().to_bytes(),
        ))
    }

    /// WebSocket endpoint for this agent (`ws(s)://host/ws/agent`).
    pub fn agent_ws_url(&self) -> Result<String> {
        Ok(format!("{}/ws/agent", ws_base_url(&self.server_url)?))
    }
}

/// Generates a fresh Ed25519 identity key from the OS CSPRNG.
pub fn generate_signing_key() -> Result<SigningKey> {
    let mut seed = [0u8; 32];
    getrandom::fill(&mut seed).map_err(|e| anyhow!("OS entropy unavailable: {e}"))?;
    Ok(SigningKey::from_bytes(&seed))
}

fn split_scheme(url: &str) -> Result<(&str, &str)> {
    let (scheme, rest) = url
        .trim()
        .split_once("://")
        .ok_or_else(|| anyhow!("server URL must include a scheme (https://, wss://, ...)"))?;
    let rest = rest.trim_end_matches('/');
    if rest.is_empty() {
        bail!("server URL is missing a host");
    }
    Ok((scheme, rest))
}

/// Normalizes a server URL to its `http(s)://host[:port][/prefix]` form.
pub fn http_base_url(url: &str) -> Result<String> {
    let (scheme, rest) = split_scheme(url)?;
    let scheme = match scheme.to_ascii_lowercase().as_str() {
        "http" | "ws" => "http",
        "https" | "wss" => "https",
        other => bail!("unsupported server URL scheme '{other}'"),
    };
    Ok(format!("{scheme}://{rest}"))
}

/// Normalizes a server URL to its `ws(s)://host[:port][/prefix]` form.
pub fn ws_base_url(url: &str) -> Result<String> {
    let (scheme, rest) = split_scheme(url)?;
    let scheme = match scheme.to_ascii_lowercase().as_str() {
        "http" | "ws" => "ws",
        "https" | "wss" => "wss",
        other => bail!("unsupported server URL scheme '{other}'"),
    };
    Ok(format!("{scheme}://{rest}"))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_url_normalization() {
        assert_eq!(
            http_base_url("wss://dv.example.com/").unwrap(),
            "https://dv.example.com"
        );
        assert_eq!(
            ws_base_url("http://127.0.0.1:8090").unwrap(),
            "ws://127.0.0.1:8090"
        );
        assert!(http_base_url("ftp://x").is_err());
        assert!(ws_base_url("no-scheme").is_err());
    }

    #[test]
    fn test_config_roundtrip_with_0600() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("nested").join("config.json");
        let key = generate_signing_key().unwrap();
        let cfg = AgentConfig {
            server_url: "https://example.com".into(),
            device_id: "dev-1".into(),
            ed25519_sk_b64: B64.encode(key.to_bytes()),
            ed25519_pk_b64: B64.encode(key.verifying_key().to_bytes()),
            wayland_restore_token: None,
        };
        cfg.save(&path).unwrap();
        assert_eq!(AgentConfig::load(&path).unwrap(), cfg);
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let mode = fs::metadata(&path).unwrap().permissions().mode() & 0o777;
            assert_eq!(mode, 0o600);
        }
        assert_eq!(cfg.agent_ws_url().unwrap(), "wss://example.com/ws/agent");
    }
}
