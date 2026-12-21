//! Single-owner TCP rendezvous. Only the connector speaks the outer TLS
//! protocol. Public TLS (including ACME) terminates on the owner's gateway.
use std::{
    collections::VecDeque,
    io,
    net::SocketAddr,
    sync::{
        Arc, Mutex,
        atomic::{AtomicBool, Ordering},
    },
    time::Duration,
};
use subtle::ConstantTimeEq;
use tokio::{
    io::{AsyncRead, AsyncReadExt, AsyncWrite, AsyncWriteExt},
    net::{TcpListener, TcpStream},
    sync::{Notify, Semaphore, oneshot},
    task::JoinSet,
    time::{sleep, timeout},
};
use tokio_rustls::{TlsAcceptor, rustls::ServerConfig};

const IDLE_LIMIT: usize = 32;
const HANDSHAKE: Duration = Duration::from_secs(8);
const CONTROL: Duration = Duration::from_secs(5);
const PING: Duration = Duration::from_secs(15);
const INACTIVE: Duration = Duration::from_secs(180);
const READY: u8 = 1;
const HEARTBEAT: u8 = 2;
const OPEN: u8 = 3;

#[derive(Default)]
struct Pool {
    idle: Mutex<VecDeque<oneshot::Sender<TcpStream>>>,
    arrived: Notify,
}

impl Pool {
    fn register(&self) -> io::Result<oneshot::Receiver<TcpStream>> {
        let (tx, rx) = oneshot::channel();
        let mut idle = self.idle.lock().unwrap();
        idle.retain(|slot| !slot.is_closed());
        if idle.len() >= IDLE_LIMIT {
            return Err(io::Error::other("idle connector limit"));
        }
        idle.push_back(tx);
        drop(idle);
        self.arrived.notify_waiters();
        Ok(rx)
    }

    async fn dispatch(&self, mut client: TcpStream) -> io::Result<()> {
        // A stalled TCP opener must not consume a preauthenticated connection.
        if client.peek(&mut [0]).await? == 0 {
            return Ok(());
        }
        loop {
            let arrived = self.arrived.notified();
            {
                let mut idle = self.idle.lock().unwrap();
                while let Some(slot) = idle.pop_front() {
                    match slot.send(client) {
                        Ok(()) => return Ok(()),
                        Err(returned) => client = returned,
                    }
                }
            }
            arrived.await;
        }
    }
}

async fn send(stream: &mut (impl AsyncWrite + Unpin), byte: u8) -> io::Result<()> {
    stream.write_u8(byte).await?;
    stream.flush().await
}

async fn authorize(
    stream: &mut (impl AsyncRead + AsyncWrite + Unpin),
    token: &[u8; 32],
    pool: &Pool,
) -> io::Result<oneshot::Receiver<TcpStream>> {
    let mut supplied = [0; 32];
    stream.read_exact(&mut supplied).await?;
    if !bool::from(supplied.ct_eq(token)) {
        return Err(io::ErrorKind::PermissionDenied.into());
    }
    let waiting = pool.register()?;
    send(stream, READY).await?;
    Ok(waiting)
}

async fn assign(
    stream: &mut (impl AsyncRead + AsyncWrite + Unpin),
    mut waiting: oneshot::Receiver<TcpStream>,
    ping: Duration,
    ttl: Duration,
) -> io::Result<TcpStream> {
    loop {
        tokio::select! {
            biased;
            // Close the idle slot on EOF or unsolicited data.
            _ = stream.read_u8() => return Err(io::ErrorKind::InvalidData.into()),
            client = &mut waiting => {
                let client = client.map_err(|_| io::ErrorKind::ConnectionAborted)?;
                timeout(ttl, send(stream, OPEN)).await??;
                return Ok(client);
            }
            _ = sleep(ping) => timeout(ttl, async {
                send(stream, HEARTBEAT).await?;
                if stream.read_u8().await? != HEARTBEAT {
                    return Err(io::Error::from(io::ErrorKind::InvalidData));
                }
                Ok(())
            }).await??,
        }
    }
}

// Backpressure in either direction is independent. A busy desktop can
// legitimately stream for minutes without receiving a single user input.
async fn pump(
    mut from: impl AsyncRead + Unpin,
    mut to: impl AsyncWrite + Unpin,
    progress: &AtomicBool,
) -> io::Result<()> {
    let mut buf = [0; 16384];
    loop {
        let n = from.read(&mut buf).await?;
        if n == 0 {
            return timeout(HANDSHAKE, to.shutdown()).await?;
        }
        timeout(Duration::from_secs(30), async {
            to.write_all(&buf[..n]).await?;
            to.flush().await
        })
        .await??;
        progress.store(true, Ordering::Relaxed);
    }
}

async fn relay(stream: impl AsyncRead + AsyncWrite + Unpin, client: TcpStream) -> io::Result<()> {
    let (a, b) = tokio::io::split(stream);
    let (c, d) = client.into_split();
    let progress = AtomicBool::new(false);
    let outbound = pump(a, d, &progress);
    let inbound = pump(c, b, &progress);
    tokio::pin!(outbound, inbound);
    loop {
        tokio::select! {
            result = &mut outbound => {
                result?;
                return timeout(HANDSHAKE,inbound).await?;
            }
            result = &mut inbound => {
                result?;
                return timeout(HANDSHAKE,outbound).await?;
            }
            _ = sleep(INACTIVE) => if !progress.swap(false,Ordering::Relaxed) {
                return Err(io::ErrorKind::TimedOut.into());
            }
        }
    }
}

pub async fn run(
    public: SocketAddr,
    ingress: SocketAddr,
    tls: Arc<ServerConfig>,
    token: [u8; 32],
) -> io::Result<()> {
    let public = TcpListener::bind(public).await?;
    let ingress = TcpListener::bind(ingress).await?;
    serve(public, ingress, TlsAcceptor::from(tls), token).await
}

async fn serve(
    public: TcpListener,
    ingress: TcpListener,
    acceptor: TlsAcceptor,
    token: [u8; 32],
) -> io::Result<()> {
    let pool = Arc::new(Pool::default());
    let handshakes = Arc::new(Semaphore::new(32));
    // Dropping either JoinSet aborts its tasks, including already paired streams.
    let mut connectors = JoinSet::new();
    let mut clients = JoinSet::new();
    loop {
        tokio::select! {
            Some(_) = connectors.join_next() => {},
            Some(_) = clients.join_next() => {},
            peer = public.accept() => {
                let Ok((client,_)) = peer else {sleep(Duration::from_millis(100)).await; continue};
                if clients.len() >= 128 {continue}
                let pool = pool.clone();
                clients.spawn(async move {
                    let _ = client.set_nodelay(true);
                    let _ = timeout(HANDSHAKE, pool.dispatch(client)).await;
                });
            }
            incoming = ingress.accept() => {
                let Ok((socket,_)) = incoming else {sleep(Duration::from_millis(100)).await; continue};
                if connectors.len() >= 256 {continue}
                let Ok(guard) = handshakes.clone().try_acquire_owned() else { continue };
                let (pool,acceptor) = (pool.clone(),acceptor.clone());
                connectors.spawn(async move {
                    let _ = socket.set_nodelay(true);
                    let (mut stream, waiting) = timeout(HANDSHAKE, async {
                        let mut stream = acceptor.accept(socket).await?;
                        let waiting = authorize(&mut stream,&token,&pool).await?;
                        io::Result::Ok((stream,waiting))
                    }).await??;
                    drop(guard);
                    let client = assign(&mut stream,waiting,PING,CONTROL).await?;
                    relay(stream,client).await
                });
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use tokio_rustls::{
        TlsConnector,
        rustls::{ClientConfig, RootCertStore, pki_types::PrivatePkcs8KeyDer},
    };

    #[tokio::test]
    async fn closed_slots_are_reclaimed_and_authentication_is_required() {
        let pool = Pool::default();
        let (mut fake, mut host) = tokio::io::duplex(64);
        fake.write_all(&[4; 32]).await.unwrap();
        let err = authorize(&mut host, &[8; 32], &pool).await.unwrap_err();
        assert_eq!(err.kind(), io::ErrorKind::PermissionDenied);
        let mut held: Vec<_> = (0..IDLE_LIMIT).map(|_| pool.register().unwrap()).collect();
        assert!(pool.register().is_err());
        held.pop();
        assert!(pool.register().is_ok());
    }

    #[tokio::test]
    async fn heartbeat_discards_stalled_connectors() {
        let pool = Pool::default();
        let (mut fake, mut host) = tokio::io::duplex(64);
        let pending = pool.register().unwrap();
        let task = tokio::spawn(async move {
            assign(
                &mut host,
                pending,
                Duration::from_millis(2),
                Duration::from_millis(40),
            )
            .await
        });
        assert_eq!(fake.read_u8().await.unwrap(), HEARTBEAT);
        assert_eq!(
            task.await.unwrap().unwrap_err().kind(),
            io::ErrorKind::TimedOut
        );
        assert!(pool.idle.lock().unwrap().front().unwrap().is_closed());
    }

    #[tokio::test]
    async fn public_tls_bytes_and_teardown_are_session_local() {
        timeout(Duration::from_secs(10), async {
            let domain = "edge.example.org";
            let rcgen::CertifiedKey { cert, key_pair } =
                rcgen::generate_simple_self_signed(vec![domain.into()]).unwrap();
            let mut roots = RootCertStore::empty();
            roots.add(cert.der().clone()).unwrap();
            let client = ClientConfig::builder()
                .with_root_certificates(roots)
                .with_no_client_auth();
            let server = ServerConfig::builder()
                .with_no_client_auth()
                .with_single_cert(
                    vec![cert.der().clone()],
                    PrivatePkcs8KeyDer::from(key_pair.serialize_der()).into(),
                )
                .unwrap();
            let public = TcpListener::bind("127.0.0.1:0").await.unwrap();
            let ingress = TcpListener::bind("127.0.0.1:0").await.unwrap();
            let addr = public.local_addr().unwrap();
            let edge = ingress.local_addr().unwrap();
            let service = tokio::spawn(serve(
                public,
                ingress,
                TlsAcceptor::from(Arc::new(server)),
                [7; 32],
            ));
            let connect = TlsConnector::from(Arc::new(client));
            let _silent = TcpStream::connect(addr).await.unwrap();
            let _stalled = TcpStream::connect(edge).await.unwrap();
            let mut pairs = Vec::new();
            for id in 0..2 {
                let mut tunnel = connect
                    .connect(
                        domain.try_into().unwrap(),
                        TcpStream::connect(edge).await.unwrap(),
                    )
                    .await
                    .unwrap();
                tunnel.write_all(&[7; 32]).await.unwrap();
                assert_eq!(tunnel.read_u8().await.unwrap(), READY);
                let mut peer = TcpStream::connect(addr).await.unwrap();
                let prefix = [22, 3, 1, 0, 1, id];
                peer.write_all(&prefix).await.unwrap();
                assert_eq!(tunnel.read_u8().await.unwrap(), OPEN);
                let mut actual = [0; 6];
                tunnel.read_exact(&mut actual).await.unwrap();
                assert_eq!(prefix, actual);
                pairs.push((peer, tunnel));
            }
            let (peer, mut tunnel) = pairs.pop().unwrap();
            drop(peer);
            assert_eq!(tunnel.read(&mut [0]).await.unwrap(), 0);
            let (mut peer, mut tunnel) = pairs.pop().unwrap();
            tunnel.write_all(&[3; 512]).await.unwrap();
            let mut body = [0; 512];
            peer.read_exact(&mut body).await.unwrap();
            assert_eq!(body, [3; 512]);
            service.abort();
            let _ = service.await;
            assert_eq!(peer.read(&mut [0]).await.unwrap(), 0);
        })
        .await
        .unwrap();
    }
}
