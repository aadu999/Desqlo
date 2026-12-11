//! Viewer-side framebuffer that applies visual ops and requests selective repair.

use std::collections::BTreeSet;

use crate::{CacheLimits, ContentId, Frame, Rect, VisualError, VisualOp, VisualTileCache};

/// A decoded tile held in the viewer cache.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CachedTile {
    pub w: u32,
    pub h: u32,
    pub rgba: Vec<u8>,
}

/// `REPAIR_REQUEST` sent from viewer to host.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord)]
pub enum RepairRequest {
    /// Ops of frame `seq` with these indices never arrived.
    LostOps { seq: u64, indices: Vec<u32> },
    /// `RefTile` named an id the viewer does not hold (evicted, never defined or lost).
    MissingObject { id: ContentId, x: u32, y: u32 },
    /// Pixels of `rect` are known to be wrong (corrupt payload, hash mismatch, bad op).
    Region { rect: Rect },
}

/// Summary of applying one frame.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct ApplyReport {
    pub repairs: Vec<RepairRequest>,
    pub applied_ops: usize,
}

/// Viewer framebuffer plus its bounded content-addressed tile cache.
#[derive(Debug, Clone)]
pub struct ClientFramebuffer {
    frame: Frame,
    cache: VisualTileCache<CachedTile>,
    max_cache_entries_seen: usize,
    max_cache_bytes_seen: usize,
}

impl ClientFramebuffer {
    /// A black framebuffer of the given size.
    pub fn new(width: u32, height: u32, limits: CacheLimits) -> Result<Self, VisualError> {
        Ok(Self {
            frame: Frame::new(width, height, [0, 0, 0, 255])?,
            cache: VisualTileCache::new(limits),
            max_cache_entries_seen: 0,
            max_cache_bytes_seen: 0,
        })
    }

    pub fn frame(&self) -> &Frame {
        &self.frame
    }

    pub fn cache(&self) -> &VisualTileCache<CachedTile> {
        &self.cache
    }

    /// High-water marks of the cache `(entries, bytes)` over the session.
    pub fn cache_high_water(&self) -> (usize, usize) {
        (self.max_cache_entries_seen, self.max_cache_bytes_seen)
    }

    /// Applies a complete, in-order frame.
    pub fn apply_ops(&mut self, seq: u64, ops: &[VisualOp]) -> ApplyReport {
        let indexed: Vec<(u32, &VisualOp)> = ops
            .iter()
            .enumerate()
            .map(|(i, op)| (i as u32, op))
            .collect();
        self.apply_frame(seq, ops.len() as u32, &indexed)
    }

    /// Applies the subset of a frame's ops that arrived. `op_count` comes from
    /// `FRAME_END`; indices that are absent are reported as [`RepairRequest::LostOps`].
    /// `CopyRect` sources always read the framebuffer as it was before this frame.
    pub fn apply_frame(
        &mut self,
        seq: u64,
        op_count: u32,
        ops: &[(u32, &VisualOp)],
    ) -> ApplyReport {
        let snapshot = ops
            .iter()
            .any(|(_, op)| matches!(op, VisualOp::CopyRect { .. }))
            .then(|| self.frame.clone());
        let mut report = ApplyReport::default();
        let mut seen = BTreeSet::new();
        let mut regions = BTreeSet::new();
        for &(idx, op) in ops {
            if idx >= op_count || !seen.insert(idx) {
                continue;
            }
            report.applied_ops += 1;
            match op {
                VisualOp::PutTile {
                    rect,
                    codec,
                    payload,
                } => {
                    let ok = codec
                        .decode(rect.w, rect.h, payload)
                        .and_then(|px| self.frame.blit(*rect, &px));
                    if ok.is_err() {
                        regions.insert(*rect);
                    }
                }
                VisualOp::DefineTile {
                    rect,
                    id,
                    codec,
                    payload,
                } => {
                    let decoded = codec
                        .decode(rect.w, rect.h, payload)
                        .ok()
                        .filter(|px| ContentId::of_tile(rect.w, rect.h, px) == *id);
                    match decoded {
                        Some(px) if self.frame.blit(*rect, &px).is_ok() => {
                            let bytes = px.len();
                            self.cache.insert(
                                *id,
                                CachedTile {
                                    w: rect.w,
                                    h: rect.h,
                                    rgba: px,
                                },
                                bytes,
                            );
                        }
                        _ => {
                            regions.insert(*rect);
                        }
                    }
                }
                VisualOp::RefTile { x, y, id } => match self.cache.touch(id) {
                    Some(t) => {
                        let rect = Rect::new(*x, *y, t.w, t.h);
                        if self.frame.blit(rect, &t.rgba).is_err() {
                            regions.insert(rect);
                        }
                    }
                    None => report.repairs.push(RepairRequest::MissingObject {
                        id: *id,
                        x: *x,
                        y: *y,
                    }),
                },
                VisualOp::CopyRect { src_x, src_y, dst } => {
                    let src = snapshot.as_ref().expect("snapshot taken for copies");
                    let src_rect = Rect::new(*src_x, *src_y, dst.w, dst.h);
                    if self.frame.copy_from(src, src_rect, dst.x, dst.y).is_err() {
                        regions.insert(*dst);
                    }
                }
                VisualOp::Evict { id } => {
                    self.cache.remove(id);
                }
            }
            self.max_cache_entries_seen = self.max_cache_entries_seen.max(self.cache.len());
            self.max_cache_bytes_seen = self.max_cache_bytes_seen.max(self.cache.bytes());
        }
        let lost: Vec<u32> = (0..op_count).filter(|i| !seen.contains(i)).collect();
        if !lost.is_empty() {
            report
                .repairs
                .insert(0, RepairRequest::LostOps { seq, indices: lost });
        }
        report.repairs.extend(
            regions
                .into_iter()
                .map(|rect| RepairRequest::Region { rect }),
        );
        report
    }
}
