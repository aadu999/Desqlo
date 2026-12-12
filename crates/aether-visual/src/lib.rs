//! Aether visual data plane (`Channel::VisualCache = 8`, RFC-0001 §2.3).
//!
//! A pure, deterministic engine operating on RGBA frames split into `64x64` tiles:
//!
//! * [`VisualEncoder`] (host) — baseline dirty-tile diffing, a content-addressed tile cache
//!   mirror emitting `DefineTile` / `RefTile` / `Evict`, and verified scroll / region-copy
//!   motion reuse (`CopyRect` + exact residual tiles).
//! * [`ClientFramebuffer`] (viewer) — applies ops, keeps the bounded tile cache, and reports
//!   [`RepairRequest`]s for lost ops, unknown content ids or corrupt payloads so the host
//!   can repair only the affected regions.
//! * [`codec`] — the exact binary wire format used for all byte accounting.

pub mod cache;
pub mod client;
pub mod codec;
pub mod encoder;
pub mod frame;
pub mod motion;

pub use cache::{CacheLimits, ContentId, InsertOutcome, VisualTileCache};
pub use client::{ApplyReport, ClientFramebuffer, RepairRequest};
pub use codec::{TileCodec, VisualOp, decode_frame, encode_frame};
pub use encoder::{EncodedFrame, EncoderConfig, EncoderMode, FrameStats, VisualEncoder};
pub use frame::{Frame, Rect, TILE_SIZE};
pub use motion::{
    MotionConfig, MotionKind, MotionMatch, MotionPlan, MultiMotionPlan, plan_motion_multi,
    residual_in_multi,
};

/// Errors of the visual engine.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum VisualError {
    #[error("invalid frame dimensions {width}x{height}")]
    BadDimensions { width: u32, height: u32 },
    #[error("frame {width}x{height} needs {} bytes, got {len}", *width as usize * *height as usize * 4)]
    BadFrameLength { width: u32, height: u32, len: usize },
    #[error("pixel payload has {actual} bytes, expected {expected}")]
    BadPayloadLength { expected: usize, actual: usize },
    #[error("rectangle {0:?} is out of bounds")]
    OutOfBounds(Rect),
    #[error("truncated visual op stream")]
    Truncated,
    #[error("codec error: {0}")]
    Codec(String),
}
