//! Provisioning for a single Desqlo gateway. The outer connector uses a private
//! trust root. The browser's separate TLS session terminates at the gateway.
use base64::{Engine, engine::general_purpose::STANDARD};
use desqlo_server::cli::Commands;
use serde::{Deserialize, Serialize};
use std::{
    fs,
    io::{self, Read, Write},
    net::{IpAddr, SocketAddr},
    path::Path,
    sync::Arc,
};
use tokio_rustls::rustls::{
    ClientConfig, RootCertStore, ServerConfig,
    pki_types::{CertificateDer, PrivatePkcs8KeyDer},
};

type Result<T> = std::result::Result<T, Box<dyn std::error::Error>>;

#[derive(Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
struct Profile {
    version: u8,
    host: String,
    port: u16,
    #[serde(skip_serializing_if = "Option::is_none")]
    ip: Option<IpAddr>,
    certificate: String,
    token: String,
}

#[derive(Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
struct Owner {
    profile: Profile,
    private_key: String,
}

impl Profile {
    fn credentials(&self) -> Result<(CertificateDer<'static>, [u8; 32])> {
        if self.version != 1 || !super::direct::valid_host(&self.host) || self.port == 0 {
            return Err("Invalid relay address or profile version".into());
        }
        let token = STANDARD
            .decode(&self.token)?
            .try_into()
            .map_err(|_| "Invalid relay credential")?;
        Ok((
            CertificateDer::from(STANDARD.decode(&self.certificate)?),
            token,
        ))
    }
}

#[cfg(unix)]
fn load<T: serde::de::DeserializeOwned>(path: &Path) -> Result<T> {
    use std::os::unix::fs::{MetadataExt, OpenOptionsExt};
    let file = fs::OpenOptions::new()
        .read(true)
        .custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK)
        .open(path)?;
    let m = file.metadata()?;
    // SAFETY: geteuid has no arguments or memory preconditions.
    if !m.is_file()
        || m.uid() != unsafe { libc::geteuid() }
        || m.mode() & 0o077 != 0
        || m.nlink() != 1
        || m.len() > 16384
    {
        return Err("Expected a private relay file (0600) owned by this user".into());
    }
    let mut data = Vec::new();
    file.take(16385).read_to_end(&mut data)?;
    if data.len() > 16384 {
        return Err("Oversized relay file".into());
    }
    serde_json::from_slice(&data).map_err(|_| "Invalid Desqlo relay file".into())
}
#[cfg(not(unix))]
fn load<T: serde::de::DeserializeOwned>(_: &Path) -> Result<T> {
    Err("Relay profiles require private Unix storage".into())
}

#[cfg(unix)]
pub fn init(host: &str, dir: &Path, port: u16, ip: Option<IpAddr>) -> Result<()> {
    use std::os::unix::fs::{DirBuilderExt, OpenOptionsExt};
    if !super::direct::valid_host(host) || port == 0 {
        return Err("Enter a public DNS hostname and a valid connector port".into());
    }
    let rcgen::CertifiedKey { cert, key_pair } =
        rcgen::generate_simple_self_signed(vec![host.to_owned()])?;
    let mut secret = [0; 32];
    getrandom::fill(&mut secret)?;
    let owner = Owner {
        profile: Profile {
            version: 1,
            host: host.to_owned(),
            port,
            ip,
            certificate: STANDARD.encode(cert.der()),
            token: STANDARD.encode(secret),
        },
        private_key: STANDARD.encode(key_pair.serialize_der()),
    };
    fs::DirBuilder::new().mode(0o700).create(dir)?;
    for (name, data) in [
        ("owner.json", serde_json::to_vec(&owner)?),
        ("anywhere.json", serde_json::to_vec(&owner.profile)?),
    ] {
        let mut file = fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .mode(0o600)
            .open(dir.join(name))?;
        file.write_all(&data)?;
        file.sync_all()?;
    }
    println!(
        "Relay prepared for https://{host}. Keep owner.json here. Transfer only anywhere.json privately to the Server computer."
    );
    Ok(())
}
#[cfg(not(unix))]
pub fn init(_: &str, _: &Path, _: u16, _: Option<IpAddr>) -> Result<()> {
    Err("Relay setup requires Unix".into())
}

pub async fn listen(dir: &Path, public: SocketAddr, bind: IpAddr) -> Result<()> {
    let owner: Owner = load(&dir.join("owner.json"))?;
    let (cert, token) = owner.profile.credentials()?;
    let key = PrivatePkcs8KeyDer::from(STANDARD.decode(owner.private_key)?);
    let tls = ServerConfig::builder()
        .with_no_client_auth()
        .with_single_cert(vec![cert], key.into())?;
    let ingress = SocketAddr::new(bind, owner.profile.port);
    let edge = super::edge::run(public, ingress, Arc::new(tls), token);
    tokio::pin!(edge);
    tokio::select! {
        result=&mut edge=>result?,
        _=super::stun::run(SocketAddr::new(bind,3478))=>{
          eprintln!("UDP 3478 unavailable, continuing with TCP relay");
          edge.await?;
        }
    }
    Ok(())
}

pub struct Link {
    host: String,
    port: u16,
    tls: Arc<ClientConfig>,
    token: [u8; 32],
    local: SocketAddr,
    ip: Option<IpAddr>,
}
impl Link {
    pub fn from_command(cmd: &Commands) -> Result<Option<Self>> {
        let Commands::Serve {
            relay_file: Some(path),
            direct_https,
            rp_id,
            ..
        } = cmd
        else {
            return Ok(None);
        };
        let local = direct_https
            .filter(|addr| addr.ip().is_loopback() && addr.port() != 0)
            .ok_or("Use a fixed loopback TLS listener for Anywhere")?;
        let profile: Profile = load(path)?;
        if profile.host != *rp_id {
            return Err("Relay and gateway hostnames differ".into());
        }
        let (cert, token) = profile.credentials()?;
        let mut roots = RootCertStore::empty();
        roots.add(cert)?;
        let tls = ClientConfig::builder()
            .with_root_certificates(roots)
            .with_no_client_auth();
        Ok(Some(Self {
            host: profile.host,
            port: profile.port,
            ip: profile.ip,
            tls: Arc::new(tls),
            token,
            local,
        }))
    }
    pub async fn run(self, ready: tokio::sync::oneshot::Sender<()>) -> io::Result<()> {
        super::outbound::run(
            self.host, self.port, self.tls, self.token, self.local, self.ip, ready,
        )
        .await
    }
}

#[cfg(all(test, unix))]
mod tests {
    use super::*;
    use std::os::unix::fs::{PermissionsExt, symlink};
    #[test]
    fn provisioning_is_private_and_never_rotates_implicitly() {
        let tmp = tempfile::tempdir().unwrap();
        let dir = tmp.path().join("relay");
        assert!(init("localhost", &dir, 9443, None).is_err());
        init("desk.example.org", &dir, 9443, None).unwrap();
        let path = dir.join("anywhere.json");
        let profile: Profile = load(&path).unwrap();
        assert!(init("desk.example.org", &dir, 9443, None).is_err());
        let owner: Owner = load(&dir.join("owner.json")).unwrap();
        assert!(owner.profile.token == profile.token);
        assert!(load::<Owner>(&path).is_err());
        symlink(&path, dir.join("alias")).unwrap();
        assert!(load::<Profile>(&dir.join("alias")).is_err());
        fs::set_permissions(&path, fs::Permissions::from_mode(0o644)).unwrap();
        assert!(load::<Profile>(&path).is_err());
    }
}
