//! Host-side visual encoder: dirty tiles, content-addressed cache mirror, motion reuse and
//! selective repair.

use std::collections::{BTreeMap, BTreeSet, HashSet};

use crate::cache::InsertOutcome;
use crate::codec::FRAME_END_LEN;
use crate::frame::{tile_grid, tiles_covering};
use crate::motion::{MotionConfig, MotionKind, plan_motion, plan_motion_multi, residual_tiles};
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
    /// Foveated multi-region copy + content-adaptive fast JPEG motion + progressive lossless refine.
    AetherFovea,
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
            Self::AetherFovea => "aether_fovea",
        }
    }

    pub fn uses_cache(self) -> bool {
        !matches!(self, Self::BaselineDirtyTiles)
    }

    pub fn uses_motion(self) -> bool {
        matches!(self, Self::TilesCachePlusMotion | Self::AetherFovea)
    }

    pub fn uses_fovea(self) -> bool {
        matches!(self, Self::AetherFovea)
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
    /// Active pointer / caret coordinate in display pixels for foveated damage ordering.
    focus: Option<(u32, u32)>,
    /// Tiles recently sent as fast lossy JPEG (`(x, y) -> (rect, settle_countdown)`).
    /// Once `settle_countdown` reaches `0`, they are upgraded to bit-exact `DefineTile + WebpLossless`.
    pending_refine: BTreeMap<(u32, u32), (Rect, u8)>,
}

const FOVEA_MULTI_COPIES: usize = 4;
const REFINE_SETTLE_FRAMES: u8 = 2;
const REFINE_BATCH_LIMIT: usize = 12;
const LOSSLESS_MAX_COLORS: usize = 256;

impl VisualEncoder {
    pub fn new(cfg: EncoderConfig) -> Self {
        Self {
            cfg,
            prev: None,
            mirror: VisualTileCache::new(cfg.cache),
            seq: 0,
            last_rects: Vec::new(),
            focus: None,
            pending_refine: BTreeMap::new(),
        }
    }

    pub fn config(&self) -> &EncoderConfig {
        &self.cfg
    }

    /// Updates the foveated priority focal coordinate (e.g. latest mouse cursor position).
    pub fn set_focus(&mut self, focus: Option<(u32, u32)>) {
        self.focus = focus;
    }

    /// True if previously lossy-encoded photographic tiles are awaiting a lossless upgrade pass.
    pub fn has_pending_refinement(&self) -> bool {
        !self.pending_refine.is_empty()
    }

    /// The host's model of the viewer cache.
    pub fn mirror(&self) -> &VisualTileCache<()> {
        &self.mirror
    }

    /// Forces the next frame to be a keyframe.
    pub fn reset(&mut self) {
        self.prev = None;
        self.pending_refine.clear();
    }

    /// Encodes `frame` relative to the previously encoded frame.
    pub fn encode(&mut self, frame: &Frame) -> Result<EncodedFrame, VisualError> {
        let mut stats = FrameStats::default();
        let (copies, mut residual) = match self.prev.as_ref().filter(|p| p.same_geometry(frame)) {
            None => {
                stats.keyframe = true;
                self.pending_refine.clear();
                let all: Vec<Rect> = tile_grid(frame.width(), frame.height()).collect();
                stats.dirty_tiles = all.len();
                (Vec::new(), all)
            }
            Some(prev) if self.cfg.mode.uses_fovea() => {
                let plan = plan_motion_multi(prev, frame, &self.cfg.motion, FOVEA_MULTI_COPIES);
                stats.dirty_tiles = plan.dirty_without_motion;
                (plan.copies, plan.residual)
            }
            Some(prev) if self.cfg.mode.uses_motion() => {
                let plan = plan_motion(prev, frame, &self.cfg.motion);
                stats.dirty_tiles = plan.dirty_without_motion;
                (plan.copy.into_iter().collect(), plan.residual)
            }
            Some(prev) => {
                let r = residual_tiles(prev, frame, None);
                stats.dirty_tiles = r.len();
                (Vec::new(), r)
            }
        };
        stats.residual_tiles = residual.len();

        // Foveated priority ordering: send tiles nearest to cursor / typing locality first.
        if self.cfg.mode.uses_fovea()
            && let Some((fx, fy)) = self.focus
        {
            residual.sort_by_key(|t| {
                let cx = t.x + t.w / 2;
                let cy = t.y + t.h / 2;
                let dist = cx.abs_diff(fx).max(cy.abs_diff(fy));
                (dist, t.y, t.x)
            });
        }

        let mut ops = Vec::new();
        let mut rects = Vec::new();
        let mut touched_coords = BTreeSet::new();
        let prev_pending = if self.cfg.mode.uses_fovea() && !self.pending_refine.is_empty() {
            Some(self.pending_refine.clone())
        } else {
            None
        };
        let mut propagated_taints = Vec::new();
        for (kind, m) in copies {
            if stats.motion.is_none() {
                stats.motion = Some(kind);
            }
            stats.copy_rects += 1;
            stats.copy_pixels += m.dst.area();
            ops.push(m.to_op());
            rects.push(Some(m.dst));
            // Tiles fully inside `m.dst` are overwritten cleanly unless their `src` still held
            // unrefined JPEG pixels—propagate any `prev_pending` overlaps across the copy vector.
            self.pending_refine
                .retain(|_, (r, _)| !m.dst.contains_rect(r));
            if let Some(prev_map) = prev_pending.as_ref() {
                let src_rect = Rect::new(m.src_x, m.src_y, m.dst.w, m.dst.h);
                let dx = m.dx();
                let dy = m.dy();
                for (pr, _) in prev_map.values() {
                    if let Some(ov) = src_rect.intersect(pr) {
                        let dst_ov = Rect::new(
                            (ov.x as i64 + dx) as u32,
                            (ov.y as i64 + dy) as u32,
                            ov.w,
                            ov.h,
                        );
                        propagated_taints.extend(tiles_covering(
                            frame.width(),
                            frame.height(),
                            dst_ov,
                        ));
                    }
                }
            }
        }
        for t in propagated_taints {
            self.pending_refine
                .insert((t.x, t.y), (t, REFINE_SETTLE_FRAMES));
        }

        let allow_hybrid_jpeg = self.cfg.mode.uses_fovea() && self.cfg.codec != TileCodec::Raw;
        for tile in residual {
            touched_coords.insert((tile.x, tile.y));
            self.emit_tile_adaptive(
                frame,
                tile,
                false,
                allow_hybrid_jpeg,
                &mut ops,
                &mut rects,
                &mut stats,
            )?;
        }

        // Tick and flush settled JPEG tiles cleanly during idle or low-load frames.
        if self.cfg.mode.uses_fovea()
            && !self.pending_refine.is_empty()
            && stats.residual_tiles <= 4
        {
            self.flush_settled_refinements(
                frame,
                &touched_coords,
                REFINE_BATCH_LIMIT,
                &mut ops,
                &mut rects,
                &mut stats,
            )?;
        }

        self.prev = Some(frame.clone());
        Ok(self.finish(ops, rects, stats))
    }

    /// Emits a lossless `DefineTile` upgrade pass for lossy tiles that have remained static.
    pub fn refine_settled(
        &mut self,
        max_tiles: usize,
    ) -> Result<Option<EncodedFrame>, VisualError> {
        if !self.cfg.mode.uses_fovea() || self.pending_refine.is_empty() {
            return Ok(None);
        }
        let Some(frame) = self.prev.clone() else {
            return Ok(None);
        };
        let mut stats = FrameStats::default();
        let mut ops = Vec::new();
        let mut rects = Vec::new();
        let empty = BTreeSet::new();
        self.flush_settled_refinements(
            &frame,
            &empty,
            max_tiles.max(1),
            &mut ops,
            &mut rects,
            &mut stats,
        )?;
        if ops.is_empty() {
            return Ok(None);
        }
        Ok(Some(self.finish(ops, rects, stats)))
    }

    fn flush_settled_refinements(
        &mut self,
        frame: &Frame,
        skip: &BTreeSet<(u32, u32)>,
        limit: usize,
        ops: &mut Vec<VisualOp>,
        rects: &mut Vec<Option<Rect>>,
        stats: &mut FrameStats,
    ) -> Result<(), VisualError> {
        let mut ready = Vec::new();
        for (&coord, (rect, count)) in &mut self.pending_refine {
            if skip.contains(&coord) {
                continue;
            }
            if *count <= 1 {
                if ready.len() < limit {
                    ready.push((coord, *rect));
                }
            } else {
                *count -= 1;
            }
        }
        for (coord, rect) in ready {
            self.pending_refine.remove(&coord);
            if frame.bounds().contains_rect(&rect) {
                self.emit_tile_adaptive(frame, rect, false, false, ops, rects, stats)?;
            }
        }
        Ok(())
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
        self.emit_tile_adaptive(frame, tile, force_define, false, ops, rects, stats)
    }

    #[allow(clippy::too_many_arguments)]
    fn emit_tile_adaptive(
        &mut self,
        frame: &Frame,
        tile: Rect,
        force_define: bool,
        allow_hybrid_jpeg: bool,
        ops: &mut Vec<VisualOp>,
        rects: &mut Vec<Option<Rect>>,
        stats: &mut FrameStats,
    ) -> Result<(), VisualError> {
        let px = frame.extract(tile);
        if !self.cfg.mode.uses_cache() {
            let codec = self.cfg.codec;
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
            self.pending_refine.remove(&(tile.x, tile.y));
            stats.ref_tiles += 1;
            ops.push(VisualOp::RefTile {
                x: tile.x,
                y: tile.y,
                id,
            });
            rects.push(Some(tile));
            return Ok(());
        }
        // In AetherFovea mode, photographic / gradient tiles (>256 unique colors) compare fast JPEG
        // against cacheable lossless WebP: JPEG is emitted as transient `PutTile` (queued for
        // settled lossless WebP refinement) only when it genuinely saves wire bytes over WebP,
        // avoiding double-sends on compressible synthetic gradients.
        if allow_hybrid_jpeg && !force_define && is_photographic_tile(&px) {
            let jpeg_payload = TileCodec::Jpeg.encode(tile.w, tile.h, &px)?;
            let codec = self.cfg.codec;
            let use_jpeg = if jpeg_payload.len() >= 1100 {
                true
            } else {
                let webp_check = codec.encode(tile.w, tile.h, &px)?;
                jpeg_payload.len() * 4 < webp_check.len() * 3
            };
            if use_jpeg {
                stats.tile_encodes += 1;
                stats.put_tiles += 1;
                self.pending_refine
                    .insert((tile.x, tile.y), (tile, REFINE_SETTLE_FRAMES));
                ops.push(VisualOp::PutTile {
                    rect: tile,
                    codec: TileCodec::Jpeg,
                    payload: jpeg_payload,
                });
                rects.push(Some(tile));
                return Ok(());
            }
        }

        self.pending_refine.remove(&(tile.x, tile.y));
        let codec = self.cfg.codec;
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

/// Returns `true` when sampled pixels contain more than 256 distinct RGB triples,
/// distinguishing photographic/video/gradient content from sharp UI chrome & text.
fn is_photographic_tile(rgba: &[u8]) -> bool {
    let mut seen = HashSet::with_capacity(LOSSLESS_MAX_COLORS + 1);
    let step = (rgba.len() / 4 / 512).max(1);
    for px in rgba.as_chunks::<4>().0.iter().step_by(step) {
        let rgb = ((px[0] as u32) << 16) | ((px[1] as u32) << 8) | (px[2] as u32);
        seen.insert(rgb);
        if seen.len() > LOSSLESS_MAX_COLORS {
            return true;
        }
    }
    false
}
