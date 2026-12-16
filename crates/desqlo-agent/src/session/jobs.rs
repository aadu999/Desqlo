//! Reviewed jobs belong to an agent runtime, never to the WebSocket or relay.
//! No terminal output, prompts or approval material are written to disk.
use super::*;
use operator::Owner;
use std::{collections::VecDeque, io::Write};
use tokio::sync::oneshot;
use workspace::{Open, Workspace};

const HISTORY: usize = 24;
const TAIL: usize = 256 * 1024;
const CHUNK: usize = 32 * 1024;
const MAX_RUNTIME: Duration = Duration::from_secs(24 * 3600);

#[derive(Clone, Default)]
pub(super) struct Registry(Arc<Mutex<VecDeque<Job>>>);

struct Job {
    id: String,
    tool: String,
    owner: Owner,
    project: PathBuf,
    started_at: u64,
    output: VecDeque<u8>,
    end: u64,
    state: &'static str,
    code: Option<i32>,
    stop: Option<oneshot::Sender<()>>,
    input: Option<mpsc::Sender<Vec<u8>>>,
}

impl Job {
    fn visible(&self, owner: &Owner, w: &Workspace) -> bool {
        &self.owner == owner && self.project == w.root && w.tools().contains(&self.tool.as_str())
    }
    fn append(&mut self, data: &[u8]) {
        self.end += data.len() as u64;
        self.output.extend(data);
        self.output.drain(..self.output.len().saturating_sub(TAIL));
    }
    fn read(&self, offset: u64) -> Result<FramePacket> {
        let base = self.end - self.output.len() as u64;
        let start = offset.clamp(base, self.end);
        let bytes: Vec<u8> = self
            .output
            .iter()
            .skip((start - base) as usize)
            .take(CHUNK)
            .copied()
            .collect();
        Ok(FramePacket::with_json(
            Channel::Shell,
            packet_kind::JOB_OUTPUT,
            &json!({
                "shell_id":self.id,"offset":start,"next":start+bytes.len() as u64,
                "end":self.end,"state":self.state,"code":self.code
            }),
            bytes,
        )?)
    }
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Request {
    shell_id: String,
    #[serde(default)]
    offset: u64,
}

impl Registry {
    fn status(&self, owner: &Owner, w: &Workspace, error: Option<String>) -> serde_json::Value {
        let jobs = self.0.lock().unwrap();
        let items: Vec<_> = jobs
            .iter()
            .filter(|j| j.visible(owner, w))
            .map(|j| {
                json!({
                    "shell_id":j.id,"tool":j.tool,"started_at":j.started_at,
                    "state":j.state,"code":j.code,"offset":j.end
                })
            })
            .collect();
        let mut status = json!({"jobs":items});
        if let Some(msg) = error {
            status["error"] = json!(msg);
        }
        status
    }
    fn start(
        &self,
        owner: &Owner,
        w: &Workspace,
        deadline: OperatorDeadline,
        m: Open,
    ) -> Result<()> {
        let id = &m.shell_id;
        if id.is_empty()
            || id.len() > 64
            || !id
                .bytes()
                .all(|c| c.is_ascii_alphanumeric() || b"-_".contains(&c))
            || m.prompt.is_none()
        {
            bail!("reviewed prompt and task ID required")
        }
        let cmd = w.command(&m)?;
        let mut jobs = self.0.lock().unwrap();
        if jobs.iter().any(|j| j.id == *id) {
            bail!("task ID already used")
        }
        if jobs
            .iter()
            .any(|j| j.tool == m.tool && j.state == "running")
        {
            bail!("agent already has a running task")
        }
        let ttl = if owner.paired() {
            MAX_RUNTIME
        } else {
            deadline.remaining().min(MAX_RUNTIME)
        };
        if deadline.remaining().is_zero() {
            bail!("operator grant expired")
        }
        let started_at = SystemTime::now().duration_since(UNIX_EPOCH)?.as_secs();
        let (events, rx) = mpsc::channel(16);
        let mut shells = ShellManager::new(events);
        shells.open_command(id, m.cols, m.rows, cmd)?;
        let mut writer = shells.take_job_writer(id)?;
        let (input, mut writes) = mpsc::channel::<Vec<u8>>(8);
        std::thread::Builder::new()
            .name("aether-input".into())
            .spawn(move || {
                while let Some(bytes) = writes.blocking_recv() {
                    if writer
                        .write_all(&bytes)
                        .and_then(|_| writer.flush())
                        .is_err()
                    {
                        break;
                    }
                }
            })?;
        if jobs.len() >= HISTORY {
            let index = jobs
                .iter()
                .position(|j| j.state != "running")
                .context("task history full")?;
            jobs.remove(index);
        }
        let (stop, cancel) = oneshot::channel();
        jobs.push_back(Job {
            id: id.clone(),
            tool: m.tool,
            owner: owner.clone(),
            project: w.root.clone(),
            started_at,
            output: VecDeque::new(),
            end: 0,
            state: "running",
            code: None,
            stop: Some(stop),
            input: Some(input),
        });
        let worker = Worker {
            registry: Arc::downgrade(&self.0),
            owner: owner.clone(),
            id: id.clone(),
            shells,
            rx,
            cancel,
        };
        tokio::spawn(worker.run(ttl, deadline));
        Ok(())
    }
    fn request(
        &self,
        owner: &Owner,
        w: &Workspace,
        deadline: OperatorDeadline,
        p: FramePacket,
    ) -> Result<Option<FramePacket>> {
        if p.meta_json.len() > 32768
            || p.payload.len() > CHUNK
            || (p.kind != packet_kind::JOB_INPUT && !p.payload.is_empty())
        {
            bail!("invalid task request")
        }
        match p.kind {
            packet_kind::JOB_START => self.start(owner, w, deadline, p.parse_meta::<Open>()?)?,
            packet_kind::JOB_LIST => (),
            _ => {
                let m = p.parse_meta::<Request>()?;
                let mut jobs = self.0.lock().unwrap();
                let j = jobs
                    .iter_mut()
                    .find(|j| j.id == m.shell_id && j.visible(owner, w))
                    .context("task unavailable")?;
                match p.kind {
                    packet_kind::JOB_READ => return j.read(m.offset).map(Some),
                    packet_kind::JOB_INPUT if j.stop.is_some() => j
                        .input
                        .as_ref()
                        .context("task ended")?
                        .try_send(p.payload)
                        .map_err(|_| anyhow!("task input unavailable"))?,
                    packet_kind::JOB_STOP => {
                        if let Some(stop) = j.stop.take() {
                            let _ = stop.send(());
                        }
                    }
                    _ => bail!("task unavailable"),
                }
            }
        }
        Ok(None)
    }
}

struct Worker {
    registry: std::sync::Weak<Mutex<VecDeque<Job>>>,
    owner: Owner,
    id: String,
    shells: ShellManager,
    rx: mpsc::Receiver<ShellEvent>,
    cancel: oneshot::Receiver<()>,
}

impl Worker {
    fn update(&self, change: impl FnOnce(&mut Job)) {
        if let Some(store) = self.registry.upgrade() {
            let mut jobs = store.lock().unwrap();
            if let Some(j) = jobs
                .iter_mut()
                .find(|j| j.id == self.id && j.owner == self.owner)
            {
                change(j)
            }
        }
    }
    async fn run(mut self, ttl: Duration, deadline: OperatorDeadline) {
        let mut check = tokio::time::interval(Duration::from_secs(1));
        check.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Skip);
        let timeout = tokio::time::sleep(ttl);
        tokio::pin!(timeout);
        let (state, code) = loop {
            tokio::select! {
                biased;
                _=&mut self.cancel=>break ("cancelled",None),
                _=&mut timeout=>break ("cancelled",None),
                _=check.tick()=>{
                    if (!self.owner.paired() && deadline.remaining().is_zero()) || !self.owner.valid().await {
                        if let Some(store)=self.registry.upgrade(){
                            store.lock().unwrap().retain(|j|j.owner!=self.owner);
                        }
                        return;
                    }
                }
                event=self.rx.recv()=>match event{
                    Some(ShellEvent::Data{data,..})=>self.update(|j|j.append(&data)),
                    Some(ShellEvent::Exit{code,..})=>break (if code==Some(0){"completed"}else{"failed"},code),
                    None=>break ("failed",None),
                }
            }
        };
        self.shells.close_all();
        self.update(|j| {
            j.state = state;
            j.code = code;
            j.stop = None;
            j.input = None;
        });
    }
}

pub(super) async fn handle(ctx: &SessionContext, p: FramePacket) {
    let (Some(owner), Some(w), Some(deadline)) = (&ctx.owner, &ctx.workspace, ctx.deadline) else {
        return;
    };
    let input = p.kind == packet_kind::JOB_INPUT;
    let error = match ctx.jobs.request(owner, w, deadline, p) {
        Ok(Some(packet)) => {
            ctx.sender.send(&packet).await;
            return;
        }
        Ok(None) if input => return,
        Ok(None) => None,
        Err(e) => Some(e.to_string()),
    };
    let status = ctx.jobs.status(owner, w, error);
    ctx.sender
        .send_json(Channel::Shell, packet_kind::JOB_STATUS, status)
        .await;
}

#[cfg(all(test, unix))]
mod tests {
    use super::*;
    use base64::{Engine, engine::general_purpose::STANDARD};
    use std::{fs, os::unix::fs::PermissionsExt};

    fn fixture(script: &str) -> (tempfile::TempDir, Owner, Workspace, OperatorDeadline) {
        let dir = tempfile::tempdir().unwrap();
        let project = dir.path().join("work");
        fs::create_dir(&project).unwrap();
        let path = dir.path().join("pin");
        let key = SigningKey::from_bytes(&[3; 32]).verifying_key();
        fs::write(
            &path,
            json!({"device":STANDARD.encode([2;32]),"operator":STANDARD.encode(key.to_bytes())})
                .to_string(),
        )
        .unwrap();
        let owner = Owner::fixture(path, [2; 32]);
        let exe = dir.path().join("codex");
        fs::write(&exe, format!("#!/bin/sh\n{script}\n")).unwrap();
        fs::set_permissions(exe, fs::Permissions::from_mode(0o700)).unwrap();
        let w = Workspace::from_dirs(project, vec![dir.path().to_owned()], Some("codex")).unwrap();
        let deadline = OperatorDeadline::new(
            SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .unwrap()
                .as_secs()
                + 60,
        )
        .unwrap();
        (dir, owner, w, deadline)
    }
    fn start() -> Open {
        serde_json::from_value(json!({"shell_id":"job-1","tool":"codex","prompt":"test","resume":false,"cols":80,"rows":24})).unwrap()
    }
    fn packet(kind: u8) -> FramePacket {
        FramePacket::with_json(Channel::Shell, kind, &json!({"shell_id":"job-1"}), vec![]).unwrap()
    }
    async fn wait_for(done: impl Fn() -> bool) {
        tokio::time::timeout(Duration::from_secs(8), async {
            while !done() {
                tokio::time::sleep(Duration::from_millis(30)).await;
            }
        })
        .await
        .unwrap()
    }
    #[tokio::test]
    async fn detached_job_retains_exit_and_scopes_history() {
        let (_dir, owner, w, d) = fixture("echo progress; sleep 0.2; echo result; exit 0");
        let (_other, second, _, _) = fixture("exit 1");
        let runtime = Registry::default();
        let session = runtime.clone();
        session.start(&owner, &w, d, start()).unwrap();
        assert!(session.start(&owner, &w, d, start()).is_err());
        drop(session);
        wait_for(|| runtime.status(&owner, &w, None)["jobs"][0]["state"] == "completed").await;
        let session = runtime.clone();
        assert!(
            session
                .request(&second, &w, d, packet(packet_kind::JOB_READ))
                .is_err()
        );
        assert_eq!(session.status(&second, &w, None)["jobs"], json!([]));
        let p = session
            .request(&owner, &w, d, packet(packet_kind::JOB_READ))
            .unwrap()
            .unwrap();
        let text = String::from_utf8(p.payload).unwrap();
        assert!(text.contains("progress") && text.contains("result"));
        let mut jobs = runtime.0.lock().unwrap();
        let job = &mut jobs[0];
        job.append(&vec![42; TAIL + 17]);
        let chunk = job.read(0).unwrap();
        assert_eq!(chunk.payload.len(), CHUNK);
        assert_eq!(
            chunk.parse_meta::<serde_json::Value>().unwrap()["offset"],
            job.end - TAIL as u64
        );
    }
    #[tokio::test]
    async fn pin_revocation_stops_detached_job() {
        let (dir, owner, w, d) = fixture("echo running; exec sleep 30");
        let runtime = Registry::default();
        runtime.start(&owner, &w, d, start()).unwrap();
        wait_for(|| runtime.0.lock().unwrap()[0].end > 0).await;
        fs::remove_file(dir.path().join("pin")).unwrap();
        wait_for(|| runtime.0.lock().unwrap().is_empty()).await;
    }
    #[tokio::test]
    async fn stop_is_explicit_and_preserves_history() {
        let (_dir, owner, w, d) = fixture("echo running; exec sleep 30");
        let runtime = Registry::default();
        runtime.start(&owner, &w, d, start()).unwrap();
        wait_for(|| runtime.0.lock().unwrap()[0].end > 0).await;
        runtime
            .request(&owner, &w, d, packet(packet_kind::JOB_STOP))
            .unwrap();
        wait_for(|| runtime.status(&owner, &w, None)["jobs"][0]["state"] == "cancelled").await;
        assert!(
            runtime
                .request(&owner, &w, d, packet(packet_kind::JOB_INPUT))
                .is_err()
        );
    }
}
