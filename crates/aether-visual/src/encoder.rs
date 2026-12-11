//! Host-side visual encoder: dirty tiles, content-addressed cache mirror, motion reuse and
//! selective repair.

use std::collections::BTreeSet;

use crate::cache::InsertOutcome;
use crate::codec::FRAME_END_LEN;
use crate::frame::{tile_grid, tiles_covering};
use crate::motion::{MotionConfig, MotionKind, plan_motion, residual_tiles};
use crate::{
    CacheLimits, ContentId, Frame, Rect, RepairRequest, TileCodec, VisualError, VisualOp,
    VisualTileCache,
};

/// Ablation arms compared by `aether-bench`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum EncoderMode {
    /// Desqlo MVP behaviour: every changed `64x64` tile is re-encoded and sent.
    BaselineDirtyTiles,
    /// Changed tiles go through the content-addressed cache (`DefineTile` / `RefTile`).
    TilesPlusCache,
    /// Verified scroll / region copy first, then cached residual tiles.
    TilesCachePlusMotion,
}

impl EncoderMode {
    pub const ALL: [EncoderMode; 3] = [
        Self::BaselineDirtyTiles,
        Self::TilesPlusCache,
        Self::TilesCachePlusMotion,
    ];

    pub fn name(self) -> &'static str {
        match self {
            Self::BaselineDirtyTiles => "baseline_dirty_tiles",
            Self::TilesPlusCache => "tiles_plus_cache",
            Self::TilesCachePlusMotion => "tiles_cache_plus_motion",
        }
    }

    pub fn uses_cache(self) -> bool {
        !matches!(self, Self::BaselineDirtyTiles)
    }

    pub fn uses_motion(self) -> bool {
        matches!(self, Self::TilesCachePlusMotion)
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct EncoderConfig {
    pub mode: EncoderMode,
    pub codec: TileCodec,
    /// Must equal the limits the viewer advertised in `CACHE_CAPS`.
    pub cache: CacheLimits,
    pub motion: MotionConfig,
}

impl EncoderConfig {
    pub fn new(mode: EncoderMode) -> Self {
        Self {
            mode,
            codec: TileCodec::WebpLossless,
            cache: CacheLimits::default(),
            motion: MotionConfig::default(),
        }
    }
}

/// Exact accounting of one encoded frame.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct FrameStats {
    pub keyframe: bool,
    /// Tiles whose pixels changed versus the previous frame.
    pub dirty_tiles: usize,
    /// Tiles still needing pixels after motion reuse.
    pub residual_tiles: usize,
    pub put_tiles: usize,
    pub define_tiles: usize,
    pub ref_tiles: usize,
    pub copy_rects: usize,
    pub copy_pixels: u64,
    pub evicts: usize,
    /// Number of tile codec (WebP) encode invocations.
    pub tile_encodes: usize,
    /// Compressed pixel bytes.
    pub payload_bytes: usize,
    /// Exact serialized size including `FRAME_END`.
    pub wire_bytes: usize,
    pub motion: Option<MotionKind>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct EncodedFrame {
    pub seq: u64,
    pub ops: Vec<VisualOp>,
    pub stats: FrameStats,
}

/// Host encoder. Keeps the last sent frame and a mirror of the viewer's cache.
#[derive(Debug, Clone)]
pub struct VisualEncoder {
    cfg: EncoderConfig,
    prev: Option<Frame>,
    mirror: VisualTileCache<()>,
    seq: u64,
    /// Destination rect of every op of the last frame, for `LostOps` repair.
    last_rects: Vec<Option<Rect>>,
}

impl VisualEncoder {
    pub fn new(cfg: EncoderConfig) -> Self {
        Self {
            cfg,
            prev: None,
            mirror: VisualTileCache::new(cfg.cache),
            seq: 0,
            last_rects: Vec::new(),
        }
    }

    pub fn config(&self) -> &EncoderConfig {
        &self.cfg
    }

    /// The host's model of the viewer cache.
    pub fn mirror(&self) -> &VisualTileCache<()> {
        &self.mirror
    }

    /// Forces the next frame to be a keyframe.
    pub fn reset(&mut self) {
        self.prev = None;
    }

    /// Encodes `frame` relative to the previously encoded frame.
    pub fn encode(&mut self, frame: &Frame) -> Result<EncodedFrame, VisualError> {
        let mut stats = FrameStats::default();
        let (copy, residual) = match self.prev.as_ref().filter(|p| p.same_geometry(frame)) {
            None => {
                stats.keyframe = true;
                let all: Vec<Rect> = tile_grid(frame.width(), frame.height()).collect();
                stats.dirty_tiles = all.len();
                (None, all)
            }
            Some(prev) if self.cfg.mode.uses_motion() => {
                let plan = plan_motion(prev, frame, &self.cfg.motion);
                stats.dirty_tiles = plan.dirty_without_motion;
                (plan.copy, plan.residual)
            }
            Some(prev) => {
                let r = residual_tiles(prev, frame, None);
                stats.dirty_tiles = r.len();
                (None, r)
            }
        };
        stats.residual_tiles = residual.len();

        let mut ops = Vec::new();
        let mut rects = Vec::new();
        if let Some((kind, m)) = copy {
            stats.motion = Some(kind);
            stats.copy_rects = 1;
            stats.copy_pixels = m.dst.area();
            ops.push(m.to_op());
            rects.push(Some(m.dst));
        }
        for tile in residual {
            self.emit_tile(frame, tile, false, &mut ops, &mut rects, &mut stats)?;
        }
        self.prev = Some(frame.clone());
        Ok(self.finish(ops, rects, stats))
    }

    /// Answers viewer repair requests with fresh pixels of the current frame. Only the
    /// tiles touched by the request are re-sent; tiles are always (re)defined, never
    /// referenced, so a desynchronised cache cannot cause a second miss.
    pub fn repair(&mut self, requests: &[RepairRequest]) -> Result<EncodedFrame, VisualError> {
        let Some(cur) = self.prev.take() else {
            return Ok(self.finish(Vec::new(), Vec::new(), FrameStats::default()));
        };
        let (w, h) = (cur.width(), cur.height());
        let mut tiles = BTreeSet::new();
        for req in requests {
            match req {
                RepairRequest::LostOps { seq, indices } if *seq == self.seq => {
                    for &i in indices {
                        match self.last_rects.get(i as usize) {
                            Some(Some(r)) => tiles.extend(tiles_covering(w, h, *r)),
                            Some(None) => {}
                            None => tiles.extend(tile_grid(w, h)),
                        }
                    }
                }
                // Unknown history: fall back to a full refresh.
                RepairRequest::LostOps { .. } => tiles.extend(tile_grid(w, h)),
                RepairRequest::MissingObject { x, y, .. } => {
                    tiles.extend(tiles_covering(w, h, Rect::new(*x, *y, 1, 1)));
                }
                RepairRequest::Region { rect } => tiles.extend(tiles_covering(w, h, *rect)),
            }
        }
        let mut stats = FrameStats {
            residual_tiles: tiles.len(),
            ..FrameStats::default()
        };
        let mut ops = Vec::new();
        let mut rects = Vec::new();
        // Row-major order for determinism (BTreeSet orders by x first).
        let mut ordered: Vec<Rect> = tiles.into_iter().collect();
        ordered.sort_by_key(|r| (r.y, r.x));
        let result = ordered
            .into_iter()
            .try_for_each(|t| self.emit_tile(&cur, t, true, &mut ops, &mut rects, &mut stats));
        self.prev = Some(cur);
        result?;
        Ok(self.finish(ops, rects, stats))
    }

    fn finish(
        &mut self,
        ops: Vec<VisualOp>,
        rects: Vec<Option<Rect>>,
        mut stats: FrameStats,
    ) -> EncodedFrame {
        self.seq += 1;
        self.last_rects = rects;
        stats.wire_bytes = ops.iter().map(VisualOp::wire_len).sum::<usize>() + FRAME_END_LEN;
        stats.payload_bytes = ops.iter().map(VisualOp::payload_len).sum();
        EncodedFrame {
            seq: self.seq,
            ops,
            stats,
        }
    }

    fn emit_tile(
        &mut self,
        frame: &Frame,
        tile: Rect,
        force_define: bool,
        ops: &mut Vec<VisualOp>,
        rects: &mut Vec<Option<Rect>>,
        stats: &mut FrameStats,
    ) -> Result<(), VisualError> {
        let px = frame.extract(tile);
        let codec = self.cfg.codec;
        if !self.cfg.mode.uses_cache() {
            stats.tile_encodes += 1;
            stats.put_tiles += 1;
            ops.push(VisualOp::PutTile {
                rect: tile,
                codec,
                payload: codec.encode(tile.w, tile.h, &px)?,
            });
            rects.push(Some(tile));
            return Ok(());
        }
        let id = ContentId::of_tile(tile.w, tile.h, &px);
        if !force_define && self.mirror.touch(&id).is_some() {
            stats.ref_tiles += 1;
            ops.push(VisualOp::RefTile {
                x: tile.x,
                y: tile.y,
                id,
            });
            rects.push(Some(tile));
            return Ok(());
        }
        stats.tile_encodes += 1;
        let payload = codec.encode(tile.w, tile.h, &px)?;
        match self.mirror.insert(id, (), px.len()) {
            InsertOutcome::Stored { evicted } => {
                for old in evicted {
                    stats.evicts += 1;
                    ops.push(VisualOp::Evict { id: old });
                    rects.push(None);
                }
                stats.define_tiles += 1;
                ops.push(VisualOp::DefineTile {
                    rect: tile,
                    id,
                    codec,
                    payload,
                });
            }
            InsertOutcome::TooLarge => {
                stats.put_tiles += 1;
                ops.push(VisualOp::PutTile {
                    rect: tile,
                    codec,
                    payload,
                });
            }
        }
        rects.push(Some(tile));
        Ok(())
    }
}
