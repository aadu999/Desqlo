//! Optional public HTTPS. The HTTP listener stays on loopback for local agents.
//! ACME challenges terminate during TLS negotiation and never enter the router.
use axum::{Router, extract::ConnectInfo};
use desqlo_server::cli::Commands;
use futures_util::StreamExt;
use hyper_util::{
    rt::{TokioIo, TokioTimer},
    service::TowerToHyperService,
};
use rustls_acme::{AcmeConfig, EventError, EventOk, is_tls_alpn_challenge, rustls::ServerConfig};
use std::{
    fs,
    io::{self, Write},
    net::SocketAddr,
    path::{Path, PathBuf},
    sync::Arc,
    time::Duration,
};
use tokio::{
    io::AsyncWriteExt,
    net::{TcpListener, TcpStream},
    sync::{Semaphore, watch},
    task::JoinSet,
    time::timeout,
};
use tokio_rustls::LazyConfigAcceptor;

pub struct Settings {
    listen: SocketAddr,
    host: String,
    cache: PathBuf,
}

impl Settings {
    pub fn parse(cmd: &Commands) -> Result<Option<Self>, &'static str> {
        let Commands::Serve {
            listen,
            direct_https,
            acme_cache,
            rp_origin,
            rp_id,
            ..
        } = cmd
        else {
            return Ok(None);
        };
        let (addr, cache) = match (direct_https, acme_cache) {
            (None, None) => return Ok(None),
            (Some(addr), Some(cache)) => (addr, cache),
            _ => return Err("Specify both --direct-https and --acme-cache."),
        };
        if !listen.ip().is_loopback() || addr.port() == 0 {
            return Err("Direct HTTPS requires a loopback HTTP listener and a fixed TLS port.");
        }
        let host = rp_id.as_str();
        if rp_origin != &format!("https://{host}")
            || host.len() > 253
            || !host.contains('.')
            || !host.split('.').all(|s| {
                !s.is_empty()
                    && s.len() <= 63
                    && !s.starts_with('-')
                    && !s.ends_with('-')
                    && s.bytes()
                        .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'-')
            })
            || matches!(
                host.rsplit('.').next(),
                Some(
                    "local"
                        | "localhost"
                        | "internal"
                        | "test"
                        | "invalid"
                        | "example"
                        | "onion"
                        | "arpa"
                )
            )
            || !matches!(url::Url::parse(rp_origin).ok().as_ref().and_then(|u|u.domain()), Some(d) if d==host)
        {
            return Err(
                "Use a public DNS name for --rp-id and exactly https://NAME for --rp-origin.",
            );
        }
        if !cache.is_absolute() {
            return Err("Use an absolute path for --acme-cache.");
        }
        Ok(Some(Self {
            listen: *addr,
            host: host.into(),
            cache: cache.clone(),
        }))
    }

    pub async fn bind(self) -> io::Result<Gateway> {
        let cache = PrivateCache::open(&self.cache)?;
        let listener = TcpListener::bind(self.listen).await?;
        Ok(Gateway {
            listener,
            cache,
            host: self.host,
        })
    }
}

// Keep the account and per-domain keys in atomic, owner-only files. Only used
// with the production directory and an empty contact list.
struct PrivateCache(PathBuf);

#[cfg(unix)]
fn private(meta: &fs::Metadata) -> bool {
    use std::os::unix::fs::MetadataExt;
    // SAFETY: geteuid reads the effective uid without pointers or preconditions.
    meta.uid() == unsafe { libc::geteuid() }
        && meta.mode() & 0o077 == 0
        && (meta.is_dir() || (meta.is_file() && meta.nlink() == 1))
}

impl PrivateCache {
    #[cfg(unix)]
    fn open(dir: &Path) -> io::Result<Self> {
        use std::os::unix::fs::DirBuilderExt;
        if let Err(e) = fs::DirBuilder::new().mode(0o700).create(dir)
            && e.kind() != io::ErrorKind::AlreadyExists
        {
            return Err(e);
        }
        let meta = dir.symlink_metadata()?;
        if !meta.is_dir() || !private(&meta) {
            return Err(io::Error::other(
                "ACME cache must be a private directory owned by this account (0700).",
            ));
        }
        Ok(Self(dir.canonicalize()?))
    }
    #[cfg(not(unix))]
    fn open(_: &Path) -> io::Result<Self> {
        Err(io::Error::other("Private ACME storage requires Unix."))
    }
    fn load(&self, name: &str) -> io::Result<Option<Vec<u8>>> {
        let path = self.0.join(name);
        let meta = match path.symlink_metadata() {
            Ok(m) => m,
            Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(None),
            Err(e) => return Err(e),
        };
        #[cfg(unix)]
        if !meta.is_file() || !private(&meta) || meta.len() > 1024 * 1024 {
            return Err(io::Error::other("Unsafe ACME cache entry."));
        }
        fs::read(path).map(Some)
    }
    fn save(&self, name: &str, bytes: &[u8]) -> io::Result<()> {
        let mut tmp = tempfile::NamedTempFile::new_in(&self.0)?;
        tmp.write_all(bytes)?;
        tmp.as_file().sync_all()?;
        tmp.persist(self.0.join(name))?;
        Ok(())
    }
    fn cert_name(domains: &[String]) -> String {
        use sha2::{Digest, Sha256};
        use std::fmt::Write;
        let mut name = String::from("cert-");
        for b in Sha256::digest(domains.join("\0").as_bytes()) {
            write!(name, "{b:02x}").unwrap();
        }
        name
    }
}

#[async_trait::async_trait]
impl rustls_acme::AccountCache for PrivateCache {
    type EA = io::Error;
    async fn load_account(&self, _: &[String], _: &str) -> io::Result<Option<Vec<u8>>> {
        self.load("account")
    }
    async fn store_account(&self, _: &[String], _: &str, key: &[u8]) -> io::Result<()> {
        self.save("account", key)
    }
}

#[async_trait::async_trait]
impl rustls_acme::CertCache for PrivateCache {
    type EC = io::Error;
    async fn load_cert(&self, domains: &[String], _: &str) -> io::Result<Option<Vec<u8>>> {
        self.load(&Self::cert_name(domains))
    }
    async fn store_cert(&self, domains: &[String], _: &str, key: &[u8]) -> io::Result<()> {
        self.save(&Self::cert_name(domains), key)
    }
}

pub struct Gateway {
    listener: TcpListener,
    cache: PrivateCache,
    host: String,
}

impl Gateway {
    pub async fn run(self, app: Router, mut shutdown: watch::Receiver<()>) -> io::Result<()> {
        let mut state = AcmeConfig::new([self.host.clone()])
            .cache(self.cache)
            .directory_lets_encrypt(true)
            .state();
        let tls = Arc::new(Tls {
            host: self.host,
            server: state.default_rustls_config(),
            challenge: state.challenge_rustls_config(),
        });
        let mut clients = JoinSet::new();
        let handshakes = Arc::new(Semaphore::new(32));
        loop {
            tokio::select! {
                _ = shutdown.changed() => break,
                event = state.next() => match event {
                    Some(Ok(EventOk::DeployedCachedCert | EventOk::DeployedNewCert)) => {
                        println!("desqlo-https certificate-loaded");
                    }
                    Some(Ok(_)) => {}
                    Some(Err(EventError::CertCacheLoad(_) | EventError::AccountCacheLoad(_)
                        | EventError::CachedCertParse(_))) => {
                        return Err(io::Error::other("Invalid or unreadable ACME cache."));
                    }
                    Some(Err(EventError::CertCacheStore(_) | EventError::AccountCacheStore(_))) => {
                        println!("desqlo-https cache-error");
                        eprintln!("Cannot write ACME cache. Check disk space and directory permissions.");
                    }
                    Some(Err(_)) => {
                        println!("desqlo-https certificate-error");
                        eprintln!("ACME error. Check DNS, public TCP 443 and cache permissions.");
                    }
                    None => return Err(io::Error::other("ACME manager stopped.")),
                },
                Some(_) = clients.join_next() => {},
                accepted = self.listener.accept(), if clients.len() < 512 => {
                    let (tcp, peer) = match accepted {
                        Ok(stream) => stream,
                        Err(_) => {
                            tokio::time::sleep(Duration::from_millis(100)).await;
                            continue;
                        }
                    };
                    let Ok(permit) = handshakes.clone().try_acquire_owned() else { continue };
                    let (tls, app, stop) = (tls.clone(), app.clone(), shutdown.clone());
                    clients.spawn(async move {
                        let result = timeout(Duration::from_secs(8), tls.accept(tcp)).await;
                        drop(permit);
                        if let Ok(Ok(Some(stream))) = result {
                            serve_connection(stream, peer, app, stop).await;
                        }
                    });
                }
            }
        }
        drop(self.listener);
        while clients.join_next().await.is_some() {}
        Ok(())
    }
}

struct Tls {
    host: String,
    server: Arc<ServerConfig>,
    challenge: Arc<ServerConfig>,
}

impl Tls {
    async fn accept(
        &self,
        tcp: TcpStream,
    ) -> io::Result<Option<tokio_rustls::server::TlsStream<TcpStream>>> {
        let start = LazyConfigAcceptor::new(Default::default(), tcp).await?;
        if start.client_hello().server_name() != Some(&self.host) {
            return Ok(None);
        }
        if is_tls_alpn_challenge(&start.client_hello()) {
            start
                .into_stream(self.challenge.clone())
                .await?
                .shutdown()
                .await?;
            return Ok(None);
        }
        start.into_stream(self.server.clone()).await.map(Some)
    }
}

async fn serve_connection(
    stream: tokio_rustls::server::TlsStream<TcpStream>,
    peer: SocketAddr,
    app: Router,
    mut stop: watch::Receiver<()>,
) {
    let service = TowerToHyperService::new(app.layer(axum::Extension(ConnectInfo(peer))));
    let conn = hyper::server::conn::http1::Builder::new()
        .timer(TokioTimer::new())
        .header_read_timeout(Duration::from_secs(15))
        .serve_connection(TokioIo::new(stream), service)
        .with_upgrades();
    tokio::pin!(conn);
    tokio::select! {
        _ = &mut conn => {},
        _ = stop.changed() => {
            conn.as_mut().graceful_shutdown();
            let _ = conn.await;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use clap::Parser;
    use desqlo_server::cli::Cli;

    #[test]
    fn requires_both_flags_and_canonical_hostname() {
        for arg in ["--direct-https=0.0.0.0:8443", "--acme-cache=/tmp/cache"] {
            assert!(Cli::try_parse_from(["desqlo-server", "serve", arg]).is_err());
        }
        let valid = |listen: &str, host: &str, origin: &str| {
            let cli = Cli::try_parse_from([
                "desqlo-server",
                "serve",
                "--direct-https=0.0.0.0:8443",
                "--acme-cache=/tmp/cache",
                "--listen",
                listen,
                "--rp-id",
                host,
                "--rp-origin",
                origin,
            ])
            .unwrap();
            Settings::parse(&cli.command).is_ok()
        };
        let local = "127.0.0.1:8090";
        let host = "desk.example.org";
        let origin = "https://desk.example.org";
        assert!(valid(local, host, origin));
        assert!(!valid("0.0.0.0:8090", host, origin));
        for wrong in [
            "https://desk.example.org/",
            "http://desk.example.org",
            "https://desk.example.org:8443",
            "https://other.example.org",
        ] {
            assert!(!valid(local, host, wrong));
        }
        for wrong in [
            "localhost",
            "127.0.0.1",
            "*.example.org",
            "test.local",
            "secret@example.org",
        ] {
            assert!(!valid(local, wrong, &format!("https://{wrong}")));
        }
    }

    #[cfg(unix)]
    #[test]
    fn private_cache_rejects_unsafe_storage() {
        use std::os::unix::fs::{PermissionsExt, symlink};
        let root = tempfile::tempdir().unwrap();
        let dir = root.path().join("cache");
        let cache = PrivateCache::open(&dir).unwrap();
        cache.save("account", b"fixture").unwrap();
        assert_eq!(cache.load("account").unwrap().unwrap(), b"fixture");
        symlink(dir.join("account"), dir.join("fake")).unwrap();
        assert!(cache.load("fake").is_err());
        let link = root.path().join("symlink");
        symlink(&dir, &link).unwrap();
        assert!(PrivateCache::open(&link).is_err());
        fs::set_permissions(&dir, fs::Permissions::from_mode(0o755)).unwrap();
        assert!(PrivateCache::open(&dir).is_err());
    }

    #[tokio::test]
    async fn tls_loopback_preserves_remote_socket_and_isolates_challenges() {
        use rustls_acme::rustls::{ClientConfig, RootCertStore};
        use tokio::io::AsyncReadExt;
        let domain = "desk.example.org";
        let rcgen::CertifiedKey { cert, key_pair } =
            rcgen::generate_simple_self_signed(vec![domain.into()]).unwrap();
        let server = ServerConfig::builder()
            .with_no_client_auth()
            .with_single_cert(
                vec![cert.der().clone()],
                rustls_acme::rustls::pki_types::PrivatePkcs8KeyDer::from(key_pair.serialize_der())
                    .into(),
            )
            .unwrap();
        let mut challenge = server.clone();
        challenge.alpn_protocols = vec![b"acme-tls/1".to_vec()];
        let tls = Tls {
            host: domain.to_owned(),
            server: Arc::new(server),
            challenge: Arc::new(challenge),
        };
        let mut roots = RootCertStore::empty();
        roots.add(cert.der().clone()).unwrap();
        let config = ClientConfig::builder()
            .with_root_certificates(roots)
            .with_no_client_auth();
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let address = listener.local_addr().unwrap();
        let (_tx, rx) = watch::channel(());
        let task = tokio::spawn(async move {
            let (tcp, _) = listener.accept().await.unwrap();
            assert!(tls.accept(tcp).await.unwrap().is_none());
            let (tcp, peer) = listener.accept().await.unwrap();
            let stream = tls.accept(tcp).await.unwrap().unwrap();
            let app = Router::new().route(
                "/",
                axum::routing::get(|ConnectInfo(ip): ConnectInfo<SocketAddr>| async move {
                    ip.to_string()
                }),
            );
            serve_connection(stream, peer, app, rx).await;
        });
        let mut acme = config.clone();
        acme.alpn_protocols = vec![b"acme-tls/1".to_vec()];
        let mut stream = tokio_rustls::TlsConnector::from(Arc::new(acme))
            .connect(
                domain.try_into().unwrap(),
                TcpStream::connect(address).await.unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(stream.read(&mut [0]).await.unwrap(), 0);
        let socket = TcpStream::connect(address).await.unwrap();
        let actual = socket.local_addr().unwrap().to_string();
        let mut stream = tokio_rustls::TlsConnector::from(Arc::new(config))
            .connect(domain.try_into().unwrap(), socket)
            .await
            .unwrap();
        stream
            .write_all(b"GET / HTTP/1.1\r\nHost: desk.example.org\r\nConnection: close\r\n\r\n")
            .await
            .unwrap();
        let mut response = String::new();
        stream.read_to_string(&mut response).await.unwrap();
        assert!(response.ends_with(&actual));
        task.await.unwrap();
    }
}
