//! Optional host-local restriction on an existing timed operator grant.
use super::*;
use base64::{Engine, engine::general_purpose::STANDARD};
use desqlo_proto::{VerifyingKey, crypto::verify_operator_proof};
use std::io::Read;
use std::path::Path;

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Pin {
    device: String,
    operator: String,
    totp: Option<String>,
}

#[derive(PartialEq)]
struct Binding {
    key: VerifyingKey,
    seed: Option<[u8; 20]>,
}

#[derive(Clone, PartialEq)]
pub(super) struct Owner {
    pin: Arc<Binding>,
    device: [u8; 32],
    path: PathBuf,
}

impl Owner {
    pub(super) async fn valid(&self) -> bool {
        load(&self.path, self.device).await.as_ref() == Some(self.pin.as_ref())
    }
    pub(super) fn paired(&self) -> bool {
        self.pin.seed.is_some()
    }
    #[cfg(test)]
    pub(super) fn fixture(path: PathBuf, device: [u8; 32]) -> Self {
        Self {
            pin: Arc::new(read_pin(&path, &device).unwrap()),
            path,
            device,
        }
    }
}

fn read_pin(path: &Path, device: &[u8; 32]) -> Option<Binding> {
    if !path.is_absolute() || !path.symlink_metadata().ok()?.is_file() {
        return None;
    }
    let mut options = std::fs::OpenOptions::new();
    options.read(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        options.custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK | libc::O_CLOEXEC);
    }
    let file = options.open(path).ok()?;
    let meta = file.metadata().ok()?;
    if !meta.is_file() {
        return None;
    }
    #[cfg(unix)]
    {
        use std::os::unix::fs::MetadataExt;
        // SAFETY: geteuid has no preconditions.
        let uid = unsafe { libc::geteuid() };
        if (meta.uid() != 0 && meta.uid() != uid) || meta.mode() & 0o022 != 0 {
            return None;
        }
    }
    let mut buf = Vec::new();
    file.take(1025).read_to_end(&mut buf).ok()?;
    if buf.len() > 1024 {
        return None;
    }
    let pin: Pin = serde_json::from_slice(&buf).ok()?;
    if pin.device != STANDARD.encode(device) {
        return None;
    }
    let key =
        VerifyingKey::from_bytes(&STANDARD.decode(pin.operator).ok()?.try_into().ok()?).ok()?;
    let seed = if let Some(secret) = pin.totp {
        #[cfg(unix)]
        {
            use std::os::unix::fs::MetadataExt;
            let parent = path.parent()?.symlink_metadata().ok()?;
            // SAFETY: geteuid has no preconditions.
            let uid = unsafe { libc::geteuid() };
            if !parent.is_dir()
                || parent.uid() != uid
                || parent.mode() & 0o077 != 0
                || meta.mode() & 0o077 != 0
                || meta.uid() != uid
                || meta.nlink() != 1
            {
                return None;
            }
        }
        Some(STANDARD.decode(secret).ok()?.try_into().ok()?)
    } else {
        None
    };
    Some(Binding { key, seed })
}

async fn load(path: &Path, device: [u8; 32]) -> Option<Binding> {
    let path = path.to_owned();
    tokio::time::timeout(
        Duration::from_secs(1),
        tokio::task::spawn_blocking(move || read_pin(&path, &device)),
    )
    .await
    .ok()?
    .ok()?
}

pub(super) async fn dispatch(
    mut ctx: SessionContext,
    mut inbound: mpsc::Receiver<FramePacket>,
    device: [u8; 32],
    ack: Vec<u8>,
    path: Option<PathBuf>,
) {
    let paired = ctx.profile == HostProfile::PairedMfa;
    if paired {
        ctx.profile = HostProfile::Observer;
    }
    let Some(path) = path.filter(|_| paired || ctx.profile == HostProfile::TrustedOperator) else {
        return run_dispatcher(ctx, inbound).await;
    };
    // Only the first authenticated frame can establish authority. No later upgrade.
    let authorize = async {
        let packet = inbound.recv().await?;
        if packet.channel != Channel::Control || packet.kind != packet_kind::OPERATOR_PROOF {
            return None;
        }
        let pin = load(&path, device).await?;
        if !verify_operator_proof(&pin.key, &device, &ack, &packet.payload) {
            return None;
        }
        let deadline = if paired {
            #[derive(Deserialize)]
            #[serde(deny_unknown_fields)]
            struct Factor {
                totp: String,
            }
            if packet.meta_json.len() > 32 {
                return None;
            }
            let digits = packet.parse_meta::<Factor>().ok()?.totp;
            let seed = pin.seed?;
            let file = path.clone();
            let now = SystemTime::now().duration_since(UNIX_EPOCH).ok()?.as_secs();
            tokio::task::spawn_blocking(move || mfa::verify(&file, &seed, digits.as_bytes(), now))
                .await
                .ok()??;
            OperatorDeadline::new(now.checked_add(1800)?).ok()?
        } else {
            // Never silently downgrade a paired record to a key-only grant.
            if pin.seed.is_some() {
                return None;
            }
            ctx.deadline?
        };
        (!deadline.remaining().is_zero()).then_some((pin, deadline))
    };
    let Ok(Some((pin, deadline))) = tokio::time::timeout(Duration::from_secs(3), authorize).await
    else {
        ctx.profile = HostProfile::Observer;
        ctx.deadline = None;
        return run_dispatcher(ctx, inbound).await;
    };

    ctx.profile = HostProfile::TrustedOperator;
    ctx.deadline = Some(deadline);
    let owner = Owner {
        pin: Arc::new(pin),
        path,
        device,
    };
    ctx.owner = Some(owner.clone());
    ctx.workspace = workspace::Workspace::local();
    let sender = ctx.sender.clone();
    let (tx, rx) = mpsc::channel(1);
    let helper = provision::local();
    if helper.is_some() {
        ctx.provision = Some(tx);
    }
    let worker = provision::serve(helper, rx, sender.clone(), deadline);
    tokio::pin!(worker);
    let revoked = async {
        loop {
            tokio::time::sleep(Duration::from_secs(1)).await;
            if !owner.valid().await {
                break;
            }
        }
    };
    // Drop all dispatcher resources even if the relay is stalled.
    tokio::select! {
        biased;
        _ = deadline.wait() => {},
        _ = revoked => {},
        _ = &mut worker => {},
        _ = run_dispatcher(ctx, inbound) => return,
    }
    sender.close();
    let _ = sender.out.try_send(RelayWireMsg::SessionClosed {
        session_id: sender.session_id.to_string(),
        reason: "operator grant ended".into(),
    });
}
