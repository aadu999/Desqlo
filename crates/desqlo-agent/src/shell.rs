use std::collections::HashMap;
use std::io::{Read, Write};
use std::sync::{Arc, Mutex};
use std::thread;
use std::time::{Duration, Instant};

use anyhow::{Context, Result, anyhow};
use portable_pty::{Child, CommandBuilder, MasterPty, PtySize, native_pty_system};
use tokio::sync::mpsc;

const MAX_SHELLS: usize = 16;
const READ_BUF_BYTES: usize = 32 * 1024;

/// Output produced by PTY shells, forwarded to the viewer on the `Shell` channel.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ShellEvent {
    Data { shell_id: String, data: Vec<u8> },
    Exit { shell_id: String, code: Option<i32> },
}

type SharedChild = Arc<Mutex<Box<dyn Child + Send + Sync>>>;

struct ShellHandle {
    master: Box<dyn MasterPty + Send>,
    writer: Box<dyn Write + Send>,
    child: SharedChild,
    pid: Option<u32>,
}

/// Owns every PTY shell for one E2EE session and guarantees children are killed and
/// reaped on [`ShellManager::close`], [`ShellManager::close_all`], or drop.
pub struct ShellManager {
    shells: HashMap<String, ShellHandle>,
    events: mpsc::Sender<ShellEvent>,
}

impl ShellManager {
    pub fn new(events: mpsc::Sender<ShellEvent>) -> Self {
        Self {
            shells: HashMap::new(),
            events,
        }
    }

    /// Spawns the user's login shell in a new PTY of `cols`×`rows`.
    pub fn open(&mut self, shell_id: &str, cols: u16, rows: u16) -> Result<()> {
        let mut cmd = CommandBuilder::new_default_prog();
        if let Some(home) = dirs::home_dir() {
            cmd.cwd(home);
        }
        self.open_command(shell_id, cols, rows, cmd)
    }

    pub(crate) fn open_command(
        &mut self,
        shell_id: &str,
        cols: u16,
        rows: u16,
        mut cmd: CommandBuilder,
    ) -> Result<()> {
        if shell_id.is_empty() || shell_id.len() > 64 {
            return Err(anyhow!("invalid shell_id"));
        }
        if self.shells.contains_key(shell_id) {
            return Err(anyhow!("shell '{shell_id}' already open"));
        }
        if self.shells.len() >= MAX_SHELLS {
            return Err(anyhow!("too many open shells"));
        }

        let pair = native_pty_system()
            .openpty(pty_size(cols, rows))
            .context("opening PTY")?;

        // Do not copy relay credentials, approval settings or pin paths into child environments.
        for key in std::env::vars_os().map(|(key, _)| key) {
            if key.to_string_lossy().starts_with("DESQLO_") {
                cmd.env_remove(key);
            }
        }
        cmd.env("TERM", "xterm-256color");
        cmd.env("COLORTERM", "truecolor");
        let child = pair.slave.spawn_command(cmd).context("spawning shell")?;
        drop(pair.slave);

        let pid = child.process_id();
        let reader = pair
            .master
            .try_clone_reader()
            .context("cloning PTY reader")?;
        let writer = pair.master.take_writer().context("taking PTY writer")?;
        let child: SharedChild = Arc::new(Mutex::new(child));

        spawn_reader(
            shell_id.to_string(),
            reader,
            child.clone(),
            self.events.clone(),
        );

        self.shells.insert(
            shell_id.to_string(),
            ShellHandle {
                master: pair.master,
                writer,
                child,
                pid,
            },
        );
        Ok(())
    }

    /// Move a job's PTY writer onto a dedicated thread. A CLI that stops
    /// consuming input must never block cancellation or the output reader.
    pub(crate) fn take_job_writer(&mut self, id: &str) -> Result<Box<dyn Write + Send>> {
        let shell = self.shells.get_mut(id).context("missing job")?;
        Ok(std::mem::replace(
            &mut shell.writer,
            Box::new(std::io::sink()),
        ))
    }

    pub fn write(&mut self, shell_id: &str, data: &[u8]) -> Result<()> {
        let shell = self
            .shells
            .get_mut(shell_id)
            .ok_or_else(|| anyhow!("unknown shell '{shell_id}'"))?;
        shell.writer.write_all(data)?;
        shell.writer.flush()?;
        Ok(())
    }

    pub fn resize(&mut self, shell_id: &str, cols: u16, rows: u16) -> Result<()> {
        let shell = self
            .shells
            .get(shell_id)
            .ok_or_else(|| anyhow!("unknown shell '{shell_id}'"))?;
        shell
            .master
            .resize(pty_size(cols, rows))
            .context("resizing PTY")
    }

    /// OS process ID of the shell's child, if known.
    pub fn pid(&self, shell_id: &str) -> Option<u32> {
        self.shells.get(shell_id).and_then(|s| s.pid)
    }

    /// Closes one shell without blocking the caller; the kill/reap runs on a helper thread.
    pub fn close(&mut self, shell_id: &str) {
        if let Some(shell) = self.shells.remove(shell_id) {
            thread::spawn(move || terminate(shell));
        }
    }

    /// Closes every shell, blocking until all children are reaped.
    pub fn close_all(&mut self) {
        for (_, shell) in self.shells.drain() {
            terminate(shell);
        }
    }

    /// Like [`ShellManager::close_all`] but never blocks the caller (safe on async worker
    /// threads and in `Drop`): the kill/reap runs on a helper thread.
    pub fn close_all_detached(&mut self) {
        if self.shells.is_empty() {
            return;
        }
        let shells: Vec<ShellHandle> = self.shells.drain().map(|(_, s)| s).collect();
        let spawned = thread::Builder::new()
            .name("desqlo-shell-reaper".into())
            .spawn(move || {
                for shell in shells {
                    terminate(shell);
                }
            });
        if let Err(err) = spawned {
            // The handles were dropped with the closure: the PTY masters are closed, which
            // hangs up the shells, but they cannot be reaped here.
            tracing::warn!("cannot spawn shell reaper thread: {err}");
        }
    }

    pub fn len(&self) -> usize {
        self.shells.len()
    }

    pub fn is_empty(&self) -> bool {
        self.shells.is_empty()
    }
}

impl Drop for ShellManager {
    fn drop(&mut self) {
        self.close_all();
    }
}

fn pty_size(cols: u16, rows: u16) -> PtySize {
    PtySize {
        rows: rows.clamp(1, 1000),
        cols: cols.clamp(1, 1000),
        pixel_width: 0,
        pixel_height: 0,
    }
}

fn spawn_reader(
    shell_id: String,
    mut reader: Box<dyn Read + Send>,
    child: SharedChild,
    events: mpsc::Sender<ShellEvent>,
) {
    thread::spawn(move || {
        let mut buf = vec![0u8; READ_BUF_BYTES];
        loop {
            match reader.read(&mut buf) {
                Ok(0) | Err(_) => break,
                Ok(n) => {
                    let event = ShellEvent::Data {
                        shell_id: shell_id.clone(),
                        data: buf[..n].to_vec(),
                    };
                    if events.blocking_send(event).is_err() {
                        break;
                    }
                }
            }
        }
        // Poll instead of a blocking wait so `terminate` can always take the lock to kill.
        let code = loop {
            let status = match child.lock() {
                Ok(mut c) => c.try_wait(),
                Err(_) => break None,
            };
            match status {
                Ok(Some(status)) => break Some(status.exit_code() as i32),
                Ok(None) => thread::sleep(Duration::from_millis(50)),
                Err(_) => break None,
            }
        };
        let _ = events.blocking_send(ShellEvent::Exit { shell_id, code });
    });
}

/// Hangs up the shell's whole process group, escalating to SIGKILL, then reaps the child.
fn terminate(shell: ShellHandle) {
    let ShellHandle {
        master,
        writer,
        child,
        pid,
    } = shell;

    #[cfg(unix)]
    if let Some(pid) = pid.and_then(|p| i32::try_from(p).ok()) {
        // portable-pty starts the shell as a session leader, so its PID is also its PGID.
        unsafe {
            libc::kill(-pid, libc::SIGHUP);
        }
    }
    #[cfg(not(unix))]
    let _ = pid;

    let mut guard = match child.lock() {
        Ok(g) => g,
        Err(poisoned) => poisoned.into_inner(),
    };
    let deadline = Instant::now() + Duration::from_millis(500);
    loop {
        match guard.try_wait() {
            Ok(Some(_)) => break,
            Ok(None) if Instant::now() < deadline => thread::sleep(Duration::from_millis(10)),
            _ => {
                #[cfg(unix)]
                if let Some(pid) = pid.and_then(|p| i32::try_from(p).ok()) {
                    unsafe {
                        libc::kill(-pid, libc::SIGKILL);
                    }
                }
                let _ = guard.kill();
                let _ = guard.wait();
                break;
            }
        }
    }
    drop(guard);
    // portable-pty writes a newline and EOF on writer drop. Reap first so a
    // blocked PTY or partially entered command cannot interfere with revocation.
    drop(writer);
    drop(master);
}
