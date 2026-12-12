//! Host side of `Channel::VisualCache = 8` (`"aether.visual_cache.v1"`, RFC-0001 §2.3).
//!
//! * `CACHE_CAPS` (viewer -> agent) negotiates the viewer cache limits and tile codecs; the
//!   agent clamps them, echoes the accepted values back and from then on streams the
//!   session's screen as `TILE_OP_BATCH` packets produced by a per-session
//!   [`VisualEncoder`].
//! * `TILE_OP_BATCH` (agent -> viewer) carries an [`aether_visual::codec`] frame. Frames whose
//!   ops exceed [`MAX_BATCH_BYTES`] are split into several self-contained parts that share
//!   `seq` / `frame_id`; the viewer acknowledges the frame (`Screen::FRAME_ACK`) after the
//!   last part.
//! * `VISUAL_REPAIR_REQUEST` (viewer -> agent) asks for targeted `DefineTile` repair of
//!   missing content ids / corrupt regions, or a `reset` (fresh caches on both ends plus a
//!   keyframe) when a batch could not be decoded at all.
//!
//! Without a `CACHE_CAPS` the session keeps using the baseline `Channel::Screen` stream.

use aether_visual::{
    CacheLimits, ContentId, EncodedFrame, EncoderConfig, EncoderMode, Rect, RepairRequest,
    TileCodec, VisualEncoder, VisualError, VisualOp, encode_frame,
};
use desqlo_proto::{Channel, FramePacket, MAX_FILE_CHUNK_BYTES, packet_kind};
use serde::Deserialize;
use serde_json::json;

/// Only version of the `CACHE_CAPS` handshake understood by this agent.
pub const CACHE_CAPS_VERSION: u32 = 1;
/// Upper bound on the serialized ops of one `TILE_OP_BATCH` part (Cloudflare / WSS safety).
pub const MAX_BATCH_BYTES: usize = MAX_FILE_CHUNK_BYTES;
/// Largest viewer cache the agent agrees to mirror.
pub const MAX_CACHE_ENTRIES: usize = 8192;
pub const MAX_CACHE_BYTES: usize = 128 * 1024 * 1024;
/// Repair items accepted per request; beyond this the request degrades to a keyframe.
pub const MAX_REPAIR_ITEMS: usize = 4096;

const CODEC_WEBP_LOSSLESS: &str = "webp_lossless";
const CODEC_JPEG: &str = "jpeg";
const CODEC_RAW: &str = "raw";

#[derive(Debug, Deserialize)]
struct CacheCapsMeta {
    #[serde(default = "default_version")]
    version: u32,
    max_entries: usize,
    max_bytes: usize,
    #[serde(default)]
    codecs: Option<Vec<String>>,
}

fn default_version() -> u32 {
    CACHE_CAPS_VERSION
}

/// Negotiated visual cache parameters of one session.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct VisualCaps {
    pub limits: CacheLimits,
    pub codec: TileCodec,
    /// When the viewer accepts both `webp_lossless` and `jpeg`, enable [`EncoderMode::AetherFovea`]
    /// for hybrid motion JPEG + settled lossless WebP refinement.
    pub hybrid_jpeg: bool,
}

impl VisualCaps {
    /// Parses and clamps a viewer `CACHE_CAPS` packet. `None` for unsupported versions,
    /// malformed metadata or a viewer that supports none of our codecs.
    pub fn from_packet(packet: &FramePacket) -> Option<Self> {
        let meta: CacheCapsMeta = packet.parse_meta().ok()?;
        if meta.version != CACHE_CAPS_VERSION {
            return None;
        }
        let (codec, hybrid_jpeg) = match meta.codecs {
            None => (TileCodec::WebpLossless, false),
            Some(list) if list.iter().any(|c| c == CODEC_WEBP_LOSSLESS) => {
                let has_jpeg = list.iter().any(|c| c == CODEC_JPEG);
                (TileCodec::WebpLossless, has_jpeg)
            }
            Some(list) if list.iter().any(|c| c == CODEC_JPEG) => (TileCodec::Jpeg, false),
            Some(list) if list.iter().any(|c| c == CODEC_RAW) => (TileCodec::Raw, false),
            Some(_) => return None,
        };
        Some(Self {
            limits: CacheLimits {
                max_entries: meta.max_entries.min(MAX_CACHE_ENTRIES),
                max_bytes: meta.max_bytes.min(MAX_CACHE_BYTES),
            },
            codec,
            hybrid_jpeg,
        })
    }

    /// The `CACHE_CAPS` reply carrying the accepted limits.
    pub fn ack_packet(&self) -> Option<FramePacket> {
        let codec = match self.codec {
            TileCodec::WebpLossless => CODEC_WEBP_LOSSLESS,
            TileCodec::Jpeg => CODEC_JPEG,
            TileCodec::Raw => CODEC_RAW,
        };
        FramePacket::with_json(
            Channel::VisualCache,
            packet_kind::CACHE_CAPS,
            &json!({
                "version": CACHE_CAPS_VERSION,
                "max_entries": self.limits.max_entries,
                "max_bytes": self.limits.max_bytes,
                "codec": codec,
                "fovea": self.hybrid_jpeg,
            }),
            Vec::new(),
        )
        .ok()
    }

    /// A fresh encoder (empty cache mirror, next frame is a keyframe).
    pub fn encoder(&self) -> VisualEncoder {
        let mode = if self.hybrid_jpeg {
            EncoderMode::AetherFovea
        } else {
            EncoderMode::TilesCachePlusMotion
        };
        VisualEncoder::new(EncoderConfig {
            codec: self.codec,
            cache: self.limits,
            ..EncoderConfig::new(mode)
        })
    }
}

#[derive(Debug, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
enum RepairItem {
    MissingObject { id: String, x: u32, y: u32 },
    Region { x: u32, y: u32, w: u32, h: u32 },
    LostOps { seq: u64, indices: Vec<u32> },
}

#[derive(Debug, Deserialize)]
struct RepairMeta {
    #[serde(default)]
    reset: bool,
    #[serde(default)]
    repairs: Vec<RepairItem>,
}

/// A parsed `VISUAL_REPAIR_REQUEST`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct VisualRepair {
    /// Drop both caches and send a keyframe.
    pub reset: bool,
    pub requests: Vec<RepairRequest>,
}

impl VisualRepair {
    /// Parses a viewer repair request. Malformed items are skipped; an oversized request
    /// degrades to `reset`.
    pub fn from_packet(packet: &FramePacket) -> Option<Self> {
        let meta: RepairMeta = packet.parse_meta().ok()?;
        if meta.repairs.len() > MAX_REPAIR_ITEMS {
            return Some(Self {
                reset: true,
                requests: Vec::new(),
            });
        }
        let requests = meta
            .repairs
            .into_iter()
            .filter_map(|item| match item {
                RepairItem::MissingObject { id, x, y } => {
                    parse_content_id(&id).map(|id| RepairRequest::MissingObject { id, x, y })
                }
                RepairItem::Region { x, y, w, h } => {
                    (w > 0 && h > 0).then_some(RepairRequest::Region {
                        rect: Rect::new(x, y, w, h),
                    })
                }
                RepairItem::LostOps { seq, mut indices } => {
                    indices.truncate(MAX_REPAIR_ITEMS);
                    Some(RepairRequest::LostOps { seq, indices })
                }
            })
            .collect();
        Some(Self {
            reset: meta.reset,
            requests,
        })
    }
}

/// Parses a 64-character hex SHA-256 content id.
pub fn parse_content_id(hex: &str) -> Option<ContentId> {
    let bytes = hex.as_bytes();
    if bytes.len() != 64 {
        return None;
    }
    let nibble = |c: u8| (c as char).to_digit(16).map(|d| d as u8);
    let mut id = [0u8; 32];
    for (i, pair) in bytes.as_chunks::<2>().0.iter().enumerate() {
        id[i] = (nibble(pair[0])? << 4) | nibble(pair[1])?;
    }
    Some(ContentId(id))
}

/// Lowercase hex form of a content id (as used in repair requests).
pub fn content_id_hex(id: &ContentId) -> String {
    id.0.iter().map(|b| format!("{b:02x}")).collect()
}

/// Frame-level metadata shared by every part of a `TILE_OP_BATCH`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct BatchInfo {
    pub frame_id: u64,
    pub display_idx: u32,
    pub width: u32,
    pub height: u32,
    pub repair: bool,
}

/// Serializes an encoded frame into one or more `TILE_OP_BATCH` packets, each holding at
/// most [`MAX_BATCH_BYTES`] of ops (a single oversized op still gets its own part).
pub fn batch_packets(
    frame: &EncodedFrame,
    info: BatchInfo,
) -> Result<Vec<FramePacket>, VisualError> {
    let mut chunks: Vec<&[VisualOp]> = Vec::new();
    let mut start = 0;
    let mut bytes = 0;
    for (i, op) in frame.ops.iter().enumerate() {
        let len = op.wire_len();
        if i > start && bytes + len > MAX_BATCH_BYTES {
            chunks.push(&frame.ops[start..i]);
            start = i;
            bytes = 0;
        }
        bytes += len;
    }
    if start < frame.ops.len() || chunks.is_empty() {
        chunks.push(&frame.ops[start..]);
    }
    let parts = chunks.len();
    let mut op_offset = 0;
    chunks
        .into_iter()
        .enumerate()
        .map(|(part, ops)| {
            let payload = encode_frame(frame.seq, ops)?;
            let meta = json!({
                "seq": frame.seq,
                "frame_id": info.frame_id,
                "display_idx": info.display_idx,
                "width": info.width,
                "height": info.height,
                "keyframe": frame.stats.keyframe,
                "repair": info.repair,
                "part": part,
                "parts": parts,
                "op_offset": op_offset,
            });
            op_offset += ops.len();
            FramePacket::with_json(
                Channel::VisualCache,
                packet_kind::TILE_OP_BATCH,
                &meta,
                payload,
            )
            .map_err(|e| VisualError::Codec(e.to_string()))
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use aether_visual::{ClientFramebuffer, Frame, decode_frame};

    use super::*;

    fn caps_packet(meta: serde_json::Value) -> FramePacket {
        FramePacket::with_json(Channel::VisualCache, packet_kind::CACHE_CAPS, &meta, vec![])
            .unwrap()
    }

    fn repair_packet(meta: serde_json::Value) -> FramePacket {
        FramePacket::with_json(
            Channel::VisualCache,
            packet_kind::VISUAL_REPAIR_REQUEST,
            &meta,
            vec![],
        )
        .unwrap()
    }

    /// Deterministic noisy frame whose tiles are mostly unique.
    fn noisy_frame(w: u32, h: u32, salt: u32) -> Frame {
        let mut rgba = Vec::with_capacity((w * h * 4) as usize);
        for i in 0..w * h {
            let v = (i ^ salt).wrapping_mul(2_654_435_761);
            rgba.extend_from_slice(&[(v >> 3) as u8, (v >> 11) as u8, (v >> 19) as u8, 255]);
        }
        Frame::from_rgba(w, h, rgba).unwrap()
    }

    fn info() -> BatchInfo {
        BatchInfo {
            frame_id: 1,
            display_idx: 0,
            width: 0,
            height: 0,
            repair: false,
        }
    }

    #[test]
    fn caps_are_parsed_clamped_and_acknowledged() {
        let caps = VisualCaps::from_packet(&caps_packet(json!({
            "version": 1, "max_entries": 100, "max_bytes": 4096, "codecs": ["raw"]
        })))
        .unwrap();
        assert_eq!(caps.limits.max_entries, 100);
        assert_eq!(caps.limits.max_bytes, 4096);
        assert_eq!(caps.codec, TileCodec::Raw);

        let big = VisualCaps::from_packet(&caps_packet(json!({
            "max_entries": usize::MAX, "max_bytes": usize::MAX
        })))
        .unwrap();
        assert_eq!(big.limits.max_entries, MAX_CACHE_ENTRIES);
        assert_eq!(big.limits.max_bytes, MAX_CACHE_BYTES);
        assert_eq!(big.codec, TileCodec::WebpLossless);
        let ack: serde_json::Value = big.ack_packet().unwrap().parse_meta().unwrap();
        assert_eq!(ack["max_entries"], json!(MAX_CACHE_ENTRIES));
        assert_eq!(ack["codec"], json!("webp_lossless"));

        for bad in [
            json!({ "version": 2, "max_entries": 1, "max_bytes": 1 }),
            json!({ "max_entries": 1, "max_bytes": 1, "codecs": ["h264"] }),
            json!({ "max_entries": "many" }),
        ] {
            assert!(VisualCaps::from_packet(&caps_packet(bad)).is_none());
        }
    }

    #[test]
    fn repair_requests_are_parsed_and_bounded() {
        let id = ContentId::of_tile(1, 1, &[1, 2, 3, 4]);
        let r = VisualRepair::from_packet(&repair_packet(json!({
            "repairs": [
                { "type": "missing_object", "id": content_id_hex(&id), "x": 64, "y": 0 },
                { "type": "missing_object", "id": "zz", "x": 0, "y": 0 },
                { "type": "region", "x": 1, "y": 2, "w": 3, "h": 4 },
                { "type": "region", "x": 1, "y": 2, "w": 0, "h": 4 },
                { "type": "lost_ops", "seq": 9, "indices": [0, 2] },
            ]
        })))
        .unwrap();
        assert!(!r.reset);
        assert_eq!(
            r.requests,
            vec![
                RepairRequest::MissingObject { id, x: 64, y: 0 },
                RepairRequest::Region {
                    rect: Rect::new(1, 2, 3, 4)
                },
                RepairRequest::LostOps {
                    seq: 9,
                    indices: vec![0, 2]
                },
            ]
        );

        let reset = VisualRepair::from_packet(&repair_packet(json!({ "reset": true }))).unwrap();
        assert!(reset.reset && reset.requests.is_empty());

        let flood: Vec<_> = (0..=MAX_REPAIR_ITEMS)
            .map(|i| json!({ "type": "region", "x": i, "y": 0, "w": 1, "h": 1 }))
            .collect();
        let flooded =
            VisualRepair::from_packet(&repair_packet(json!({ "repairs": flood }))).unwrap();
        assert!(flooded.reset);
        assert!(VisualRepair::from_packet(&repair_packet(json!([1, 2]))).is_none());
    }

    #[test]
    fn content_id_hex_roundtrip() {
        let id = ContentId::of_tile(64, 64, &[9; 64 * 64 * 4]);
        let hex = content_id_hex(&id);
        assert_eq!(hex.len(), 64);
        assert_eq!(parse_content_id(&hex), Some(id));
        assert_eq!(parse_content_id(&hex.to_uppercase()), Some(id));
        assert_eq!(parse_content_id(&hex[1..]), None);
        assert_eq!(parse_content_id(&format!("g{}", &hex[1..])), None);
    }

    /// Large keyframes are split into bounded, self-contained parts that a viewer can apply
    /// in order to reproduce the frame exactly.
    #[test]
    fn large_frames_split_into_bounded_parts_that_reassemble_exactly() {
        let caps = VisualCaps {
            limits: CacheLimits::default(),
            codec: TileCodec::Raw,
            hybrid_jpeg: false,
        };
        let mut enc = caps.encoder();
        let frame = noisy_frame(640, 384, 7);
        let encoded = enc.encode(&frame).unwrap();
        assert!(encoded.stats.keyframe);
        let packets = batch_packets(&encoded, info()).unwrap();
        assert!(packets.len() > 1, "expected a multi-part batch");

        let mut client = ClientFramebuffer::new(640, 384, caps.limits).unwrap();
        let mut total_ops = 0;
        for (i, p) in packets.iter().enumerate() {
            assert_eq!(p.channel, Channel::VisualCache);
            assert_eq!(p.kind, packet_kind::TILE_OP_BATCH);
            assert!(p.payload.len() <= MAX_BATCH_BYTES + 64);
            let meta: serde_json::Value = p.parse_meta().unwrap();
            assert_eq!(meta["part"], json!(i));
            assert_eq!(meta["parts"], json!(packets.len()));
            assert_eq!(meta["op_offset"], json!(total_ops));
            assert_eq!(meta["keyframe"], json!(true));
            let (seq, ops) = decode_frame(&p.payload).unwrap();
            assert_eq!(seq, encoded.seq);
            total_ops += ops.len();
            assert!(client.apply_ops(seq, &ops).repairs.is_empty());
        }
        assert_eq!(total_ops, encoded.ops.len());
        assert_eq!(client.frame(), &frame);
    }

    #[test]
    fn empty_frame_yields_single_empty_batch() {
        let encoded = EncodedFrame {
            seq: 3,
            ops: Vec::new(),
            stats: Default::default(),
        };
        let packets = batch_packets(&encoded, info()).unwrap();
        assert_eq!(packets.len(), 1);
        assert_eq!(decode_frame(&packets[0].payload).unwrap(), (3, vec![]));
    }

    /// End to end over the codec: cache hits become `RefTile`, a viewer that lost a cache
    /// entry reports `MissingObject`, and the targeted repair restores the exact pixels
    /// with a `DefineTile` instead of a full keyframe.
    #[test]
    fn cache_miss_is_repaired_with_targeted_define_tile() {
        let caps = VisualCaps {
            limits: CacheLimits::default(),
            codec: TileCodec::WebpLossless,
            hybrid_jpeg: false,
        };
        let mut enc = caps.encoder();
        let a = noisy_frame(128, 64, 1);
        let b = noisy_frame(128, 64, 2);
        let mut client = ClientFramebuffer::new(128, 64, caps.limits).unwrap();
        for f in [&a, &b] {
            let e = enc.encode(f).unwrap();
            let (seq, ops) = decode_frame(&batch_packets(&e, info()).unwrap()[0].payload).unwrap();
            assert!(client.apply_ops(seq, &ops).repairs.is_empty());
        }

        // Back to `a`: every tile is a cache hit.
        let e = enc.encode(&a).unwrap();
        assert_eq!(e.stats.ref_tiles, 2);
        assert_eq!(e.stats.define_tiles, 0);

        // A viewer whose cache lost those entries reports misses...
        let mut fresh = ClientFramebuffer::new(128, 64, caps.limits).unwrap();
        let (seq, ops) = decode_frame(&batch_packets(&e, info()).unwrap()[0].payload).unwrap();
        let report = fresh.apply_ops(seq, &ops);
        assert_eq!(report.repairs.len(), 2);
        assert!(
            report
                .repairs
                .iter()
                .all(|r| matches!(r, RepairRequest::MissingObject { .. }))
        );

        // ...and the repair redefines exactly the missing tiles.
        let fixed = enc.repair(&report.repairs).unwrap();
        assert_eq!(fixed.stats.define_tiles, 2);
        assert_eq!(fixed.stats.ref_tiles, 0);
        let (seq, ops) = decode_frame(&batch_packets(&fixed, info()).unwrap()[0].payload).unwrap();
        assert!(fresh.apply_ops(seq, &ops).repairs.is_empty());
        assert_eq!(fresh.frame(), &a);
    }

    #[test]
    fn hybrid_jpeg_negotiates_fovea_mode() {
        let caps = VisualCaps::from_packet(&caps_packet(json!({
            "version": 1,
            "max_entries": 2048,
            "max_bytes": 16_777_216,
            "codecs": ["webp_lossless", "jpeg", "raw"]
        })))
        .unwrap();
        assert_eq!(caps.codec, TileCodec::WebpLossless);
        assert!(caps.hybrid_jpeg);
        let ack: serde_json::Value = caps.ack_packet().unwrap().parse_meta().unwrap();
        assert_eq!(ack["fovea"], json!(true));
        let mut enc = caps.encoder();
        assert_eq!(enc.config().mode, EncoderMode::AetherFovea);
        // Quick encode still works cleanly.
        let frame = noisy_frame(128, 64, 13);
        let ef = enc.encode(&frame).unwrap();
        assert!(!ef.ops.is_empty());
    }
}
