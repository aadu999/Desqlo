use serde::{Deserialize, Serialize, de::DeserializeOwned};
use thiserror::Error;

/// Maximum raw file chunk payload size (256 KiB) for Cloudflare Tunnel / WSS safety.
pub const MAX_FILE_CHUNK_BYTES: usize = 262_144;

/// Protocol and cryptographic errors returned by `desqlo-proto`.
#[derive(Debug, Clone, PartialEq, Eq, Error)]
pub enum ProtoError {
    #[error("packet too short: expected at least {expected} bytes, got {actual}")]
    PacketTooShort { expected: usize, actual: usize },

    #[error("invalid channel byte: {0}")]
    InvalidChannel(u8),

    #[error("truncated packet metadata: expected {expected} bytes, got {actual}")]
    TruncatedMetadata { expected: usize, actual: usize },

    #[error("invalid JSON payload: {0}")]
    InvalidJson(String),

    #[error("file chunk size {size} exceeds maximum {max}")]
    ChunkTooLarge { size: usize, max: usize },

    #[error("replayed or out-of-order envelope sequence")]
    Replay,

    #[error("cryptographic operation failed")]
    Crypto,

    #[error("invalid Ed25519 signature")]
    InvalidSignature,

    #[error("invalid key material: {0}")]
    InvalidKey(String),
}

/// Logical multiplexed channel identifier carried inside every `FramePacket`.
///
/// Channels `1..=5` are the baseline Desqlo channels. Channels `6..=8` are Aether
/// extensions (RFC-0001 §2) and are only used after the peer advertises the matching
/// extension token in `Control::SESSION_INFO`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[repr(u8)]
pub enum Channel {
    Screen = 1,
    Input = 2,
    Shell = 3,
    Files = 4,
    Control = 5,
    /// Semantic desktop observation (`"aether.semantic.v1"`).
    Semantic = 6,
    /// Leased, precondition-checked actions (`"aether.action.v1"`).
    Action = 7,
    /// Content-addressed visual tile cache (`"aether.visual_cache.v1"`, RFC-0001 §2.3).
    VisualCache = 8,
}

/// Extension token advertised in `SESSION_INFO.extensions` that enables
/// [`Channel::VisualCache`].
pub const VISUAL_CACHE_EXTENSION: &str = "aether.visual_cache.v1";

impl TryFrom<u8> for Channel {
    type Error = ProtoError;

    fn try_from(value: u8) -> Result<Self, Self::Error> {
        match value {
            1 => Ok(Self::Screen),
            2 => Ok(Self::Input),
            3 => Ok(Self::Shell),
            4 => Ok(Self::Files),
            5 => Ok(Self::Control),
            6 => Ok(Self::Semantic),
            7 => Ok(Self::Action),
            8 => Ok(Self::VisualCache),
            other => Err(ProtoError::InvalidChannel(other)),
        }
    }
}

impl From<Channel> for u8 {
    fn from(channel: Channel) -> Self {
        channel as u8
    }
}

/// Per-channel packet `kind` byte constants.
pub mod packet_kind {
    // Screen channel (1)
    pub const TILE_UPDATE: u8 = 1;
    pub const DISPLAY_LIST: u8 = 2;
    pub const SELECT_DISPLAY: u8 = 3;
    pub const REQUEST_KEYFRAME: u8 = 4;
    pub const FRAME_ACK: u8 = 5;
    pub const STREAM_STOP: u8 = 6;
    pub const FRAME_END: u8 = 7;

    // Input channel (2)
    pub const MOUSE_MOVE: u8 = 1;
    pub const MOUSE_BUTTON: u8 = 2;
    pub const MOUSE_WHEEL: u8 = 3;
    pub const KEY_EVENT: u8 = 4;
    pub const CLIPBOARD_SET: u8 = 5;
    pub const CLIPBOARD_TRANSFER: u8 = 6;

    // Shell channel (3)
    pub const SHELL_OPEN: u8 = 1;
    pub const SHELL_DATA: u8 = 2;
    pub const SHELL_RESIZE: u8 = 3;
    pub const SHELL_CLOSE: u8 = 4;
    pub const SHELL_EXIT: u8 = 5;
    pub const AGENT_OPEN: u8 = 6;
    pub const ENVIRONMENT: u8 = 7;
    pub const JOB_START: u8 = 8;
    pub const JOB_LIST: u8 = 9;
    pub const JOB_READ: u8 = 10;
    pub const JOB_INPUT: u8 = 11;
    pub const JOB_STOP: u8 = 12;
    pub const JOB_STATUS: u8 = 13;
    pub const JOB_OUTPUT: u8 = 14;

    // Files channel (4)
    pub const FILE_LIST_DIR: u8 = 1;
    pub const FILE_READ_CHUNK: u8 = 2;
    pub const FILE_WRITE_CHUNK: u8 = 3;
    pub const FILE_MKDIR: u8 = 4;
    pub const FILE_DELETE: u8 = 5;
    pub const FILE_RENAME: u8 = 6;
    pub const FILE_RESPONSE: u8 = 7;
    pub const FILE_ERROR: u8 = 8;

    // Control channel (5)
    pub const KEEPALIVE_PING: u8 = 1;
    pub const KEEPALIVE_PONG: u8 = 2;
    pub const HANDSHAKE_INIT: u8 = 3;
    pub const HANDSHAKE_ACK: u8 = 4;
    pub const SESSION_INFO: u8 = 5;
    pub const CAPABILITY_NEGOTIATE: u8 = 6;
    pub const DIRECT_BARRIER: u8 = 7;
    pub const DIRECT_HEARTBEAT: u8 = 8;
    pub const UDP_REQUEST: u8 = 200;
    pub const UDP_OFFER: u8 = 201;
    pub const UDP_ANSWER: u8 = 202;
    pub const OPERATOR_PROOF: u8 = 9;
    pub const AGENT_INVENTORY: u8 = 10;

    // Semantic channel (6)
    pub const SEMANTIC_SNAPSHOT: u8 = 1;
    pub const SEMANTIC_DELTA: u8 = 2;
    pub const SEMANTIC_QUERY: u8 = 3;
    pub const SEMANTIC_QUERY_RESULT: u8 = 4;
    pub const SEMANTIC_SUBSCRIBE: u8 = 5;
    pub const SEMANTIC_EVENT: u8 = 6;

    // Action channel (7)
    pub const ACTION_REQUEST: u8 = 1;
    pub const ACTION_RESULT: u8 = 2;
    pub const LEASE_REQUEST: u8 = 3;
    pub const LEASE_STATE: u8 = 4;
    pub const HUMAN_TAKEOVER: u8 = 5;
    pub const APPROVAL_REQUEST: u8 = 6;
    pub const APPROVAL_DECISION: u8 = 7;
    pub const TASK_UPDATE: u8 = 8;

    // VisualCache channel (8)
    /// Viewer -> agent: cache limits and supported tile codecs
    /// (`{"version":1,"max_entries":N,"max_bytes":B,"codecs":[..]}`). The agent replies
    /// with the same kind carrying the limits it accepted; both ends must use those limits.
    pub const CACHE_CAPS: u8 = 1;
    /// Agent -> viewer: an `aether_visual::codec` frame (ordered `DefineTile` / `RefTile` /
    /// `CopyRect` / `Evict` / `PutTile` ops terminated by `FRAME_END`) as the payload.
    pub const TILE_OP_BATCH: u8 = 2;
    /// Viewer -> agent: repair missing content ids / corrupt regions, or request a reset
    /// (fresh caches plus keyframe) without restarting the stream.
    pub const VISUAL_REPAIR_REQUEST: u8 = 3;
}

/// Binary packet carried inside an encrypted E2EE envelope:
/// `[channel: u8][kind: u8][meta_len: u32 BE][meta_json][payload]`
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FramePacket {
    pub channel: Channel,
    pub kind: u8,
    pub meta_json: Vec<u8>,
    pub payload: Vec<u8>,
}

impl FramePacket {
    /// Construct a `FramePacket` with JSON-serialized metadata and binary payload.
    pub fn with_json<T: Serialize>(
        channel: Channel,
        kind: u8,
        meta: &T,
        payload: Vec<u8>,
    ) -> Result<Self, ProtoError> {
        let meta_json =
            serde_json::to_vec(meta).map_err(|e| ProtoError::InvalidJson(e.to_string()))?;
        Ok(Self {
            channel,
            kind,
            meta_json,
            payload,
        })
    }

    /// Deserialize the `meta_json` field into `T`.
    pub fn parse_meta<T: DeserializeOwned>(&self) -> Result<T, ProtoError> {
        serde_json::from_slice(&self.meta_json).map_err(|e| ProtoError::InvalidJson(e.to_string()))
    }

    /// Encode this packet into `[channel: u8][kind: u8][meta_len: u32 BE][meta_json][payload]`.
    pub fn encode_packet(&self) -> Vec<u8> {
        let meta_len = u32::try_from(self.meta_json.len())
            .expect("FramePacket meta_json length exceeds u32::MAX");
        let mut out = Vec::with_capacity(6 + self.meta_json.len() + self.payload.len());
        out.push(self.channel as u8);
        out.push(self.kind);
        out.extend_from_slice(&meta_len.to_be_bytes());
        out.extend_from_slice(&self.meta_json);
        out.extend_from_slice(&self.payload);
        out
    }

    /// Decode a packet from `[channel: u8][kind: u8][meta_len: u32 BE][meta_json][payload]`.
    pub fn decode_packet(bytes: &[u8]) -> Result<Self, ProtoError> {
        if bytes.len() < 6 {
            return Err(ProtoError::PacketTooShort {
                expected: 6,
                actual: bytes.len(),
            });
        }

        let channel = Channel::try_from(bytes[0])?;
        let kind = bytes[1];
        let meta_len = u32::from_be_bytes([bytes[2], bytes[3], bytes[4], bytes[5]]) as usize;
        let rest = &bytes[6..];
        if rest.len() < meta_len {
            return Err(ProtoError::TruncatedMetadata {
                expected: meta_len,
                actual: rest.len(),
            });
        }

        let meta_json = rest[..meta_len].to_vec();
        let payload = rest[meta_len..].to_vec();

        Ok(Self {
            channel,
            kind,
            meta_json,
            payload,
        })
    }
}

/// Free-function wrapper for [`FramePacket::encode_packet`].
pub fn encode_packet(packet: &FramePacket) -> Vec<u8> {
    packet.encode_packet()
}

/// Free-function wrapper for [`FramePacket::decode_packet`].
pub fn decode_packet(bytes: &[u8]) -> Result<FramePacket, ProtoError> {
    FramePacket::decode_packet(bytes)
}

/// Monitor geometry advertised by `desqlo-agent`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct DisplayInfo {
    pub index: u32,
    pub name: String,
    pub width: u32,
    pub height: u32,
    pub is_primary: bool,
}

/// Pixel encoding format used for a dirty screen tile.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum TileEncoding {
    WebP,
    Jpeg,
    RawRgba,
}

/// JSON metadata accompanying a `TILE_UPDATE` frame packet.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct TileMeta {
    pub display_idx: u32,
    pub x: u32,
    pub y: u32,
    pub width: u32,
    pub height: u32,
    pub encoding: TileEncoding,
}

/// Opaque AES-256-GCM encrypted E2EE frame relayed by `desqlo-server`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct EncryptedEnvelope {
    pub seq: u64,
    pub ciphertext: Vec<u8>,
}

/// Control/relay envelope exchanged over WebSockets between agent, server, and viewer.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "type")]
pub enum RelayWireMsg {
    AgentAuthChallenge {
        nonce: [u8; 32],
    },
    AgentAuthResponse {
        device_id: String,
        signature: Vec<u8>,
        capabilities: Vec<String>,
        hostname: String,
        os: String,
        displays: Vec<DisplayInfo>,
    },
    TestReport {
        summary: String,
    },
    AgentStatusUpdate {
        capabilities: Vec<String>,
        displays: Vec<DisplayInfo>,
    },
    OpenSession {
        session_id: String,
        viewer_eph_pk: [u8; 32],
        session_nonce: [u8; 16],
    },
    HandshakeAck {
        session_id: String,
        agent_eph_pk: [u8; 32],
        signature: Vec<u8>,
    },
    RelayEnvelope {
        session_id: String,
        envelope: EncryptedEnvelope,
    },
    SessionClosed {
        session_id: String,
        reason: String,
    },
    TakeoverNotice {
        reason: String,
    },
    Ping,
    Pong,
}

/// Leading byte of a compact binary `RelayEnvelope` WebSocket frame.
///
/// JSON relay messages always start with `{`, so this byte cannot collide with them.
pub const BINARY_ENVELOPE_MAGIC: u8 = 0xE1;

/// Encode a `RelayEnvelope` as a compact binary WebSocket frame:
/// `[0xE1][sid_len: u8][session_id utf8][seq: u64 BE][ciphertext]`.
pub fn encode_binary_envelope(
    session_id: &str,
    envelope: &EncryptedEnvelope,
) -> Result<Vec<u8>, ProtoError> {
    let sid = session_id.as_bytes();
    let sid_len = u8::try_from(sid.len())
        .map_err(|_| ProtoError::InvalidJson("session_id longer than 255 bytes".to_string()))?;
    let mut out = Vec::with_capacity(2 + sid.len() + 8 + envelope.ciphertext.len());
    out.push(BINARY_ENVELOPE_MAGIC);
    out.push(sid_len);
    out.extend_from_slice(sid);
    out.extend_from_slice(&envelope.seq.to_be_bytes());
    out.extend_from_slice(&envelope.ciphertext);
    Ok(out)
}

/// Decode a compact binary `RelayEnvelope` frame produced by [`encode_binary_envelope`].
pub fn decode_binary_envelope(bytes: &[u8]) -> Result<(String, EncryptedEnvelope), ProtoError> {
    if bytes.len() < 2 {
        return Err(ProtoError::PacketTooShort {
            expected: 2,
            actual: bytes.len(),
        });
    }
    if bytes[0] != BINARY_ENVELOPE_MAGIC {
        return Err(ProtoError::InvalidChannel(bytes[0]));
    }
    let sid_len = bytes[1] as usize;
    let header_len = 2 + sid_len + 8;
    if bytes.len() < header_len {
        return Err(ProtoError::PacketTooShort {
            expected: header_len,
            actual: bytes.len(),
        });
    }
    let session_id = std::str::from_utf8(&bytes[2..2 + sid_len])
        .map_err(|e| ProtoError::InvalidJson(e.to_string()))?
        .to_string();
    let mut seq_bytes = [0u8; 8];
    seq_bytes.copy_from_slice(&bytes[2 + sid_len..header_len]);
    Ok((
        session_id,
        EncryptedEnvelope {
            seq: u64::from_be_bytes(seq_bytes),
            ciphertext: bytes[header_len..].to_vec(),
        },
    ))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_packet_roundtrip_preserves_binary_payload() {
        let tile_meta = TileMeta {
            display_idx: 1,
            x: 64,
            y: 128,
            width: 64,
            height: 64,
            encoding: TileEncoding::WebP,
        };
        let binary_payload = vec![0x52, 0x49, 0x46, 0x46, 0x00, 0xFF, 0x10, 0x20];
        let packet = FramePacket::with_json(
            Channel::Screen,
            packet_kind::TILE_UPDATE,
            &tile_meta,
            binary_payload.clone(),
        )
        .unwrap();

        let encoded = packet.encode_packet();
        assert_eq!(encoded[0], Channel::Screen as u8);
        assert_eq!(encoded[1], packet_kind::TILE_UPDATE);

        let decoded = FramePacket::decode_packet(&encoded).unwrap();
        assert_eq!(decoded, packet);
        assert_eq!(decoded.payload, binary_payload);
        assert_eq!(decoded.parse_meta::<TileMeta>().unwrap(), tile_meta);
    }

    #[test]
    fn test_decode_packet_rejects_malformed_inputs() {
        assert_eq!(
            decode_packet(&[1, 1, 0]),
            Err(ProtoError::PacketTooShort {
                expected: 6,
                actual: 3
            })
        );
        assert_eq!(
            decode_packet(&[99, 1, 0, 0, 0, 0]),
            Err(ProtoError::InvalidChannel(99))
        );
        assert_eq!(
            decode_packet(&[1, 1, 0, 0, 0, 10, b'{', b'}']),
            Err(ProtoError::TruncatedMetadata {
                expected: 10,
                actual: 2
            })
        );
    }

    #[test]
    fn test_binary_envelope_roundtrip_and_rejects_malformed() {
        let env = EncryptedEnvelope {
            seq: 0x0102_0304_0506_0708,
            ciphertext: vec![0xAA, 0xBB, 0xCC],
        };
        let bytes = encode_binary_envelope("sess-42", &env).unwrap();
        assert_eq!(bytes[0], BINARY_ENVELOPE_MAGIC);
        assert_eq!(bytes[1], 7);
        let (sid, decoded) = decode_binary_envelope(&bytes).unwrap();
        assert_eq!(sid, "sess-42");
        assert_eq!(decoded, env);

        assert!(decode_binary_envelope(&[BINARY_ENVELOPE_MAGIC]).is_err());
        assert!(decode_binary_envelope(&[b'{', 0]).is_err());
        assert!(decode_binary_envelope(&[BINARY_ENVELOPE_MAGIC, 5, b'a', b'b']).is_err());
        assert!(encode_binary_envelope(&"x".repeat(256), &env).is_err());
    }

    #[test]
    fn test_relay_types_serde_roundtrip() {
        assert_eq!(MAX_FILE_CHUNK_BYTES, 262_144);
        let displays = vec![
            DisplayInfo {
                index: 0,
                name: "eDP-1".into(),
                width: 2560,
                height: 1600,
                is_primary: true,
            },
            DisplayInfo {
                index: 1,
                name: "DP-2".into(),
                width: 1920,
                height: 1080,
                is_primary: false,
            },
        ];

        for encoding in [
            TileEncoding::WebP,
            TileEncoding::Jpeg,
            TileEncoding::RawRgba,
        ] {
            let json = serde_json::to_string(&encoding).unwrap();
            let back: TileEncoding = serde_json::from_str(&json).unwrap();
            assert_eq!(back, encoding);
        }

        let msgs = vec![
            RelayWireMsg::AgentAuthChallenge { nonce: [0xAB; 32] },
            RelayWireMsg::AgentAuthResponse {
                device_id: "dev-1".into(),
                signature: vec![1, 2, 3, 4],
                capabilities: vec!["desktop".into(), "shell".into(), "files".into()],
                hostname: "workstation".into(),
                os: "linux".into(),
                displays: displays.clone(),
            },
            RelayWireMsg::AgentStatusUpdate {
                capabilities: vec!["shell".into(), "files".into()],
                displays: vec![],
            },
            RelayWireMsg::OpenSession {
                session_id: "sess-123".into(),
                viewer_eph_pk: [0x11; 32],
                session_nonce: [0x22; 16],
            },
            RelayWireMsg::HandshakeAck {
                session_id: "sess-123".into(),
                agent_eph_pk: [0x33; 32],
                signature: vec![0x44; 64],
            },
            RelayWireMsg::RelayEnvelope {
                session_id: "sess-123".into(),
                envelope: EncryptedEnvelope {
                    seq: 42,
                    ciphertext: vec![9, 8, 7, 6],
                },
            },
            RelayWireMsg::SessionClosed {
                session_id: "sess-123".into(),
                reason: "viewer disconnected".into(),
            },
            RelayWireMsg::TakeoverNotice {
                reason: "replaced by newer viewer".into(),
            },
            RelayWireMsg::Ping,
            RelayWireMsg::Pong,
        ];

        for msg in msgs {
            let json = serde_json::to_string(&msg).unwrap();
            let decoded: RelayWireMsg = serde_json::from_str(&json).unwrap();
            assert_eq!(decoded, msg);
        }
    }

    #[test]
    fn test_aether_semantic_and_action_channels_roundtrip() {
        for (channel, kind, payload) in [
            (
                Channel::Semantic,
                packet_kind::SEMANTIC_QUERY,
                br#"{"max_nodes":10}"#.to_vec(),
            ),
            (Channel::Action, packet_kind::ACTION_REQUEST, vec![1, 2, 3]),
            (
                Channel::VisualCache,
                packet_kind::TILE_OP_BATCH,
                vec![0xF0; 13],
            ),
            (Channel::Control, packet_kind::CAPABILITY_NEGOTIATE, vec![]),
            (Channel::Action, packet_kind::APPROVAL_REQUEST, vec![4, 5]),
            (Channel::Action, packet_kind::APPROVAL_DECISION, vec![6]),
            (Channel::Action, packet_kind::TASK_UPDATE, vec![7, 8, 9]),
        ] {
            let pkt = FramePacket::with_json(
                channel,
                kind,
                &serde_json::json!({ "v": 1 }),
                payload.clone(),
            )
            .unwrap();
            let encoded = pkt.encode_packet();
            let decoded = FramePacket::decode_packet(&encoded).unwrap();
            assert_eq!(decoded, pkt);
        }
    }

    #[test]
    fn test_visual_cache_channel_and_kinds_roundtrip() {
        assert_eq!(Channel::VisualCache as u8, 8);
        assert_eq!(Channel::try_from(8), Ok(Channel::VisualCache));
        assert_eq!(u8::from(Channel::VisualCache), 8);
        assert_eq!(Channel::try_from(9), Err(ProtoError::InvalidChannel(9)));
        assert_eq!(VISUAL_CACHE_EXTENSION, "aether.visual_cache.v1");
        assert_eq!(
            (
                packet_kind::CACHE_CAPS,
                packet_kind::TILE_OP_BATCH,
                packet_kind::VISUAL_REPAIR_REQUEST
            ),
            (1, 2, 3)
        );

        for (kind, meta, payload) in [
            (
                packet_kind::CACHE_CAPS,
                serde_json::json!({ "version": 1, "max_entries": 2048, "max_bytes": 33_554_432 }),
                vec![],
            ),
            (
                packet_kind::TILE_OP_BATCH,
                serde_json::json!({ "seq": 7, "frame_id": 3, "part": 0, "parts": 1 }),
                vec![5, 0xAA, 0xF0, 7, 0, 0, 0, 0, 0, 0, 0, 1, 0, 0, 0],
            ),
            (
                packet_kind::VISUAL_REPAIR_REQUEST,
                serde_json::json!({ "reset": false, "repairs": [{ "type": "region", "x": 0, "y": 0, "w": 64, "h": 64 }] }),
                vec![],
            ),
        ] {
            let pkt = FramePacket::with_json(Channel::VisualCache, kind, &meta, payload).unwrap();
            let encoded = pkt.encode_packet();
            assert_eq!(encoded[0], 8);
            assert_eq!(encoded[1], kind);
            let decoded = decode_packet(&encoded).unwrap();
            assert_eq!(decoded, pkt);
            assert_eq!(decoded.parse_meta::<serde_json::Value>().unwrap(), meta);
        }
    }
}
