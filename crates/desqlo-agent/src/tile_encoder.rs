use std::collections::HashSet;

use desqlo_proto::{TileEncoding, TileMeta};
use image::ExtendedColorType;
use image::codecs::jpeg::JpegEncoder;
use image::codecs::webp::WebPEncoder;

/// Tiles with at most this many distinct colors (UI chrome, text) are encoded as lossless
/// WebP to stay crisp; photographic tiles fall back to JPEG.
const LOSSLESS_MAX_COLORS: usize = 256;
const JPEG_QUALITY: u8 = 80;

/// One changed, encoded screen tile.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct EncodedTile {
    pub meta: TileMeta,
    pub data: Vec<u8>,
}

/// Splits RGBA frames into `tile_size`×`tile_size` tiles and emits only tiles whose pixels
/// changed since the previous frame of the same display and geometry.
pub struct TileEncoder {
    tile_size: u32,
    prev: Option<PrevFrame>,
}

struct PrevFrame {
    display_idx: u32,
    width: u32,
    height: u32,
    rgba: Vec<u8>,
}

impl TileEncoder {
    pub fn new(tile_size: u32) -> Self {
        Self {
            tile_size: tile_size.max(8),
            prev: None,
        }
    }

    /// Forgets the previous frame so the next call emits every tile (keyframe).
    pub fn reset(&mut self) {
        self.prev = None;
    }

    pub fn tile_size(&self) -> u32 {
        self.tile_size
    }

    /// Diffs `rgba` (tightly packed `w*h*4` bytes) against the previous frame and encodes
    /// the changed tiles. Malformed buffers produce no tiles.
    pub fn encode_diff(
        &mut self,
        display_idx: u32,
        w: u32,
        h: u32,
        rgba: &[u8],
    ) -> Vec<EncodedTile> {
        let expected = (w as usize) * (h as usize) * 4;
        if w == 0 || h == 0 || rgba.len() != expected {
            return Vec::new();
        }

        let prev = self
            .prev
            .as_ref()
            .filter(|p| p.display_idx == display_idx && p.width == w && p.height == h);

        let ts = self.tile_size;
        let mut tiles = Vec::new();
        for ty in (0..h).step_by(ts as usize) {
            for tx in (0..w).step_by(ts as usize) {
                let tw = ts.min(w - tx);
                let th = ts.min(h - ty);
                if let Some(p) = prev
                    && !tile_changed(&p.rgba, rgba, w, tx, ty, tw, th)
                {
                    continue;
                }
                let pixels = extract_tile(rgba, w, tx, ty, tw, th);
                if let Some(tile) = encode_tile(display_idx, tx, ty, tw, th, &pixels) {
                    tiles.push(tile);
                }
            }
        }

        match self.prev.as_mut() {
            Some(p) if p.rgba.len() == rgba.len() => {
                p.rgba.copy_from_slice(rgba);
                p.display_idx = display_idx;
                p.width = w;
                p.height = h;
            }
            _ => {
                self.prev = Some(PrevFrame {
                    display_idx,
                    width: w,
                    height: h,
                    rgba: rgba.to_vec(),
                });
            }
        }
        tiles
    }
}

fn row_range(w: u32, tx: u32, y: u32, tw: u32) -> std::ops::Range<usize> {
    let start = ((y as usize) * (w as usize) + tx as usize) * 4;
    start..start + (tw as usize) * 4
}

fn tile_changed(prev: &[u8], cur: &[u8], w: u32, tx: u32, ty: u32, tw: u32, th: u32) -> bool {
    (ty..ty + th).any(|y| {
        let r = row_range(w, tx, y, tw);
        prev[r.clone()] != cur[r]
    })
}

fn extract_tile(rgba: &[u8], w: u32, tx: u32, ty: u32, tw: u32, th: u32) -> Vec<u8> {
    let mut out = Vec::with_capacity((tw * th * 4) as usize);
    for y in ty..ty + th {
        out.extend_from_slice(&rgba[row_range(w, tx, y, tw)]);
    }
    out
}

fn few_colors(rgba: &[u8]) -> bool {
    let mut seen = HashSet::with_capacity(64);
    for px in rgba.as_chunks::<4>().0 {
        seen.insert([px[0], px[1], px[2]]);
        if seen.len() > LOSSLESS_MAX_COLORS {
            return false;
        }
    }
    true
}

fn encode_tile(
    display_idx: u32,
    x: u32,
    y: u32,
    w: u32,
    h: u32,
    rgba: &[u8],
) -> Option<EncodedTile> {
    let (encoding, data) = if few_colors(rgba) {
        let mut buf = Vec::new();
        WebPEncoder::new_lossless(&mut buf)
            .encode(rgba, w, h, ExtendedColorType::Rgba8)
            .ok()?;
        (TileEncoding::WebP, buf)
    } else {
        let rgb: Vec<u8> = rgba
            .as_chunks::<4>()
            .0
            .iter()
            .flat_map(|px| [px[0], px[1], px[2]])
            .collect();
        let mut buf = Vec::new();
        JpegEncoder::new_with_quality(&mut buf, JPEG_QUALITY)
            .encode(&rgb, w, h, ExtendedColorType::Rgb8)
            .ok()?;
        (TileEncoding::Jpeg, buf)
    };
    Some(EncodedTile {
        meta: TileMeta {
            display_idx,
            x,
            y,
            width: w,
            height: h,
            encoding,
        },
        data,
    })
}
