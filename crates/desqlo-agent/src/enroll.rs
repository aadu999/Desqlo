use anyhow::{Context, Result, anyhow, bail};
use base64::Engine as _;
use base64::engine::general_purpose::STANDARD as B64;
use desqlo_proto::ed25519_fingerprint;
use serde::{Deserialize, Serialize};

use crate::config::{AgentConfig, generate_signing_key, http_base_url};

#[derive(Serialize)]
struct EnrollRequest<'a> {
    token: &'a str,
    ed25519_pk_b64: &'a str,
    hostname: &'a str,
    os: &'a str,
}

#[derive(Deserialize)]
struct EnrollResponse {
    device_id: String,
    label: String,
    fingerprint: String,
}

/// Result of a successful enrollment.
#[derive(Debug, Clone)]
pub struct Enrollment {
    pub config: AgentConfig,
    pub label: String,
    pub fingerprint: String,
}

/// Local hostname, falling back to `"unknown"`.
pub fn local_hostname() -> String {
    hostname::get()
        .ok()
        .and_then(|h| h.into_string().ok())
        .filter(|h| !h.is_empty())
        .unwrap_or_else(|| "unknown".to_string())
}

/// Operating system identifier reported to the server (`linux`, `macos`, ...).
pub fn local_os() -> &'static str {
    std::env::consts::OS
}

/// Generates an Ed25519 identity and registers it with the server using a single-use
/// enrollment token. `label` overrides the reported hostname when provided.
pub fn enroll_agent(server_url: &str, token: &str, label: Option<&str>) -> Result<Enrollment> {
    let token = token.trim();
    if token.is_empty() {
        bail!("enrollment token must not be empty");
    }
    let http_base = http_base_url(server_url)?;
    let signing_key = generate_signing_key()?;
    let pk_bytes = signing_key.verifying_key().to_bytes();
    let pk_b64 = B64.encode(pk_bytes);
    let hostname = label
        .map(str::trim)
        .filter(|l| !l.is_empty())
        .map(str::to_string)
        .unwrap_or_else(local_hostname);

    let agent: ureq::Agent = ureq::Agent::config_builder()
        .http_status_as_error(false)
        .timeout_global(Some(std::time::Duration::from_secs(30)))
        .build()
        .into();
    let mut response = agent
        .post(format!("{http_base}/api/agent/enroll"))
        .send_json(&EnrollRequest {
            token,
            ed25519_pk_b64: &pk_b64,
            hostname: &hostname,
            os: local_os(),
        })
        .with_context(|| format!("contacting {http_base}"))?;

    let status = response.status();
    if !status.is_success() {
        let body = response.body_mut().read_to_string().unwrap_or_default();
        let message = serde_json::from_str::<serde_json::Value>(&body)
            .ok()
            .and_then(|v| v.get("error").and_then(|e| e.as_str()).map(str::to_string))
            .unwrap_or(body);
        bail!("enrollment rejected ({status}): {message}");
    }

    let resp: EnrollResponse = response
        .body_mut()
        .read_json()
        .context("parsing enrollment response")?;

    let local_fp = ed25519_fingerprint(&pk_bytes);
    if resp.fingerprint != local_fp {
        return Err(anyhow!(
            "server reported fingerprint {} but local key is {local_fp}",
            resp.fingerprint
        ));
    }

    Ok(Enrollment {
        config: AgentConfig {
            server_url: http_base,
            device_id: resp.device_id,
            ed25519_sk_b64: B64.encode(signing_key.to_bytes()),
            ed25519_pk_b64: pk_b64,
            wayland_restore_token: None,
        },
        label: resp.label,
        fingerprint: local_fp,
    })
}
