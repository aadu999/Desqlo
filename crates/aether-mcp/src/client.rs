use crate::fleet::{Access, FleetPolicy};
use std::collections::BTreeSet;
use std::time::Duration;

use aether_state::{
    ActionRequest, ActionResult, ApprovalRequest, ControlLease, ControlMode, EnvironmentSnapshot,
    SemanticNode, SemanticQuery, TaskBudget, TaskRecord, TaskState,
};
use anyhow::{Context, Result, anyhow, bail};
use base64::Engine as _;
use base64::engine::general_purpose::STANDARD as B64;
use desqlo_proto::{
    BINARY_ENVELOPE_MAGIC, Channel, DisplayInfo, EphemeralSecret, FramePacket,
    MAX_FILE_CHUNK_BYTES, RecvCipher, RelayWireMsg, SendCipher, SessionCipher, VerifyingKey,
    X25519PublicKey, decode_binary_envelope, ed25519_fingerprint, encode_binary_envelope,
    packet_kind, verify_handshake,
};
use futures_util::{SinkExt, StreamExt};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use tokio::net::TcpStream;
use tokio_tungstenite::tungstenite::Message;
use tokio_tungstenite::tungstenite::client::IntoClientRequest;
use tokio_tungstenite::{MaybeTlsStream, WebSocketStream, connect_async};
use url::Url;
use uuid::Uuid;

type Ws = WebSocketStream<MaybeTlsStream<TcpStream>>;

const RPC_TIMEOUT: Duration = Duration::from_secs(10);

#[derive(Clone)]
pub struct ClientConfig {
    pub server_url: String,
    pub username: String,
    pub password: String,
    pub expected_fingerprint: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct DeviceSummary {
    #[serde(default)]
    pub alerts: Option<Vec<desqlo_proto::monitor::Alert>>,
    #[serde(default)]
    pub test_runs: Vec<desqlo_proto::monitor::TestRun>,
    #[serde(default)]
    pub last_seen_at: Option<i64>,
    pub id: String,
    pub label: String,
    pub ed25519_pk_b64: String,
    pub fingerprint: String,
    pub hostname: String,
    pub os: String,
    pub online: bool,
    #[serde(default)]
    pub quarantined: bool,
    pub capabilities: Vec<String>,
    pub displays: Vec<DisplayInfo>,
}

impl DeviceSummary {
    fn public_key(&self) -> Result<[u8; 32]> {
        B64.decode(self.ed25519_pk_b64.trim())?
            .try_into()
            .map_err(|_| anyhow!("invalid device public key length"))
    }
}

struct ActiveE2ee {
    device_id: String,
    session_id: String,
    fingerprint: String,
    extensions: Vec<String>,
    ws: Ws,
    send: SendCipher,
    recv: RecvCipher,
    next_req_id: u64,
    observer: bool,
    local_observer: bool,
    open_shells: BTreeSet<String>,
}

pub struct DesqloClient {
    config: ClientConfig,
    fleet: Option<FleetPolicy>,
    http: ureq::Agent,
    cookie: Option<String>,
    session: Option<ActiveE2ee>,
}

impl DesqloClient {
    pub fn new(config: ClientConfig) -> Self {
        let http = ureq::Agent::config_builder()
            .http_status_as_error(false)
            .max_redirects(0)
            .timeout_global(Some(Duration::from_secs(10)))
            .build()
            .into();
        Self {
            config,
            fleet: None,
            http,
            cookie: None,
            session: None,
        }
    }

    pub fn with_fleet(config: ClientConfig, fleet: FleetPolicy) -> Result<Self> {
        anyhow::ensure!(
            config.expected_fingerprint.is_none(),
            "choose either a fleet policy or a single device fingerprint"
        );
        let mut client = Self::new(config);
        client.fleet = Some(fleet);
        Ok(client)
    }

    pub fn active_device(&self) -> Option<(&str, &str, &[String])> {
        self.session.as_ref().map(|s| {
            (
                s.device_id.as_str(),
                s.fingerprint.as_str(),
                s.extensions.as_slice(),
            )
        })
    }

    fn base_http_url(&self) -> Result<String> {
        let parsed = Url::parse(self.config.server_url.trim()).context("invalid server URL")?;
        anyhow::ensure!(
            parsed.username().is_empty() && parsed.password().is_none(),
            "server URL must not contain credentials"
        );
        let scheme = match parsed.scheme() {
            "https" | "wss" => "https",
            "http" | "ws" => "http",
            other => bail!("unsupported URL scheme '{other}' (expected https:// or http://)"),
        };
        let host = parsed
            .host_str()
            .ok_or_else(|| anyhow!("server URL missing host"))?;
        if scheme == "http"
            && !matches!(parsed.host(), Some(url::Host::Ipv4(ip)) if ip.is_loopback())
            && !matches!(parsed.host(), Some(url::Host::Ipv6(ip)) if ip.is_loopback())
            && host != "localhost"
        {
            bail!("HTTPS required outside loopback");
        }
        let port_part = parsed.port().map(|p| format!(":{p}")).unwrap_or_default();
        Ok(format!("{scheme}://{host}{port_part}"))
    }

    fn ws_viewer_url(&self, device_id: &str) -> Result<String> {
        let base = self.base_http_url()?;
        let ws_base = if let Some(rest) = base.strip_prefix("https://") {
            format!("wss://{rest}")
        } else if let Some(rest) = base.strip_prefix("http://") {
            format!("ws://{rest}")
        } else {
            bail!("unexpected base URL {base}");
        };
        Ok(format!("{ws_base}/ws/viewer/{device_id}"))
    }

    async fn ensure_cookie(&mut self) -> Result<String> {
        if let Some(ref cookie) = self.cookie {
            return Ok(cookie.clone());
        }
        let base = self.base_http_url()?;
        let http = self.http.clone();
        let username = self.config.username.clone();
        let password = self.config.password.clone();
        let cookie = tokio::task::spawn_blocking(move || -> Result<String> {
            let mut res = http
                .post(format!("{base}/api/auth/login/password"))
                .send_json(json!({ "username": username, "password": password }))
                .context("POST /api/auth/login/password")?;
            let status = res.status().as_u16();
            if status != 200 {
                let body = res.body_mut().read_to_string().unwrap_or_default();
                bail!("server login returned HTTP {status}: {body}");
            }
            let set_cookie = res
                .headers()
                .get("set-cookie")
                .and_then(|v| v.to_str().ok())
                .ok_or_else(|| anyhow!("login response missing Set-Cookie header"))?;
            let pair = set_cookie
                .split(';')
                .next()
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .ok_or_else(|| anyhow!("malformed Set-Cookie header"))?;
            Ok(pair.to_string())
        })
        .await??;
        self.cookie = Some(cookie.clone());
        Ok(cookie)
    }

    pub(crate) fn missing_targets(&self, devices: &[DeviceSummary]) -> Vec<String> {
        let observed: BTreeSet<_> = devices.iter().map(|d| &d.id).collect();
        self.fleet
            .iter()
            .flat_map(FleetPolicy::ids)
            .filter(|id| !observed.contains(id))
            .cloned()
            .collect()
    }

    pub(crate) async fn rollout_gate(&mut self) -> Result<Value> {
        anyhow::ensure!(self.fleet.is_some(), "local fleet policy required");
        let devices = self
            .list_devices()
            .await
            .map_err(|_| anyhow!("inventory unavailable"))?;
        let now = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)?
            .as_secs() as i64;
        self.fleet.as_ref().unwrap().gate(&devices, now)
    }

    pub async fn list_devices(&mut self) -> Result<Vec<DeviceSummary>> {
        let cookie = self.ensure_cookie().await?;
        let base = self.base_http_url()?;
        let http = self.http.clone();
        let mut devices = tokio::task::spawn_blocking(move || -> Result<Vec<DeviceSummary>> {
            let mut res = http
                .get(format!("{base}/api/devices"))
                .header("Cookie", &cookie)
                .call()
                .context("GET /api/devices")?;
            let status = res.status().as_u16();
            let text = res.body_mut().read_to_string().unwrap_or_default();
            if status != 200 {
                bail!("GET /api/devices returned HTTP {status}: {text}");
            }
            Ok(serde_json::from_str(&text)?)
        })
        .await??;
        devices.retain_mut(|device| {
            let pin = match &self.fleet {
                Some(fleet) => match fleet.get(&device.id) {
                    Some(entry) => Some(entry.fingerprint.as_str()),
                    None => return false,
                },
                None => self.config.expected_fingerprint.as_deref(),
            };
            let Ok(key) = device.public_key() else {
                return false;
            };
            device.fingerprint = ed25519_fingerprint(&key);
            pin.is_none_or(|expected| device.fingerprint.eq_ignore_ascii_case(expected.trim()))
        });
        Ok(devices)
    }

    pub async fn connect_device(
        &mut self,
        device_id: &str,
        expected_fingerprint: Option<&str>,
    ) -> Result<(String, Vec<String>)> {
        let (pin, local_observer) = if let Some(fleet) = &self.fleet {
            let entry = fleet
                .get(device_id)
                .context("device denied by local policy")?;
            (
                entry.fingerprint.clone(),
                matches!(entry.access, Access::Observer),
            )
        } else {
            (
                self.config
                    .expected_fingerprint
                    .clone()
                    .context("configure a local fingerprint or fleet policy before connecting")?,
                false,
            )
        };
        if let Some(requested) = expected_fingerprint
            && !pin.trim().eq_ignore_ascii_case(requested.trim())
        {
            bail!("tool fingerprint conflicts with local policy");
        }
        let devices = self.list_devices().await?;
        let dev = devices
            .into_iter()
            .find(|d| d.id == device_id)
            .ok_or_else(|| {
                anyhow!("device unavailable or fingerprint mismatch; check local policy")
            })?;
        if dev.quarantined {
            bail!("device key quarantined by relay policy");
        }
        if !dev.online {
            bail!("device '{device_id}' ({}) is currently offline", dev.label);
        }

        let pk_bytes = dev.public_key()?;
        let verifying_key = VerifyingKey::from_bytes(&pk_bytes)?;
        let fp = ed25519_fingerprint(&pk_bytes);
        anyhow::ensure!(
            fp.eq_ignore_ascii_case(pin.trim()),
            "device fingerprint mismatch"
        );
        self.close_session().await;
        let cookie = self.ensure_cookie().await?;
        let ws_url = self.ws_viewer_url(device_id)?;
        let mut req = ws_url.as_str().into_client_request()?;
        req.headers_mut().insert("Cookie", cookie.parse()?);
        let (mut ws, _) = connect_async(req)
            .await
            .with_context(|| format!("connecting WebSocket {ws_url}"))?;

        let session_id = Uuid::new_v4().to_string();
        let eph_sk = EphemeralSecret::random();
        let viewer_eph_pk = X25519PublicKey::from(&eph_sk).to_bytes();
        let mut session_nonce = [0u8; 16];
        getrandom::fill(&mut session_nonce)
            .map_err(|e| anyhow!("RNG failure for session nonce: {e}"))?;

        let open_json = serde_json::to_string(&RelayWireMsg::OpenSession {
            session_id: session_id.clone(),
            viewer_eph_pk,
            session_nonce,
        })?;
        ws.send(Message::Text(open_json.into())).await?;

        let ack = tokio::time::timeout(RPC_TIMEOUT, async {
            while let Some(frame) = ws.next().await {
                let msg = frame?;
                if let Some(RelayWireMsg::HandshakeAck {
                    session_id: sid,
                    agent_eph_pk,
                    signature,
                }) = decode_relay_msg(msg)?
                    && sid == session_id
                {
                    return Ok::<_, anyhow::Error>((agent_eph_pk, signature));
                }
            }
            bail!("relay closed before HandshakeAck")
        })
        .await
        .context("timed out waiting for E2EE HandshakeAck")??;

        verify_handshake(
            &verifying_key,
            &session_id,
            &viewer_eph_pk,
            &ack.0,
            &session_nonce,
            &ack.1,
        )?;
        let cipher = SessionCipher::new_initiator(eph_sk, &ack.0, &session_nonce)?;
        let (send, recv) = cipher.split();

        let mut active = ActiveE2ee {
            device_id: device_id.to_string(),
            session_id,
            fingerprint: fp.clone(),
            extensions: Vec::new(),
            ws,
            send,
            recv,
            next_req_id: 1,
            observer: true,
            local_observer,
            open_shells: BTreeSet::new(),
        };

        // Read initial SESSION_INFO from Control channel.
        let pkt = recv_packet(&mut active).await?;
        anyhow::ensure!(
            pkt.channel == Channel::Control && pkt.kind == packet_kind::SESSION_INFO,
            "missing session info"
        );
        {
            let meta: Value = pkt.parse_meta()?;
            active.observer = local_observer
                || meta["capabilities"].as_array().is_none_or(|caps| {
                    caps.iter().any(|cap| cap == "observer")
                        || !caps.iter().any(|cap| cap == "shell")
                });
            if let Some(arr) = meta.get("extensions").and_then(|v| v.as_array()) {
                active.extensions = arr
                    .iter()
                    .filter_map(|v| v.as_str().map(str::to_string))
                    .collect();
            }
        }
        let exts = active.extensions.clone();
        self.session = Some(active);
        Ok((fp, exts))
    }

    pub async fn close_session(&mut self) {
        if let Some(mut s) = self.session.take() {
            let msg = RelayWireMsg::SessionClosed {
                session_id: s.session_id,
                reason: "mcp closed".into(),
            };
            if let Ok(json) = serde_json::to_string(&msg) {
                let _ = s.ws.send(Message::Text(json.into())).await;
            }
            let _ = s.ws.close(None).await;
        }
    }

    pub fn is_observer(&self) -> bool {
        self.session.as_ref().is_some_and(|s| s.observer)
    }

    fn require_operator(&mut self) -> Result<&mut ActiveE2ee> {
        let session = self.require_session()?;
        if session.observer {
            bail!("session is in observer mode");
        }
        Ok(session)
    }

    fn require_session(&mut self) -> Result<&mut ActiveE2ee> {
        self.session.as_mut().ok_or_else(|| {
            anyhow!("no active device session; call connect_device(device_id) first")
        })
    }

    pub async fn semantic_query(
        &mut self,
        query: SemanticQuery,
    ) -> Result<(EnvironmentSnapshot, Vec<SemanticNode>)> {
        let meta = self.semantic_metadata(query).await?;
        let snap: EnvironmentSnapshot = serde_json::from_value(meta["snapshot"].clone())?;
        let nodes: Vec<SemanticNode> = serde_json::from_value(meta["nodes"].clone())?;
        Ok((snap, nodes))
    }

    async fn semantic_metadata(&mut self, query: SemanticQuery) -> Result<Value> {
        let s = self.require_session()?;
        let req_id = next_id(s);
        send_json(
            s,
            Channel::Semantic,
            packet_kind::SEMANTIC_QUERY,
            json!({ "req_id": req_id, "query": query }),
        )
        .await?;
        let pkt = wait_for_packet(s, |p| {
            p.channel == Channel::Semantic
                && p.kind == packet_kind::SEMANTIC_QUERY_RESULT
                && p.parse_meta::<Value>()
                    .is_ok_and(|v| v["req_id"].as_u64() == Some(req_id))
        })
        .await?;
        Ok(pkt.parse_meta()?)
    }

    pub async fn set_lease(
        &mut self,
        owner_id: &str,
        mode: ControlMode,
        ttl_ms: u64,
        release: bool,
    ) -> Result<ControlLease> {
        let s = self.require_operator()?;
        let req_id = next_id(s);
        send_json(
            s,
            Channel::Action,
            packet_kind::LEASE_REQUEST,
            json!({
                "req_id": req_id,
                "owner_id": owner_id,
                "mode": mode,
                "ttl_ms": ttl_ms,
                "release": release,
            }),
        )
        .await?;
        let pkt = wait_for_packet(s, |p| {
            p.channel == Channel::Action
                && p.kind == packet_kind::LEASE_STATE
                && p.parse_meta::<Value>()
                    .is_ok_and(|v| v["req_id"].as_u64() == Some(req_id))
        })
        .await?;
        let meta: Value = pkt.parse_meta()?;
        if meta["ok"].as_bool() != Some(true) {
            bail!(
                "lease operation denied: {}",
                meta["error"].as_str().unwrap_or("unknown error")
            );
        }
        Ok(serde_json::from_value(meta["lease"].clone())?)
    }

    pub async fn execute_action(&mut self, req: ActionRequest) -> Result<ActionResult> {
        let s = self.require_session()?;
        if s.local_observer
            && !matches!(
                req.operation,
                aether_state::ActionOperation::ObserveSnapshot
                    | aether_state::ActionOperation::ObserveRegion { .. }
            )
        {
            bail!("action denied by local observer policy");
        }
        let action_id = req.action_id.clone();
        send_json(
            s,
            Channel::Action,
            packet_kind::ACTION_REQUEST,
            serde_json::to_value(&req)?,
        )
        .await?;
        let pkt = wait_for_packet(s, |p| {
            p.channel == Channel::Action
                && p.kind == packet_kind::ACTION_RESULT
                && p.parse_meta::<Value>()
                    .is_ok_and(|v| v["action_id"].as_str() == Some(action_id.as_str()))
        })
        .await?;
        Ok(pkt.parse_meta()?)
    }

    pub async fn create_task(
        &mut self,
        task_id: &str,
        principal_id: &str,
        description: &str,
        budget: TaskBudget,
        require_approval: bool,
    ) -> Result<TaskRecord> {
        let s = self.require_session()?;
        send_json(
            s,
            Channel::Action,
            packet_kind::TASK_UPDATE,
            json!({
                "task_id": task_id,
                "principal_id": principal_id,
                "description": description,
                "budget": budget,
                "require_approval": require_approval,
            }),
        )
        .await?;
        let pkt = wait_for_packet(s, |p| {
            p.channel == Channel::Action
                && p.kind == packet_kind::TASK_UPDATE
                && p.parse_meta::<Value>()
                    .is_ok_and(|v| v["task"]["task_id"].as_str() == Some(task_id))
        })
        .await?;
        let meta: Value = pkt.parse_meta()?;
        if meta["ok"].as_bool() != Some(true) {
            bail!(
                "create_task failed: {}",
                meta["error"].as_str().unwrap_or("unknown error")
            );
        }
        Ok(serde_json::from_value(meta["task"].clone())?)
    }

    /// Query task status by sending a TASK_UPDATE with `query: true`.
    /// The agent echoes back the current task record without mutation.
    pub async fn get_task_status(&mut self, task_id: &str) -> Result<TaskRecord> {
        let s = self.require_session()?;
        send_json(
            s,
            Channel::Action,
            packet_kind::TASK_UPDATE,
            json!({
                "task_id": task_id,
                "query": true,
            }),
        )
        .await?;
        let pkt = wait_for_packet(s, |p| {
            p.channel == Channel::Action && p.kind == packet_kind::TASK_UPDATE
        })
        .await?;
        let meta: Value = pkt.parse_meta()?;
        if meta["ok"].as_bool() != Some(true) {
            bail!(
                "get_task_status failed: {}",
                meta["error"].as_str().unwrap_or("task not found")
            );
        }
        Ok(serde_json::from_value(meta["task"].clone())?)
    }

    pub async fn transition_task(
        &mut self,
        task_id: &str,
        new_state: TaskState,
    ) -> Result<TaskRecord> {
        let s = self.require_session()?;
        send_json(
            s,
            Channel::Action,
            packet_kind::TASK_UPDATE,
            json!({
                "task_id": task_id,
                "new_state": new_state,
            }),
        )
        .await?;
        let pkt = wait_for_packet(s, |p| {
            p.channel == Channel::Action
                && p.kind == packet_kind::TASK_UPDATE
                && p.parse_meta::<Value>().is_ok_and(|v| {
                    v["task"]["task_id"].as_str() == Some(task_id) || v["ok"] == json!(false)
                })
        })
        .await?;
        let meta: Value = pkt.parse_meta()?;
        if meta["ok"].as_bool() != Some(true) {
            bail!(
                "transition_task failed: {}",
                meta["error"].as_str().unwrap_or("unknown error")
            );
        }
        Ok(serde_json::from_value(meta["task"].clone())?)
    }

    pub async fn list_approvals(&mut self) -> Result<Vec<ApprovalRequest>> {
        let meta = self.semantic_metadata(SemanticQuery::default()).await?;
        Ok(serde_json::from_value(meta["approvals"].clone())?)
    }

    pub async fn request_approval(
        &mut self,
        approval_id: &str,
        task_id: &str,
        action_id: &str,
        principal_id: &str,
        summary: &str,
    ) -> Result<ApprovalRequest> {
        let s = self.require_operator()?;
        send_json(
            s,
            Channel::Action,
            packet_kind::APPROVAL_REQUEST,
            json!({
                "approval_id": approval_id,
                "task_id": task_id,
                "action_id": action_id,
                "principal_id": principal_id,
                "summary": summary,
            }),
        )
        .await?;
        let pkt = wait_for_packet(s, |p| {
            p.channel == Channel::Action && p.kind == packet_kind::APPROVAL_REQUEST
        })
        .await?;
        let meta: Value = pkt.parse_meta()?;
        if meta["ok"] == json!(false) {
            bail!(
                "request_approval failed: {}",
                meta["error"].as_str().unwrap_or("unknown error")
            );
        }
        Ok(serde_json::from_value(meta.clone())?)
    }

    pub async fn decide_approval(
        &mut self,
        approval_id: &str,
        approved: bool,
    ) -> Result<(ApprovalRequest, TaskRecord)> {
        let s = self.require_operator()?;
        send_json(
            s,
            Channel::Action,
            packet_kind::APPROVAL_DECISION,
            json!({
                "approval_id": approval_id,
                "approved": approved,
            }),
        )
        .await?;
        let pkt = wait_for_packet(s, |p| {
            p.channel == Channel::Action && p.kind == packet_kind::APPROVAL_DECISION
        })
        .await?;
        let meta: Value = pkt.parse_meta()?;
        if meta["ok"].as_bool() != Some(true) {
            bail!(
                "decide_approval failed: {}",
                meta["error"].as_str().unwrap_or("unknown error")
            );
        }
        let approval: ApprovalRequest = serde_json::from_value(meta["approval"].clone())?;
        let task: TaskRecord = serde_json::from_value(meta["task"].clone())?;
        Ok((approval, task))
    }

    pub async fn subscribe_events(&mut self) -> Result<()> {
        let s = self.require_session()?;
        send_json(
            s,
            Channel::Semantic,
            packet_kind::SEMANTIC_SUBSCRIBE,
            json!({ "subscribe": true }),
        )
        .await?;
        Ok(())
    }

    pub async fn poll_events(&mut self, timeout: Duration) -> Result<Vec<Value>> {
        let s = self.require_session()?;
        let mut events = Vec::new();
        let deadline = tokio::time::Instant::now() + timeout;
        loop {
            let remaining = deadline.saturating_duration_since(tokio::time::Instant::now());
            if remaining.is_zero() {
                break;
            }
            match tokio::time::timeout(remaining, recv_packet(s)).await {
                Ok(Ok(pkt)) => {
                    let meta: Value = pkt.parse_meta().unwrap_or(Value::Null);
                    let event = json!({
                        "channel": pkt.channel as u8,
                        "kind": pkt.kind,
                        "meta": meta,
                    });
                    events.push(event);
                }
                _ => break,
            }
        }
        Ok(events)
    }

    pub async fn list_files(&mut self, path: Option<&str>) -> Result<Value> {
        let s = self.require_operator()?;
        let req_id = next_id(s);
        send_json(
            s,
            Channel::Files,
            packet_kind::FILE_LIST_DIR,
            json!({ "req_id": req_id, "path": path }),
        )
        .await?;
        let pkt = wait_file_reply(s, req_id).await?;
        Ok(pkt.parse_meta()?)
    }

    pub async fn read_file_chunk(
        &mut self,
        path: &str,
        offset: u64,
        len: u32,
    ) -> Result<(Value, Vec<u8>)> {
        if len as usize > MAX_FILE_CHUNK_BYTES {
            bail!("len {len} exceeds MAX_FILE_CHUNK_BYTES ({MAX_FILE_CHUNK_BYTES})");
        }
        let s = self.require_operator()?;
        let req_id = next_id(s);
        send_json(
            s,
            Channel::Files,
            packet_kind::FILE_READ_CHUNK,
            json!({ "req_id": req_id, "path": path, "offset": offset, "len": len }),
        )
        .await?;
        let pkt = wait_file_reply(s, req_id).await?;
        Ok((pkt.parse_meta()?, pkt.payload))
    }

    pub async fn write_file_chunk(
        &mut self,
        path: &str,
        offset: u64,
        truncate: bool,
        data: Vec<u8>,
    ) -> Result<Value> {
        if data.len() > MAX_FILE_CHUNK_BYTES {
            bail!(
                "data length {} exceeds MAX_FILE_CHUNK_BYTES ({MAX_FILE_CHUNK_BYTES})",
                data.len()
            );
        }
        let s = self.require_operator()?;
        let req_id = next_id(s);
        let pkt = FramePacket::with_json(
            Channel::Files,
            packet_kind::FILE_WRITE_CHUNK,
            &json!({ "req_id": req_id, "path": path, "offset": offset, "truncate": truncate }),
            data,
        )?;
        send_packet(s, &pkt).await?;
        let reply = wait_file_reply(s, req_id).await?;
        Ok(reply.parse_meta()?)
    }

    pub async fn terminal_execute(
        &mut self,
        shell_id: &str,
        command: &str,
        collect_ms: u64,
    ) -> Result<String> {
        let s = self.require_operator()?;
        if !s.open_shells.contains(shell_id) {
            send_json(
                s,
                Channel::Shell,
                packet_kind::SHELL_OPEN,
                json!({ "shell_id": shell_id, "cols": 120, "rows": 32 }),
            )
            .await?;
            s.open_shells.insert(shell_id.to_string());
        }
        let mut bytes = command.as_bytes().to_vec();
        if !bytes.ends_with(b"\n") {
            bytes.push(b'\n');
        }
        let pkt = FramePacket::with_json(
            Channel::Shell,
            packet_kind::SHELL_DATA,
            &json!({ "shell_id": shell_id }),
            bytes,
        )?;
        send_packet(s, &pkt).await?;

        let mut out = Vec::new();
        let window = Duration::from_millis(collect_ms.clamp(50, 5_000));
        let deadline = tokio::time::Instant::now() + window;
        loop {
            let remaining = deadline.saturating_duration_since(tokio::time::Instant::now());
            if remaining.is_zero() || out.len() >= 64 * 1024 {
                break;
            }
            match tokio::time::timeout(remaining, recv_packet(s)).await {
                Ok(Ok(p)) => {
                    if p.channel == Channel::Shell
                        && p.kind == packet_kind::SHELL_DATA
                        && p.parse_meta::<Value>()
                            .is_ok_and(|v| v["shell_id"].as_str() == Some(shell_id))
                    {
                        out.extend_from_slice(&p.payload);
                    }
                }
                _ => break,
            }
        }
        Ok(String::from_utf8_lossy(&out).into_owned())
    }
}

fn next_id(s: &mut ActiveE2ee) -> u64 {
    let id = s.next_req_id;
    s.next_req_id = s.next_req_id.saturating_add(1);
    id
}

async fn send_json(s: &mut ActiveE2ee, ch: Channel, kind: u8, meta: Value) -> Result<()> {
    let pkt = FramePacket::with_json(ch, kind, &meta, Vec::new())?;
    send_packet(s, &pkt).await
}

async fn send_packet(s: &mut ActiveE2ee, pkt: &FramePacket) -> Result<()> {
    let env = s.send.encrypt(&pkt.encode_packet())?;
    let bin = encode_binary_envelope(&s.session_id, &env)?;
    s.ws.send(Message::Binary(bin.into())).await?;
    Ok(())
}

async fn recv_packet(s: &mut ActiveE2ee) -> Result<FramePacket> {
    tokio::time::timeout(RPC_TIMEOUT, async {
        while let Some(frame) = s.ws.next().await {
            let msg = frame?;
            if let Some(RelayWireMsg::RelayEnvelope {
                session_id,
                envelope,
            }) = decode_relay_msg(msg)?
                && session_id == s.session_id
            {
                let pt = s.recv.decrypt(&envelope)?;
                return Ok(FramePacket::decode_packet(&pt)?);
            }
        }
        bail!("viewer WebSocket closed")
    })
    .await
    .context("timed out waiting for E2EE packet")?
}

async fn wait_for_packet(
    s: &mut ActiveE2ee,
    mut pred: impl FnMut(&FramePacket) -> bool,
) -> Result<FramePacket> {
    tokio::time::timeout(RPC_TIMEOUT, async {
        loop {
            let pkt = recv_packet(s).await?;
            if pred(&pkt) {
                return Ok(pkt);
            }
        }
    })
    .await
    .context("timed out waiting for matching E2EE response")?
}

async fn wait_file_reply(s: &mut ActiveE2ee, req_id: u64) -> Result<FramePacket> {
    let pkt = wait_for_packet(s, |p| {
        p.channel == Channel::Files
            && matches!(p.kind, packet_kind::FILE_RESPONSE | packet_kind::FILE_ERROR)
            && p.parse_meta::<Value>()
                .is_ok_and(|v| v["req_id"].as_u64() == Some(req_id))
    })
    .await?;
    if pkt.kind == packet_kind::FILE_ERROR {
        let meta: Value = pkt.parse_meta().unwrap_or(Value::Null);
        bail!(
            "file error ({}): {}",
            meta["code"].as_str().unwrap_or("io"),
            meta["message"].as_str().unwrap_or("request failed")
        );
    }
    Ok(pkt)
}

fn decode_relay_msg(msg: Message) -> Result<Option<RelayWireMsg>> {
    match msg {
        Message::Text(txt) => Ok(Some(serde_json::from_str(&txt)?)),
        Message::Binary(bin) if bin.first() == Some(&BINARY_ENVELOPE_MAGIC) => {
            let (session_id, envelope) = decode_binary_envelope(&bin)?;
            Ok(Some(RelayWireMsg::RelayEnvelope {
                session_id,
                envelope,
            }))
        }
        Message::Binary(bin) => Ok(Some(serde_json::from_slice(&bin)?)),
        Message::Ping(_) | Message::Pong(_) => Ok(None),
        Message::Close(cf) => bail!("WebSocket closed: {cf:?}"),
        _ => Ok(None),
    }
}

#[cfg(test)]
mod trust_tests {
    use super::*;

    fn client(url: &str) -> DesqloClient {
        DesqloClient::new(ClientConfig {
            server_url: url.into(),
            username: "test".into(),
            password: String::new(),
            expected_fingerprint: None,
        })
    }

    #[test]
    fn only_loopback_can_use_cleartext() {
        for url in [
            "http://localhost:8090",
            "http://127.0.0.1",
            "ws://[::1]",
            "https://relay.example",
        ] {
            assert!(client(url).base_http_url().is_ok(), "{url}");
        }
        for url in [
            "http://localhost.example",
            "ws://relay.example",
            "https://user@relay.example",
        ] {
            assert!(client(url).base_http_url().is_err(), "{url}");
        }
    }

    #[tokio::test]
    async fn tool_pin_alone_cannot_establish_trust() {
        let error = client("https://relay.invalid")
            .connect_device("device", Some("tool-pin"))
            .await
            .unwrap_err();
        assert!(error.to_string().contains("local fingerprint"));
    }
}
