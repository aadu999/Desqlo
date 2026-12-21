// A Quick Tunnel gets a new hostname whenever its connector exits. Keep the
// loopback listener reserved while paused and tear down every active stream.
use std::{
    io,
    net::{Shutdown, TcpListener, TcpStream},
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
    },
    thread,
    time::Duration,
};

pub struct Route {
    listener: TcpListener,
    connections: Vec<(TcpStream, TcpStream, Arc<AtomicBool>)>,
}
impl Route {
    pub fn new() -> io::Result<Self> {
        Self::on_port(0)
    }
    pub fn on_port(port: u16) -> io::Result<Self> {
        let listener = TcpListener::bind(("127.0.0.1", port))?;
        listener.set_nonblocking(true)?;
        Ok(Self {
            listener,
            connections: vec![],
        })
    }
    pub fn url(&self) -> io::Result<String> {
        Ok(format!("http://{}", self.listener.local_addr()?))
    }
    pub fn close(&mut self) {
        for (a, b, _) in self.connections.drain(..) {
            let _ = a.shutdown(Shutdown::Both);
            let _ = b.shutdown(Shutdown::Both);
        }
    }
    pub fn tick(&mut self, target: Option<u16>) {
        self.connections
            .retain(|(_, _, live)| live.load(Ordering::Acquire));
        for _ in 0..16 {
            let Ok((incoming, _)) = self.listener.accept() else {
                break;
            };
            let Some(port) = target else { continue };
            // Darwin inherits O_NONBLOCK from the listener. The relay workers
            // use blocking io::copy, including while a WebSocket is idle.
            if self.connections.len() >= 64 || incoming.set_nonblocking(false).is_err() {
                continue;
            }
            let Ok(outgoing) = TcpStream::connect_timeout(
                &([127, 0, 0, 1], port).into(),
                Duration::from_millis(100),
            ) else {
                continue;
            };
            let live = Arc::new(AtomicBool::new(true));
            for (a, b) in [(&incoming, &outgoing), (&outgoing, &incoming)] {
                let (Ok(mut from), Ok(mut to)) = (a.try_clone(), b.try_clone()) else {
                    live.store(false, Ordering::Release);
                    break;
                };
                let flag = live.clone();
                if thread::Builder::new()
                    .stack_size(128 * 1024)
                    .spawn(move || {
                        let _ = io::copy(&mut from, &mut to);
                        let _ = from.shutdown(Shutdown::Both);
                        let _ = to.shutdown(Shutdown::Both);
                        flag.store(false, Ordering::Release);
                    })
                    .is_err()
                {
                    live.store(false, Ordering::Release);
                    break;
                }
            }
            if !live.load(Ordering::Acquire) {
                let _ = incoming.shutdown(Shutdown::Both);
                let _ = outgoing.shutdown(Shutdown::Both);
            }
            self.connections.push((incoming, outgoing, live));
        }
    }
}
impl Drop for Route {
    fn drop(&mut self) {
        self.close();
    }
}
