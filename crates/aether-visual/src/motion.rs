//! Deterministic scroll and region-copy motion detection.
//!
//! Detectors only *propose* a motion vector from hashes; every reported [`MotionMatch`]
//! has been verified pixel-for-pixel (`cur(x, y) == prev(x - dx, y - dy)` over the whole
//! destination rectangle), so applying it can never introduce error. Pixels the copy does
//! not explain are left to the residual tile pass ([`residual_tiles`]).

use std::collections::{BTreeMap, HashMap};

use crate::frame::tile_grid;
use crate::{Frame, Rect, VisualOp};

/// Width (vertical scroll) or height (horizontal shift) of a hashing band.
const BAND: u32 = 64;
/// Edge length of a region-copy anchor block.
const ANCHOR: u32 = 16;
/// Rows/columns whose hash occurs more often than this are too repetitive to vote.
const MAX_CANDIDATES_PER_LINE: usize = 4;
/// Minimum transitions along each axis for a block to serve as a region-copy anchor.
const MIN_ANCHOR_TEXTURE: u32 = 8;

/// Tunables of the motion detector.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct MotionConfig {
    /// Largest scroll / shift distance searched, in pixels.
    pub max_shift: u32,
    /// Search radius of the 2-D region-copy detector, in pixels.
    pub region_radius: u32,
    /// Maximum anchors probed by the region-copy detector.
    pub max_anchors: usize,
    /// Minimum number of agreeing line / anchor votes before a vector is considered.
    pub min_votes: u32,
    /// Minimum verified destination area before a copy is emitted.
    pub min_area: u64,
    pub vertical: bool,
    pub horizontal: bool,
    pub region: bool,
}

impl Default for MotionConfig {
    fn default() -> Self {
        Self {
            max_shift: 512,
            region_radius: 192,
            max_anchors: 24,
            min_votes: 3,
            min_area: (BAND * BAND) as u64,
            vertical: true,
            horizontal: true,
            region: true,
        }
    }
}

/// A verified copy: `dst` in the current frame equals `prev` at `(src_x, src_y)`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct MotionMatch {
    pub src_x: u32,
    pub src_y: u32,
    pub dst: Rect,
}

impl MotionMatch {
    pub fn dx(&self) -> i64 {
        self.dst.x as i64 - self.src_x as i64
    }

    pub fn dy(&self) -> i64 {
        self.dst.y as i64 - self.src_y as i64
    }

    pub fn to_op(&self) -> VisualOp {
        VisualOp::CopyRect {
            src_x: self.src_x,
            src_y: self.src_y,
            dst: self.dst,
        }
    }
}

/// Which detector produced a motion match.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum MotionKind {
    VerticalScroll,
    HorizontalShift,
    RegionCopy,
}

/// Outcome of motion planning for one frame.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MotionPlan {
    pub copy: Option<(MotionKind, MotionMatch)>,
    /// Tiles that must still be sent after the copy (row-major).
    pub residual: Vec<Rect>,
    /// Tiles that would be sent without motion reuse.
    pub dirty_without_motion: usize,
}

/// Multi-region motion outcome allowing up to `K` disjoint verified `CopyRect` operations
/// when independent UI regions (e.g. scroll pane + floating drag) move simultaneously.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MultiMotionPlan {
    pub copies: Vec<(MotionKind, MotionMatch)>,
    pub residual: Vec<Rect>,
    pub dirty_without_motion: usize,
}

/// Exhaustively checks that `m` maps `prev` onto `cur` exactly.
pub fn verify_match(prev: &Frame, cur: &Frame, m: &MotionMatch) -> bool {
    let src = Rect::new(m.src_x, m.src_y, m.dst.w, m.dst.h);
    prev.same_geometry(cur)
        && !m.dst.is_empty()
        && prev.bounds().contains_rect(&src)
        && cur.bounds().contains_rect(&m.dst)
        && (0..m.dst.h).all(|r| {
            cur.row_slice(m.dst.x, m.dst.y + r, m.dst.w)
                == prev.row_slice(m.src_x, m.src_y + r, m.dst.w)
        })
}

/// Tiles containing a pixel that differs from `prev` and is not covered by `copy`.
/// With `copy == None` this is the baseline dirty-tile set.
pub fn residual_tiles(prev: &Frame, cur: &Frame, copy: Option<&MotionMatch>) -> Vec<Rect> {
    if !prev.same_geometry(cur) {
        return tile_grid(cur.width(), cur.height()).collect();
    }
    match prev.dirty_bounds(cur) {
        Some(bbox) => residual_in(prev, cur, bbox, copy),
        None => Vec::new(),
    }
}

fn residual_in(prev: &Frame, cur: &Frame, bbox: Rect, copy: Option<&MotionMatch>) -> Vec<Rect> {
    let slice = copy.map(std::slice::from_ref).unwrap_or(&[]);
    residual_in_multi(prev, cur, bbox, slice)
}

/// Returns dirty tiles inside `bbox` not fully covered by any verified `CopyRect` in `copies`.
pub fn residual_in_multi(
    prev: &Frame,
    cur: &Frame,
    bbox: Rect,
    copies: &[MotionMatch],
) -> Vec<Rect> {
    tile_grid(cur.width(), cur.height())
        .filter(|t| t.intersect(&bbox).is_some())
        .filter(|t| !copies.iter().any(|m| m.dst.contains_rect(t)))
        .filter(|t| {
            (t.y..t.bottom()).any(|y| {
                // Collect sub-intervals along `t.x..t.right()` outside every copy's `dst` at row `y`.
                let mut uncovered = [(t.x, t.right()); 8];
                let mut count = 1usize;
                for m in copies {
                    let d = m.dst;
                    if y < d.y || y >= d.bottom() {
                        continue;
                    }
                    let mut next = [(0u32, 0u32); 8];
                    let mut ncount = 0usize;
                    for &(a, b) in &uncovered[..count] {
                        if d.right() <= a || d.x >= b {
                            if ncount < next.len() {
                                next[ncount] = (a, b);
                                ncount += 1;
                            }
                        } else {
                            if d.x > a && ncount < next.len() {
                                next[ncount] = (a, d.x);
                                ncount += 1;
                            }
                            if d.right() < b && ncount < next.len() {
                                next[ncount] = (d.right(), b);
                                ncount += 1;
                            }
                        }
                    }
                    uncovered = next;
                    count = ncount;
                    if count == 0 {
                        return false;
                    }
                }
                uncovered[..count].iter().any(|&(a, b)| {
                    b > a && prev.row_slice(a, y, b - a) != cur.row_slice(a, y, b - a)
                })
            })
        })
        .collect()
}

/// Plans motion reuse for one frame. Detectors run cheapest-first (vertical scroll,
/// horizontal shift, general region copy) and the first verified copy that strictly
/// reduces the residual tile count wins; otherwise no copy is emitted.
pub fn plan_motion(prev: &Frame, cur: &Frame, cfg: &MotionConfig) -> MotionPlan {
    let bbox = prev
        .same_geometry(cur)
        .then(|| prev.dirty_bounds(cur))
        .flatten();
    let Some(bbox) = bbox else {
        let residual = residual_tiles(prev, cur, None);
        return MotionPlan {
            copy: None,
            dirty_without_motion: residual.len(),
            residual,
        };
    };
    let baseline = residual_in(prev, cur, bbox, None);
    let dirty_without_motion = baseline.len();
    type Detector = fn(&Frame, &Frame, &MotionConfig, Rect) -> Option<MotionMatch>;
    let detectors: [(MotionKind, bool, Detector); 3] = [
        (MotionKind::VerticalScroll, cfg.vertical, |p, c, cfg, b| {
            detect_axis(p, c, cfg, Axis::Vertical, b)
        }),
        (
            MotionKind::HorizontalShift,
            cfg.horizontal,
            |p, c, cfg, b| detect_axis(p, c, cfg, Axis::Horizontal, b),
        ),
        (MotionKind::RegionCopy, cfg.region, region_copy),
    ];
    for (kind, enabled, detect) in detectors {
        if !enabled {
            continue;
        }
        let Some(m) = detect(prev, cur, cfg, bbox) else {
            continue;
        };
        debug_assert!(verify_match(prev, cur, &m));
        let residual = residual_in(prev, cur, bbox, Some(&m));
        if residual.len() < dirty_without_motion {
            return MotionPlan {
                copy: Some((kind, m)),
                residual,
                dirty_without_motion,
            };
        }
    }
    MotionPlan {
        copy: None,
        residual: baseline,
        dirty_without_motion,
    }
}

/// Iteratively detects up to `max_copies` disjoint verified `CopyRect` regions so frames
/// with multiple independently moving panes/windows avoid resending raw tiles.
pub fn plan_motion_multi(
    prev: &Frame,
    cur: &Frame,
    cfg: &MotionConfig,
    max_copies: usize,
) -> MultiMotionPlan {
    let first = plan_motion(prev, cur, cfg);
    let mut copies = Vec::new();
    if let Some(c) = first.copy {
        copies.push(c);
    }
    let mut residual = first.residual;
    let dirty_without_motion = first.dirty_without_motion;

    if copies.is_empty() || max_copies <= 1 {
        return MultiMotionPlan {
            copies,
            residual,
            dirty_without_motion,
        };
    }

    let full_bbox = prev
        .same_geometry(cur)
        .then(|| prev.dirty_bounds(cur))
        .flatten();
    let Some(full_bbox) = full_bbox else {
        return MultiMotionPlan {
            copies,
            residual,
            dirty_without_motion,
        };
    };

    while copies.len() < max_copies && residual.len() >= 4 {
        // Build tight bounding box over remaining uncovered residual tiles.
        let (mut min_x, mut min_y, mut max_x, mut max_y) = (u32::MAX, u32::MAX, 0u32, 0u32);
        for t in &residual {
            min_x = min_x.min(t.x);
            min_y = min_y.min(t.y);
            max_x = max_x.max(t.right());
            max_y = max_y.max(t.bottom());
        }
        let sub_bbox = Rect::new(min_x, min_y, max_x - min_x, max_y - min_y);
        let match_list: Vec<MotionMatch> = copies.iter().map(|&(_, m)| m).collect();

        let candidate = [
            (
                MotionKind::VerticalScroll,
                cfg.vertical,
                detect_axis(prev, cur, cfg, Axis::Vertical, sub_bbox),
            ),
            (
                MotionKind::HorizontalShift,
                cfg.horizontal,
                detect_axis(prev, cur, cfg, Axis::Horizontal, sub_bbox),
            ),
            (
                MotionKind::RegionCopy,
                cfg.region,
                region_copy_excluding(prev, cur, cfg, sub_bbox, &match_list),
            ),
        ]
        .into_iter()
        .find_map(|(k, enabled, m)| {
            if !enabled {
                return None;
            }
            let m = clip_disjoint(m?, &match_list, cfg.min_area)?;
            Some((k, m))
        });

        let Some((kind, m)) = candidate else {
            break;
        };
        let mut combined: Vec<MotionMatch> = copies.iter().map(|&(_, pm)| pm).collect();
        combined.push(m);
        let next_residual = residual_in_multi(prev, cur, full_bbox, &combined);
        if next_residual.len() >= residual.len() {
            break;
        }
        copies.push((kind, m));
        residual = next_residual;
    }

    MultiMotionPlan {
        copies,
        residual,
        dirty_without_motion,
    }
}

/// Trims any flat-region expansion of `m` that overlaps an existing `CopyRect`, keeping the
/// largest disjoint sub-rectangle when its area still meets `min_area`.
fn clip_disjoint(
    mut m: MotionMatch,
    exclude: &[MotionMatch],
    min_area: u64,
) -> Option<MotionMatch> {
    for ex in exclude {
        let Some(_) = m.dst.intersect(&ex.dst) else {
            continue;
        };
        let r = m.dst;
        let candidates = [
            Rect::new(r.x, r.y, ex.dst.x.saturating_sub(r.x), r.h),
            Rect::new(
                ex.dst.right(),
                r.y,
                r.right().saturating_sub(ex.dst.right()),
                r.h,
            ),
            Rect::new(r.x, r.y, r.w, ex.dst.y.saturating_sub(r.y)),
            Rect::new(
                r.x,
                ex.dst.bottom(),
                r.w,
                r.bottom().saturating_sub(ex.dst.bottom()),
            ),
        ];
        let best = candidates
            .into_iter()
            .filter(|c| !c.is_empty() && c.area() >= min_area)
            .max_by_key(|c| c.area())?;
        m = MotionMatch {
            src_x: m.src_x + (best.x - r.x),
            src_y: m.src_y + (best.y - r.y),
            dst: best,
        };
    }
    Some(m)
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Axis {
    /// Lines are rows; content moves along y.
    Vertical,
    /// Lines are columns; content moves along x.
    Horizontal,
}

fn mix(h: u64, v: u64) -> u64 {
    (h ^ v).wrapping_mul(0x9E37_79B9_7F4A_7C15).rotate_left(29)
}

fn hash_bytes(mut h: u64, bytes: &[u8]) -> u64 {
    let (words, rest) = bytes.as_chunks::<8>();
    for w in words {
        h = mix(h, u64::from_le_bytes(*w));
    }
    for &b in rest {
        h = mix(h, b as u64);
    }
    h
}

/// Hash of line `line` restricted to the cross-axis span `[b0, b0 + blen)`.
fn line_hash(f: &Frame, axis: Axis, line: u32, b0: u32, blen: u32) -> u64 {
    match axis {
        Axis::Vertical => hash_bytes(0xA5A5, f.row_slice(b0, line, blen)),
        Axis::Horizontal => {
            let mut h = 0x5A5A;
            for y in b0..b0 + blen {
                h = mix(h, u32::from_le_bytes(f.pixel(line, y)) as u64);
            }
            h
        }
    }
}

fn line_uniform(f: &Frame, axis: Axis, line: u32, b0: u32, blen: u32) -> bool {
    let first = match axis {
        Axis::Vertical => f.pixel(b0, line),
        Axis::Horizontal => f.pixel(line, b0),
    };
    (b0..b0 + blen).all(|i| match axis {
        Axis::Vertical => f.pixel(i, line) == first,
        Axis::Horizontal => f.pixel(line, i) == first,
    })
}

fn line_eq(prev: &Frame, pl: u32, cur: &Frame, cl: u32, axis: Axis, b0: u32, blen: u32) -> bool {
    match axis {
        Axis::Vertical => prev.row_slice(b0, pl, blen) == cur.row_slice(b0, cl, blen),
        Axis::Horizontal => (b0..b0 + blen).all(|y| prev.pixel(pl, y) == cur.pixel(cl, y)),
    }
}

/// Detects content that moved vertically (scrolling) by voting on per-band row hashes.
pub fn detect_vertical_scroll(
    prev: &Frame,
    cur: &Frame,
    cfg: &MotionConfig,
) -> Option<MotionMatch> {
    let bbox = prev.same_geometry(cur).then(|| prev.dirty_bounds(cur))??;
    detect_axis(prev, cur, cfg, Axis::Vertical, bbox)
}

/// Detects content that moved horizontally by voting on per-band column hashes.
pub fn detect_horizontal_shift(
    prev: &Frame,
    cur: &Frame,
    cfg: &MotionConfig,
) -> Option<MotionMatch> {
    let bbox = prev.same_geometry(cur).then(|| prev.dirty_bounds(cur))??;
    detect_axis(prev, cur, cfg, Axis::Horizontal, bbox)
}

fn detect_axis(
    prev: &Frame,
    cur: &Frame,
    cfg: &MotionConfig,
    axis: Axis,
    bbox: Rect,
) -> Option<MotionMatch> {
    // (line start, line end) along the motion axis, (band start, band end) across it.
    let (l0, l1, c0, c1, lines) = match axis {
        Axis::Vertical => (bbox.y, bbox.bottom(), bbox.x, bbox.right(), cur.height()),
        Axis::Horizontal => (bbox.x, bbox.right(), bbox.y, bbox.bottom(), cur.width()),
    };
    let search0 = l0.saturating_sub(cfg.max_shift);
    let search1 = (l1 + cfg.max_shift).min(lines);

    let mut votes: BTreeMap<i64, u32> = BTreeMap::new();
    let mut band_votes: Vec<BTreeMap<i64, u32>> = Vec::new();
    let bands: Vec<(u32, u32)> = (c0..c1)
        .step_by(BAND as usize)
        .map(|b| (b, BAND.min(c1 - b)))
        .collect();
    for &(b0, blen) in &bands {
        let mut index: HashMap<u64, Vec<u32>> = HashMap::new();
        for pl in search0..search1 {
            index
                .entry(line_hash(prev, axis, pl, b0, blen))
                .or_default()
                .push(pl);
        }
        let mut bv: BTreeMap<i64, u32> = BTreeMap::new();
        for cl in l0..l1 {
            if line_uniform(cur, axis, cl, b0, blen) {
                continue;
            }
            let Some(cands) = index.get(&line_hash(cur, axis, cl, b0, blen)) else {
                continue;
            };
            if cands.len() > MAX_CANDIDATES_PER_LINE {
                continue;
            }
            for &pl in cands {
                let d = cl as i64 - pl as i64;
                if d != 0 && d.unsigned_abs() <= cfg.max_shift as u64 {
                    *bv.entry(d).or_default() += 1;
                }
            }
        }
        for (&d, &n) in &bv {
            *votes.entry(d).or_default() += n;
        }
        band_votes.push(bv);
    }

    let (&shift, &count) = votes.iter().max_by(|a, b| {
        a.1.cmp(b.1)
            .then(b.0.abs().cmp(&a.0.abs()))
            .then(b.0.cmp(a.0))
    })?;
    if count < cfg.min_votes {
        return None;
    }

    // Seed: longest exactly matching run in the band that voted most for `shift`.
    let band_idx = band_votes
        .iter()
        .enumerate()
        .max_by(|a, b| {
            let va = a.1.get(&shift).copied().unwrap_or(0);
            let vb = b.1.get(&shift).copied().unwrap_or(0);
            va.cmp(&vb).then(b.0.cmp(&a.0))
        })
        .map(|(i, _)| i)?;
    let (b0, blen) = bands[band_idx];
    let mut best_run: Option<(u32, u32)> = None;
    let mut run_start = None;
    for cl in l0..=l1 {
        let pl = cl as i64 - shift;
        let ok = cl < l1
            && pl >= 0
            && (pl as u32) < lines
            && line_eq(prev, pl as u32, cur, cl, axis, b0, blen);
        match (ok, run_start) {
            (true, None) => run_start = Some(cl),
            (false, Some(s)) => {
                if best_run.is_none_or(|(bs, be)| cl - s > be - bs) {
                    best_run = Some((s, cl));
                }
                run_start = None;
            }
            _ => {}
        }
    }
    let (rs, re) = best_run?;
    let (dx, dy, seed) = match axis {
        Axis::Vertical => (0, shift, Rect::new(b0, rs, blen, re - rs)),
        Axis::Horizontal => (shift, 0, Rect::new(rs, b0, re - rs, blen)),
    };
    finish(prev, cur, cfg, dx, dy, seed)
}

/// Detects a moved rectangular region (e.g. a dragged window) in any direction by
/// locating distinctive anchor blocks of the current frame in the previous frame.
pub fn detect_region_copy(prev: &Frame, cur: &Frame, cfg: &MotionConfig) -> Option<MotionMatch> {
    let bbox = prev.same_geometry(cur).then(|| prev.dirty_bounds(cur))??;
    region_copy(prev, cur, cfg, bbox)
}

fn region_copy(prev: &Frame, cur: &Frame, cfg: &MotionConfig, bbox: Rect) -> Option<MotionMatch> {
    region_copy_excluding(prev, cur, cfg, bbox, &[])
}

fn region_copy_excluding(
    prev: &Frame,
    cur: &Frame,
    cfg: &MotionConfig,
    bbox: Rect,
    exclude: &[MotionMatch],
) -> Option<MotionMatch> {
    if cur.width() < ANCHOR || cur.height() < ANCHOR {
        return None;
    }
    let step = ANCHOR + ANCHOR / 2;
    // (score, block): only changed blocks textured in *both* directions make good anchors;
    // stripes or gradients that are invariant along one axis match at many offsets.
    // Blocks already covered by earlier CopyRect destinations are excluded so secondary
    // windows are discovered in `plan_motion_multi`.
    let mut anchors: Vec<(u32, Rect)> = Vec::new();
    let mut ay = bbox.y;
    while ay + ANCHOR <= bbox.bottom().min(cur.height()) {
        let mut ax = bbox.x;
        while ax + ANCHOR <= bbox.right().min(cur.width()) {
            let block = Rect::new(ax, ay, ANCHOR, ANCHOR);
            if !exclude.iter().any(|ex| ex.dst.intersect(&block).is_some()) {
                let score = block_texture(cur, block);
                if score >= MIN_ANCHOR_TEXTURE && !prev.rect_equals(cur, block) {
                    anchors.push((score, block));
                }
            }
            ax += step;
        }
        ay += step;
    }
    // Most textured first; ties broken by position for determinism.
    anchors.sort_by(|a, b| b.0.cmp(&a.0).then((a.1.y, a.1.x).cmp(&(b.1.y, b.1.x))));
    let picked: Vec<Rect> = anchors
        .into_iter()
        .take(cfg.max_anchors.max(1))
        .map(|(_, r)| r)
        .collect();
    if picked.is_empty() {
        return None;
    }

    let max_x = cur.width() - ANCHOR;
    let max_y = cur.height() - ANCHOR;
    let r = cfg.region_radius;
    let mut votes: BTreeMap<(i64, i64), (u32, Rect)> = BTreeMap::new();
    for a in picked {
        let first_row = cur.row_slice(a.x, a.y, ANCHOR);
        let key = [first_row[0], first_row[1], first_row[2], first_row[3]];
        let x0 = a.x.saturating_sub(r);
        let x1 = (a.x + r).min(max_x);
        let mut found: Vec<(u32, u32)> = Vec::new();
        'search: for sy in a.y.saturating_sub(r)..=(a.y + r).min(max_y) {
            // Candidate top-left pixels of this row, as one contiguous slice.
            let row = prev.row_slice(x0, sy, x1 - x0 + 1);
            for (k, px) in row.as_chunks::<4>().0.iter().enumerate() {
                if *px != key {
                    continue;
                }
                let sx = x0 + k as u32;
                if (sx, sy) == (a.x, a.y) || prev.row_slice(sx, sy, ANCHOR) != first_row {
                    continue;
                }
                if (1..ANCHOR).all(|row| {
                    prev.row_slice(sx, sy + row, ANCHOR) == cur.row_slice(a.x, a.y + row, ANCHOR)
                }) {
                    found.push((sx, sy));
                    if found.len() > MAX_CANDIDATES_PER_LINE {
                        break 'search;
                    }
                }
            }
        }
        if found.len() > MAX_CANDIDATES_PER_LINE {
            continue;
        }
        for (sx, sy) in found {
            let v = votes
                .entry((a.x as i64 - sx as i64, a.y as i64 - sy as i64))
                .or_insert((0, a));
            v.0 += 1;
        }
    }
    let (&(dx, dy), &(count, seed)) = votes.iter().max_by(|a, b| {
        let ma = a.0.0.abs() + a.0.1.abs();
        let mb = b.0.0.abs() + b.0.1.abs();
        a.1.0.cmp(&b.1.0).then(mb.cmp(&ma)).then(b.0.cmp(a.0))
    })?;
    if count < cfg.min_votes {
        return None;
    }
    finish(prev, cur, cfg, dx, dy, seed)
}

/// `min(horizontal, vertical)` count of neighbouring pixel transitions inside `r`.
fn block_texture(f: &Frame, r: Rect) -> u32 {
    let (mut horiz, mut vert) = (0u32, 0u32);
    for y in r.y..r.bottom() {
        for x in r.x..r.right() {
            let p = f.pixel(x, y);
            if x + 1 < r.right() && f.pixel(x + 1, y) != p {
                horiz += 1;
            }
            if y + 1 < r.bottom() && f.pixel(x, y + 1) != p {
                vert += 1;
            }
        }
    }
    horiz.min(vert)
}

fn finish(
    prev: &Frame,
    cur: &Frame,
    cfg: &MotionConfig,
    dx: i64,
    dy: i64,
    seed: Rect,
) -> Option<MotionMatch> {
    let dst = grow_match(prev, cur, dx, dy, seed)?;
    if dst.area() < cfg.min_area {
        return None;
    }
    let m = MotionMatch {
        src_x: (dst.x as i64 - dx) as u32,
        src_y: (dst.y as i64 - dy) as u32,
        dst,
    };
    verify_match(prev, cur, &m).then_some(m)
}

/// Greedily grows `seed` on all four sides while every added row/column still satisfies
/// `cur(x, y) == prev(x - dx, y - dy)` with the source in bounds. Returns `None` if the
/// seed itself does not match.
fn grow_match(prev: &Frame, cur: &Frame, dx: i64, dy: i64, seed: Rect) -> Option<Rect> {
    let (w, h) = (cur.width() as i64, cur.height() as i64);
    let src_ok = |x: i64, y: i64| x - dx >= 0 && x - dx < w && y - dy >= 0 && y - dy < h;
    let row_ok = |y: u32, x0: u32, len: u32| {
        src_ok(x0 as i64, y as i64)
            && src_ok((x0 + len - 1) as i64, y as i64)
            && cur.row_slice(x0, y, len)
                == prev.row_slice((x0 as i64 - dx) as u32, (y as i64 - dy) as u32, len)
    };
    // Number of consecutive matching pixels in row `y` starting at `x` and walking in
    // direction `step` (+1 / -1), at most `limit`.
    let run = |y: u32, x: u32, step: i64, limit: u32| -> u32 {
        let sy = y as i64 - dy;
        if sy < 0 || sy >= h {
            return 0;
        }
        let mut n = 0;
        let mut cx = x as i64;
        while n < limit && cx >= 0 && cx < w && cx - dx >= 0 && cx - dx < w {
            if cur.pixel(cx as u32, y) != prev.pixel((cx - dx) as u32, sy as u32) {
                break;
            }
            n += 1;
            cx += step;
        }
        n
    };
    if seed.is_empty() || !cur.bounds().contains_rect(&seed) {
        return None;
    }
    if !(seed.y..seed.bottom()).all(|y| row_ok(y, seed.x, seed.w)) {
        return None;
    }
    let mut r = seed;
    loop {
        let before = r;
        while r.y > 0 && row_ok(r.y - 1, r.x, r.w) {
            r.y -= 1;
            r.h += 1;
        }
        while r.bottom() < cur.height() && row_ok(r.bottom(), r.x, r.w) {
            r.h += 1;
        }
        if r.x > 0 {
            let grow = (r.y..r.bottom()).fold(r.x, |m, y| m.min(run(y, r.x - 1, -1, m)));
            r.x -= grow;
            r.w += grow;
        }
        if r.right() < cur.width() {
            let room = cur.width() - r.right();
            let grow = (r.y..r.bottom()).fold(room, |m, y| m.min(run(y, r.right(), 1, m)));
            r.w += grow;
        }
        if r == before {
            return Some(r);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Deterministic "text-like" content: every row and column is distinct.
    fn textured(w: u32, h: u32, seed: u32) -> Frame {
        let mut f = Frame::new(w, h, [20, 20, 30, 255]).unwrap();
        for y in 0..h {
            for x in 0..w {
                let v = (x.wrapping_mul(73_856_093) ^ (y + seed).wrapping_mul(19_349_663))
                    .wrapping_mul(2_654_435_761);
                if v.is_multiple_of(3) {
                    f.set_pixel(
                        x,
                        y,
                        [(v >> 8) as u8, (v >> 16) as u8, (v >> 24) as u8, 255],
                    );
                }
            }
        }
        f
    }

    /// Scrolls the rows of `area` of `prev` up by `dy` (content moves up), filling the
    /// uncovered strip with fresh content.
    fn scroll_up(prev: &Frame, area: Rect, dy: u32, fresh_seed: u32) -> Frame {
        let mut cur = prev.clone();
        cur.copy_from(
            prev,
            Rect::new(area.x, area.y + dy, area.w, area.h - dy),
            area.x,
            area.y,
        )
        .unwrap();
        let fresh = textured(prev.width(), prev.height(), fresh_seed);
        let strip = Rect::new(area.x, area.bottom() - dy, area.w, dy);
        cur.copy_from(&fresh, strip, strip.x, strip.y).unwrap();
        cur
    }

    fn apply_plan(prev: &Frame, cur: &Frame, plan: &MotionPlan) -> Frame {
        let mut out = prev.clone();
        if let Some((_, m)) = plan.copy {
            out.copy_from(
                prev,
                Rect::new(m.src_x, m.src_y, m.dst.w, m.dst.h),
                m.dst.x,
                m.dst.y,
            )
            .unwrap();
        }
        for t in &plan.residual {
            out.blit(*t, &cur.extract(*t)).unwrap();
        }
        out
    }

    #[test]
    fn terminal_scroll_up_is_detected_and_exact() {
        let prev = textured(320, 240, 0);
        let cur = scroll_up(&prev, prev.bounds(), 16, 999);
        let m = detect_vertical_scroll(&prev, &cur, &MotionConfig::default()).unwrap();
        assert_eq!((m.dx(), m.dy()), (0, -16));
        assert_eq!(m.dst, Rect::new(0, 0, 320, 224));
        let plan = plan_motion(&prev, &cur, &MotionConfig::default());
        assert_eq!(plan.copy.unwrap().0, MotionKind::VerticalScroll);
        // Only the bottom tile row (uncovered strip) remains dirty.
        assert_eq!(plan.residual.len(), 5);
        assert!(plan.residual.len() < plan.dirty_without_motion);
        assert_eq!(apply_plan(&prev, &cur, &plan), cur);
    }

    #[test]
    fn editor_scroll_down_is_detected_and_exact() {
        // Content moves down by 37 px (scrolling towards the top of a document).
        let prev = textured(256, 256, 5);
        let fresh = textured(256, 256, 77);
        let mut cur = prev.clone();
        cur.copy_from(&prev, Rect::new(0, 0, 256, 219), 0, 37)
            .unwrap();
        cur.copy_from(&fresh, Rect::new(0, 0, 256, 37), 0, 0)
            .unwrap();
        let plan = plan_motion(&prev, &cur, &MotionConfig::default());
        let (kind, m) = plan.copy.unwrap();
        assert_eq!(kind, MotionKind::VerticalScroll);
        assert_eq!(m.dy(), 37);
        assert!(verify_match(&prev, &cur, &m));
        assert_eq!(apply_plan(&prev, &cur, &plan), cur);
    }

    #[test]
    fn sticky_header_and_static_sidebar_stay_out_of_the_copy() {
        let prev = textured(384, 320, 1);
        // Header rows 0..40 and sidebar columns 0..70 are static; body scrolls by 23.
        let body = Rect::new(70, 40, 314, 280);
        let cur = scroll_up(&prev, body, 23, 4242);
        let plan = plan_motion(&prev, &cur, &MotionConfig::default());
        let (_, m) = plan.copy.unwrap();
        assert_eq!(m.dy(), -23);
        assert!(body.contains_rect(&m.dst), "copy {m:?} leaked outside body");
        assert_eq!(m.dst, Rect::new(70, 40, 314, 257));
        assert_eq!(apply_plan(&prev, &cur, &plan), cur);
        assert!(plan.residual.len() < plan.dirty_without_motion);
    }

    #[test]
    fn horizontal_shift_is_detected() {
        let prev = textured(256, 128, 3);
        let fresh = textured(256, 128, 8);
        let mut cur = prev.clone();
        cur.copy_from(&prev, Rect::new(19, 0, 237, 128), 0, 0)
            .unwrap();
        cur.copy_from(&fresh, Rect::new(237, 0, 19, 128), 237, 0)
            .unwrap();
        let m = detect_horizontal_shift(&prev, &cur, &MotionConfig::default()).unwrap();
        assert_eq!((m.dx(), m.dy()), (-19, 0));
        let plan = plan_motion(&prev, &cur, &MotionConfig::default());
        assert_eq!(apply_plan(&prev, &cur, &plan), cur);
    }

    #[test]
    fn dragged_window_is_detected_as_region_copy() {
        let bg = Frame::new(512, 384, [40, 90, 140, 255]).unwrap();
        let win = textured(160, 120, 11);
        let mut prev = bg.clone();
        prev.copy_from(&win, win.bounds(), 100, 80).unwrap();
        let mut cur = bg.clone();
        cur.copy_from(&win, win.bounds(), 113, 74).unwrap();
        let m = detect_region_copy(&prev, &cur, &MotionConfig::default()).unwrap();
        assert_eq!((m.dx(), m.dy()), (13, -6));
        assert!(m.dst.contains_rect(&Rect::new(113, 74, 160, 120)));
        let plan = plan_motion(&prev, &cur, &MotionConfig::default());
        assert!(plan.copy.is_some());
        assert_eq!(apply_plan(&prev, &cur, &plan), cur);
    }

    /// Regression: list rows with alternating stripe backgrounds produce blocks that are
    /// invariant along x and match at many offsets; anchors must come from 2-D texture.
    #[test]
    fn dragged_striped_list_window_is_detected() {
        let bg = Frame::new(640, 400, [40, 90, 140, 255]).unwrap();
        let mut win = Frame::new(240, 180, [242, 242, 245, 255]).unwrap();
        for row in 0..180 / 24 {
            if row % 2 == 1 {
                win.fill_rect(Rect::new(0, row * 24, 240, 24), [232, 234, 240, 255]);
            }
            let label = textured(40, 12, row * 13);
            win.copy_from(&label, label.bounds(), 30 + (row * 17) % 60, row * 24 + 6)
                .unwrap();
        }
        let mut prev = bg.clone();
        prev.copy_from(&win, win.bounds(), 150, 90).unwrap();
        let mut cur = bg.clone();
        cur.copy_from(&win, win.bounds(), 161, 95).unwrap();
        let plan = plan_motion(&prev, &cur, &MotionConfig::default());
        let (kind, m) = plan.copy.expect("window move not detected");
        assert_eq!(kind, MotionKind::RegionCopy);
        assert_eq!((m.dx(), m.dy()), (11, 5));
        assert!(m.dst.contains_rect(&Rect::new(161, 95, 240, 180)));
        assert_eq!(apply_plan(&prev, &cur, &plan), cur);
    }

    #[test]
    fn random_noise_produces_no_false_motion() {
        let prev = textured(256, 192, 0);
        let mut cur = prev.clone();
        let mut s = 12345u64;
        for _ in 0..400 {
            s = s.wrapping_mul(6_364_136_223_846_793_005).wrapping_add(1);
            let x = ((s >> 33) % 256) as u32;
            let y = ((s >> 17) % 192) as u32;
            cur.set_pixel(x, y, [(s >> 8) as u8, (s >> 40) as u8, 7, 255]);
        }
        let cfg = MotionConfig::default();
        assert_eq!(detect_vertical_scroll(&prev, &cur, &cfg), None);
        assert_eq!(detect_horizontal_shift(&prev, &cur, &cfg), None);
        assert_eq!(detect_region_copy(&prev, &cur, &cfg), None);
        let plan = plan_motion(&prev, &cur, &cfg);
        assert_eq!(plan.copy, None);
        assert_eq!(plan.residual, residual_tiles(&prev, &cur, None));
        assert_eq!(apply_plan(&prev, &cur, &plan), cur);
    }

    #[test]
    fn identical_frames_need_nothing() {
        let f = textured(128, 128, 2);
        let plan = plan_motion(&f, &f, &MotionConfig::default());
        assert_eq!(plan.copy, None);
        assert!(plan.residual.is_empty());
    }

    #[test]
    fn verify_rejects_inexact_or_out_of_bounds_matches() {
        let prev = textured(128, 128, 0);
        let cur = scroll_up(&prev, prev.bounds(), 8, 3);
        let good = MotionMatch {
            src_x: 0,
            src_y: 8,
            dst: Rect::new(0, 0, 128, 120),
        };
        assert!(verify_match(&prev, &cur, &good));
        let too_tall = MotionMatch {
            dst: Rect::new(0, 0, 128, 121),
            ..good
        };
        assert!(!verify_match(&prev, &cur, &too_tall));
        let wrong = MotionMatch { src_y: 9, ..good };
        assert!(!verify_match(&prev, &cur, &wrong));
    }
}
