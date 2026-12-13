//! Local catalog helper, reachable only after timed operator proof.
use super::*;
use serde_json::Value;
use std::process::Stdio;
use tokio::io::{AsyncBufReadExt, AsyncReadExt, AsyncWriteExt, BufReader};

pub(super) fn local() -> Option<PathBuf> {
    let path = PathBuf::from(std::env::var_os("DESQLO_TOOL_SETUP")?);
    (cfg!(unix) && path.is_absolute() && path.is_file()).then_some(path)
}

pub(super) async fn error(sender: &SessionSender, message: &str) {
    sender
        .send_json(
            Channel::Shell,
            packet_kind::ENVIRONMENT,
            json!({"error": message}),
        )
        .await;
}

// A session ending must also stop in-flight package managers in the helper's group.
struct Worker(tokio::process::Child);
impl Drop for Worker {
    fn drop(&mut self) {
        #[cfg(unix)]
        if let Some(pid) = self.0.id().and_then(|id| i32::try_from(id).ok())
            && pid > 1
        {
            // SAFETY: process_group(0) below assigns the child its own group.
            unsafe {
                libc::kill(-pid, libc::SIGKILL);
            }
        }
    }
}

pub(super) async fn serve(
    path: Option<PathBuf>,
    mut rx: mpsc::Receiver<Value>,
    sender: SessionSender,
    deadline: OperatorDeadline,
) {
    if let Some(path) = path
        && let Some(first) = rx.recv().await
        && run(path, first, &mut rx, &sender, deadline).await.is_err()
    {
        rx.close();
        error(
            &sender,
            "Setup helper stopped. Check Python and the host catalog, then reconnect.",
        )
        .await;
    }
    // Only the dispatcher and the grant monitor decide when the session ends.
    std::future::pending::<()>().await;
}

async fn run(
    path: PathBuf,
    first: Value,
    rx: &mut mpsc::Receiver<Value>,
    sender: &SessionSender,
    deadline: OperatorDeadline,
) -> Result<()> {
    let mut cmd = tokio::process::Command::new("python3");
    cmd.arg("-I")
        .arg(path)
        .arg("--web-session")
        .env("DESQLO_SETUP_PROGRESS", "1")
        .current_dir("/")
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .kill_on_drop(true);
    #[cfg(unix)]
    cmd.process_group(0);
    let mut worker = Worker(cmd.spawn()?);
    let mut input = worker.0.stdin.take().context("helper input")?;
    let mut output = BufReader::new(worker.0.stdout.take().context("helper output")?);
    let mut request = first;
    loop {
        if deadline.remaining().is_zero() || sender.is_closed() {
            return Ok(());
        }
        let mut data = serde_json::to_vec(&request)?;
        data.push(b'\n');
        input.write_all(&data).await?;
        loop {
            let mut line = Vec::new();
            (&mut output)
                .take(65536)
                .read_until(b'\n', &mut line)
                .await?;
            if line.last() != Some(&b'\n') {
                bail!("missing or oversized setup response");
            }
            let response: Value = serde_json::from_slice(&line)?;
            let progress = response.get("progress").is_some();
            if deadline.remaining().is_zero() {
                return Ok(());
            }
            if !sender
                .send_json(Channel::Shell, packet_kind::ENVIRONMENT, response)
                .await
            {
                return Ok(());
            }
            if !progress {
                break;
            }
        }
        let Some(next) = rx.recv().await else {
            return Ok(());
        };
        request = next;
    }
}
