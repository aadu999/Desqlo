//! Blocking mobile inventory client. Call off the UI thread in both native apps.
use serde::Deserialize;
use std::sync::{Arc, Mutex};
use std::time::Duration;
use url::Url;

uniffi::setup_scaffolding!();

#[derive(Debug, thiserror::Error, uniffi::Error)]
pub enum ClientError {
    #[error("Enter an HTTPS server origin without credentials, path or query.")]
    InvalidOrigin,
    #[error("Sign in again. Check your username and password.")]
    Unauthorized,
    #[error("Server unreachable. Check network access and the HTTPS certificate.")]
    Transport,
    #[error("Unexpected server response. Check the Desqlo server address.")]
    InvalidResponse,
    #[error("Too many attempts. Please wait before retrying.")]
    RateLimited,
}

#[derive(Deserialize, uniffi::Record)]
pub struct Device {
    pub id: String,
    pub label: String,
    pub hostname: String,
    pub os: String,
    pub online: bool,
    #[serde(default)]
    pub quarantined: bool,
    pub capabilities: Vec<String>,
}

#[derive(uniffi::Object)]
pub struct MobileClient {
    origin: String,
    http: ureq::Agent,
    // Never return a cookie across the FFI boundary or persist one to disk.
    cookie: Mutex<Option<String>>,
}

fn check_status(code: u16) -> Result<(), ClientError> {
    match code {
        200..=299 => Ok(()),
        401 | 403 => Err(ClientError::Unauthorized),
        429 => Err(ClientError::RateLimited),
        _ => Err(ClientError::InvalidResponse),
    }
}

fn session_cookie(value: &str) -> Result<String, ClientError> {
    let pair = value.split(';').next().unwrap_or_default();
    let token = pair
        .strip_prefix("desqlo_session=")
        .ok_or(ClientError::InvalidResponse)?;
    if token.len() != 64 || !token.bytes().all(|b| b.is_ascii_hexdigit()) {
        return Err(ClientError::InvalidResponse);
    }
    Ok(pair.to_owned())
}

impl MobileClient {
    fn for_origin(origin: String) -> Self {
        let http = ureq::Agent::config_builder()
            .http_status_as_error(false)
            .max_redirects(0)
            .timeout_global(Some(Duration::from_secs(15)))
            .build()
            .into();
        Self {
            origin,
            http,
            cookie: Mutex::new(None),
        }
    }
}

#[uniffi::export]
impl MobileClient {
    #[uniffi::constructor]
    pub fn new(server: String) -> Result<Arc<Self>, ClientError> {
        let raw = server.trim();
        let parsed = Url::parse(raw).map_err(|_| ClientError::InvalidOrigin)?;
        if parsed.scheme() != "https"
            || parsed.host().is_none()
            || !parsed.username().is_empty()
            || parsed.password().is_some()
            || parsed.path() != "/"
            || parsed.query().is_some()
            || parsed.fragment().is_some()
            || raw.contains(['\\', '\r', '\n', '\t', '@'])
            || !raw.starts_with("https://")
            || raw[8..]
                .strip_suffix('/')
                .unwrap_or(&raw[8..])
                .contains('/')
        {
            return Err(ClientError::InvalidOrigin);
        }
        Ok(Arc::new(Self::for_origin(
            parsed.origin().ascii_serialization(),
        )))
    }

    pub fn sign_in(&self, username: String, password: String) -> Result<(), ClientError> {
        let mut cookie = self
            .cookie
            .lock()
            .map_err(|_| ClientError::InvalidResponse)?;
        if cookie.is_some() {
            return Err(ClientError::InvalidResponse);
        }
        let response = self
            .http
            .post(format!("{}/api/auth/login/password", self.origin))
            .send_json(serde_json::json!({"username": username, "password": password}))
            .map_err(|_| ClientError::Transport)?;
        check_status(response.status().as_u16())?;
        let value = response
            .headers()
            .get_all("set-cookie")
            .iter()
            .filter_map(|h| h.to_str().ok())
            .find(|h| h.starts_with("desqlo_session="))
            .ok_or(ClientError::InvalidResponse)?;
        *cookie = Some(session_cookie(value)?);
        Ok(())
    }

    pub fn devices(&self) -> Result<Vec<Device>, ClientError> {
        let mut cookie = self
            .cookie
            .lock()
            .map_err(|_| ClientError::InvalidResponse)?;
        let mut response = self
            .http
            .get(format!("{}/api/devices", self.origin))
            .header(
                "Cookie",
                cookie.as_deref().ok_or(ClientError::Unauthorized)?,
            )
            .call()
            .map_err(|_| ClientError::Transport)?;
        if response.status().as_u16() == 401 {
            *cookie = None;
        }
        check_status(response.status().as_u16())?;
        let mut devices: Vec<Device> = response
            .body_mut()
            .with_config()
            .limit(2_097_152)
            .read_json()
            .map_err(|_| ClientError::InvalidResponse)?;
        for device in &mut devices {
            if device.quarantined {
                device.online = false;
            }
        }
        devices.sort_by(|a, b| b.online.cmp(&a.online).then(a.label.cmp(&b.label)));
        Ok(devices)
    }

    pub fn sign_out(&self) -> Result<(), ClientError> {
        let Some(cookie) = self
            .cookie
            .lock()
            .map_err(|_| ClientError::InvalidResponse)?
            .take()
        else {
            return Ok(());
        };
        let response = self
            .http
            .post(format!("{}/api/auth/logout", self.origin))
            .header("Cookie", cookie)
            .send_empty()
            .map_err(|_| ClientError::Transport)?;
        check_status(response.status().as_u16())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_https_origins() {
        for bad in [
            "http://localhost",
            "https://user:pass@host",
            "https://host/api",
            "https:///host",
            "https://host//",
            "https://host?next=test",
            "https://host/#test",
            "https://host/path/..",
            "file:///test",
        ] {
            assert!(MobileClient::new(bad.into()).is_err());
        }
        let client = MobileClient::new("https://box.internal:9443/".into()).unwrap();
        assert_eq!(client.origin, "https://box.internal:9443");
        assert!(matches!(client.devices(), Err(ClientError::Unauthorized)));
    }

    #[test]
    fn rejects_redirects_and_invalid_cookies() {
        for status in [301, 302, 307, 308] {
            assert!(check_status(status).is_err());
        }
        assert!(session_cookie("other=x").is_err());
        assert!(session_cookie("desqlo_session=invalid").is_err());
        assert!(matches!(check_status(429), Err(ClientError::RateLimited)));
    }
}

#[cfg(test)]
mod live {
    use super::*;

    // Only mobile/test-gateway.sh supplies a loopback port. No cleartext constructor is exported.
    #[test]
    #[ignore = "requires a temporary Desqlo gateway and synthetic account"]
    fn gateway_roundtrip() {
        let port: u16 = std::env::var("TEST_PORT").unwrap().parse().unwrap();
        let client = MobileClient::for_origin(format!("http://127.0.0.1:{port}"));
        assert!(matches!(
            client.sign_in("admin".into(), "incorrect".into()),
            Err(ClientError::Unauthorized)
        ));
        client
            .sign_in("admin".into(), std::env::var("TEST_PASSWORD").unwrap())
            .unwrap();
        let devices = client.devices().unwrap();
        assert_eq!(devices.len(), 1);
        assert_eq!(devices[0].label, "mobile-fixture");
        assert!(!devices[0].online);
        let old_cookie = client.cookie.lock().unwrap().clone().unwrap();
        client.sign_out().unwrap();
        assert!(matches!(client.devices(), Err(ClientError::Unauthorized)));
        let res = client
            .http
            .get(format!("{}/api/devices", client.origin))
            .header("Cookie", &old_cookie)
            .call()
            .unwrap();
        assert_eq!(res.status().as_u16(), 401);
    }
}
