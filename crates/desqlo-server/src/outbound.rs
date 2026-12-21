//! Outbound-only connector. Each authenticated transport carries at most one
//! browser TLS stream. The public relay never chooses the local destination.
use std::{
    io,
    net::{IpAddr, SocketAddr},
    sync::{Arc, Mutex},
    time::Duration,
};
use tokio::{
    io::{AsyncRead, AsyncReadExt, AsyncWrite, AsyncWriteExt},
    net::TcpStream,
    sync::oneshot,
    task::JoinSet,
    time::{Instant, sleep, timeout},
};
use tokio_rustls::{
    TlsConnector,
    client::TlsStream,
    rustls::{ClientConfig, pki_types::ServerName},
};

const STANDBY: usize = 6;
const MAX_CONNECTIONS: usize = 96;

struct Status {
    count: usize,
    empty_since: Option<Instant>,
    ready: Option<oneshot::Sender<()>>,
}

// Only authenticated standby sockets have a heartbeat. An assigned stream
// can remain half-open after a network change and must not keep the QR active.
struct Connected(Arc<Mutex<Status>>);
impl Connected {
    fn new(status: &Arc<Mutex<Status>>) -> Self {
        let mut s = status.lock().unwrap();
        s.count += 1;
        if s.count == 1 && s.empty_since.take().is_none() {
            println!("desqlo-relay connected");
            if let Some(ready) = s.ready.take() {
                let _ = ready.send(());
            }
        }
        Self(status.clone())
    }
}

impl Drop for Connected {
    fn drop(&mut self) {
        let mut s = self.0.lock().unwrap();
        s.count -= 1;
        if s.count == 0 {
            s.empty_since = Some(Instant::now());
        }
    }
}

struct Dialer {
    host: String,
    name: ServerName<'static>,
    port: u16,
    ip: Option<IpAddr>,
    connector: TlsConnector,
    token: [u8; 32],
    status: Arc<Mutex<Status>>,
}

impl Dialer {
    async fn login(&self) -> io::Result<TlsStream<TcpStream>> {
        let tcp = match self.ip {
            Some(ip) => TcpStream::connect((ip, self.port)).await?,
            None => TcpStream::connect((self.host.as_str(), self.port)).await?,
        };
        tcp.set_nodelay(true)?;
        // Pin and authenticate the relay before sending the credential.
        let mut tls = self.connector.connect(self.name.clone(), tcp).await?;
        tls.write_all(&self.token).await?;
        tls.flush().await?;
        if tls.read_u8().await? != 1 {
            return Err(io::ErrorKind::PermissionDenied.into());
        }
        Ok(tls)
    }

    async fn standby(self: Arc<Self>) -> TlsStream<TcpStream> {
        let mut delay = 500;
        loop {
            let start = Instant::now();
            if let Ok(Ok(mut stream)) = timeout(Duration::from_secs(10), self.login()).await {
                let _connected = Connected::new(&self.status);
                if wait_for_browser(&mut stream).await.is_ok() {
                    return stream;
                }
                if start.elapsed() >= Duration::from_secs(30) {
                    delay = 500;
                }
            }
            let mut byte = [0];
            let _ = getrandom::fill(&mut byte);
            sleep(Duration::from_millis(delay + delay * byte[0] as u64 / 512)).await;
            delay = (delay * 2).min(20_000);
        }
    }
}

async fn wait_for_browser(s: &mut (impl AsyncRead + AsyncWrite + Unpin)) -> io::Result<()> {
    loop {
        match timeout(Duration::from_secs(40), s.read_u8()).await?? {
            2 => {
                timeout(Duration::from_secs(5), async {
                    s.write_u8(2).await?;
                    s.flush().await
                })
                .await??
            }
            3 => return Ok(()),
            _ => return Err(io::ErrorKind::InvalidData.into()),
        }
    }
}

async fn forward(mut stream: TlsStream<TcpStream>, local: SocketAddr) -> io::Result<()> {
    let mut backend = timeout(Duration::from_secs(5), TcpStream::connect(local)).await??;
    backend.set_nodelay(true)?;
    // The edge enforces inactivity on the transparent stream. Never impose an
    // absolute lifetime on an active WebSocket.
    tokio::io::copy_bidirectional(&mut stream, &mut backend).await?;
    Ok(())
}

pub async fn run(
    host: String,
    port: u16,
    tls: Arc<ClientConfig>,
    token: [u8; 32],
    local: SocketAddr,
    ip: Option<IpAddr>,
    ready: oneshot::Sender<()>,
) -> io::Result<()> {
    if !local.ip().is_loopback() || local.port() == 0 || port == 0 {
        return Err(io::ErrorKind::InvalidInput.into());
    }
    let dialer = Arc::new(Dialer {
        name: ServerName::try_from(host.clone()).map_err(|_| io::ErrorKind::InvalidInput)?,
        host,
        port,
        ip,
        connector: TlsConnector::from(tls),
        token,
        status: Arc::new(Mutex::new(Status {
            count: 0,
            empty_since: None,
            ready: Some(ready),
        })),
    });
    // Dropping either JoinSet cancels all its tasks and closes their sockets.
    let mut idle = JoinSet::new();
    let mut active = JoinSet::new();
    let mut monitor = tokio::time::interval(Duration::from_millis(500));
    println!("desqlo-relay reconnecting");
    loop {
        while idle.len() < STANDBY && idle.len() + active.len() < MAX_CONNECTIONS {
            idle.spawn(dialer.clone().standby());
        }
        tokio::select! {
            _=monitor.tick()=>{
                // A browser can consume the entire standby pool briefly while loading assets.
                let mut status=dialer.status.lock().unwrap();
                if status.empty_since.is_some_and(|at| at.elapsed()>=Duration::from_secs(2)) {
                    status.empty_since=None;
                    println!("desqlo-relay reconnecting");
                }
            }
            Some(assigned)=idle.join_next()=>{
                let stream=assigned.map_err(io::Error::other)?;
                active.spawn(async move {
                    let _=forward(stream,local).await;
                });
            }
            Some(result)=active.join_next()=>result.map_err(io::Error::other)?,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn ping_then_assignment_preserves_first_tls_record() {
        let (mut s, mut edge) = tokio::io::duplex(64);
        edge.write_all(&[2, 3, 22, 3, 1]).await.unwrap();
        wait_for_browser(&mut s).await.unwrap();
        assert_eq!(edge.read_u8().await.unwrap(), 2);
        let mut data = [0; 3];
        s.read_exact(&mut data).await.unwrap();
        assert_eq!(data, [22, 3, 1]);
    }

    #[tokio::test]
    async fn unknown_frame_and_disconnect_fail_closed() {
        let (mut s, mut edge) = tokio::io::duplex(64);
        edge.write_u8(1).await.unwrap();
        assert_eq!(
            wait_for_browser(&mut s).await.unwrap_err().kind(),
            io::ErrorKind::InvalidData
        );
        drop(edge);
        assert_eq!(
            wait_for_browser(&mut s).await.unwrap_err().kind(),
            io::ErrorKind::UnexpectedEof
        );
    }

    #[test]
    fn readiness_follows_authenticated_connections() {
        let (tx, mut rx) = oneshot::channel();
        let status = Arc::new(Mutex::new(Status {
            count: 0,
            empty_since: None,
            ready: Some(tx),
        }));
        assert!(rx.try_recv().is_err());
        let first = Connected::new(&status);
        assert!(rx.try_recv().is_ok());
        let second = Connected::new(&status);
        drop(first);
        assert_eq!(status.lock().unwrap().count, 1);
        drop(second);
        assert_eq!(status.lock().unwrap().count, 0);
    }
}
