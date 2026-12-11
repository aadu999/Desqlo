//! Raw RGBA frames, rectangles and the fixed tile grid.

use crate::VisualError;

/// Edge length of a visual tile in pixels (matches the Desqlo MVP tile encoder).
pub const TILE_SIZE: u32 = 64;

/// Largest frame edge representable on the wire (`u16` coordinates).
pub const MAX_DIMENSION: u32 = u16::MAX as u32;

/// Axis-aligned pixel rectangle.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct Rect {
    pub x: u32,
    pub y: u32,
    pub w: u32,
    pub h: u32,
}

impl Rect {
    pub const fn new(x: u32, y: u32, w: u32, h: u32) -> Self {
        Self { x, y, w, h }
    }

    pub const fn right(&self) -> u32 {
        self.x + self.w
    }

    pub const fn bottom(&self) -> u32 {
        self.y + self.h
    }

    pub const fn area(&self) -> u64 {
        self.w as u64 * self.h as u64
    }

    pub const fn is_empty(&self) -> bool {
        self.w == 0 || self.h == 0
    }

    pub fn contains(&self, x: u32, y: u32) -> bool {
        x >= self.x && x < self.right() && y >= self.y && y < self.bottom()
    }

    /// Returns `true` if `other` lies entirely inside `self`.
    pub fn contains_rect(&self, other: &Rect) -> bool {
        other.x >= self.x
            && other.y >= self.y
            && other.right() <= self.right()
            && other.bottom() <= self.bottom()
    }

    pub fn intersect(&self, other: &Rect) -> Option<Rect> {
        let x0 = self.x.max(other.x);
        let y0 = self.y.max(other.y);
        let x1 = self.right().min(other.right());
        let y1 = self.bottom().min(other.bottom());
        (x0 < x1 && y0 < y1).then(|| Rect::new(x0, y0, x1 - x0, y1 - y0))
    }
}

/// A tightly packed `width * height * 4` RGBA8 frame.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Frame {
    width: u32,
    height: u32,
    rgba: Vec<u8>,
}

impl Frame {
    /// Creates a frame filled with a single RGBA color.
    pub fn new(width: u32, height: u32, fill: [u8; 4]) -> Result<Self, VisualError> {
        check_dims(width, height)?;
        let px = width as usize * height as usize;
        let mut rgba = Vec::with_capacity(px * 4);
        for _ in 0..px {
            rgba.extend_from_slice(&fill);
        }
        Ok(Self {
            width,
            height,
            rgba,
        })
    }

    pub fn from_rgba(width: u32, height: u32, rgba: Vec<u8>) -> Result<Self, VisualError> {
        check_dims(width, height)?;
        if rgba.len() != width as usize * height as usize * 4 {
            return Err(VisualError::BadFrameLength {
                width,
                height,
                len: rgba.len(),
            });
        }
        Ok(Self {
            width,
            height,
            rgba,
        })
    }

    pub fn width(&self) -> u32 {
        self.width
    }

    pub fn height(&self) -> u32 {
        self.height
    }

    pub fn rgba(&self) -> &[u8] {
        &self.rgba
    }

    pub fn rgba_mut(&mut self) -> &mut [u8] {
        &mut self.rgba
    }

    pub fn bounds(&self) -> Rect {
        Rect::new(0, 0, self.width, self.height)
    }

    pub fn same_geometry(&self, other: &Frame) -> bool {
        self.width == other.width && self.height == other.height
    }

    /// Byte range of the `w` pixels starting at `(x, y)`.
    #[inline]
    pub fn span(&self, x: u32, y: u32, w: u32) -> std::ops::Range<usize> {
        let start = (y as usize * self.width as usize + x as usize) * 4;
        start..start + w as usize * 4
    }

    #[inline]
    pub fn row_slice(&self, x: u32, y: u32, w: u32) -> &[u8] {
        &self.rgba[self.span(x, y, w)]
    }

    #[inline]
    pub fn pixel(&self, x: u32, y: u32) -> [u8; 4] {
        let i = (y as usize * self.width as usize + x as usize) * 4;
        [
            self.rgba[i],
            self.rgba[i + 1],
            self.rgba[i + 2],
            self.rgba[i + 3],
        ]
    }

    /// Fills `rect` (clipped to the frame) with `color`.
    pub fn fill_rect(&mut self, rect: Rect, color: [u8; 4]) {
        let Some(r) = rect.intersect(&self.bounds()) else {
            return;
        };
        for y in r.y..r.bottom() {
            let span = self.span(r.x, y, r.w);
            for px in self.rgba[span].as_chunks_mut::<4>().0 {
                px.copy_from_slice(&color);
            }
        }
    }

    #[inline]
    pub fn set_pixel(&mut self, x: u32, y: u32, color: [u8; 4]) {
        if x < self.width && y < self.height {
            let i = (y as usize * self.width as usize + x as usize) * 4;
            self.rgba[i..i + 4].copy_from_slice(&color);
        }
    }

    /// Copies the pixels of `rect` into a tightly packed buffer. `rect` must be in bounds.
    pub fn extract(&self, rect: Rect) -> Vec<u8> {
        debug_assert!(self.bounds().contains_rect(&rect));
        let mut out = Vec::with_capacity(rect.area() as usize * 4);
        for y in rect.y..rect.bottom() {
            out.extend_from_slice(self.row_slice(rect.x, y, rect.w));
        }
        out
    }

    /// Writes tightly packed `pixels` into `rect`. Fails if the rect is out of bounds or
    /// the buffer length does not match.
    pub fn blit(&mut self, rect: Rect, pixels: &[u8]) -> Result<(), VisualError> {
        if rect.is_empty() || !self.bounds().contains_rect(&rect) {
            return Err(VisualError::OutOfBounds(rect));
        }
        let row = rect.w as usize * 4;
        if pixels.len() != row * rect.h as usize {
            return Err(VisualError::BadPayloadLength {
                expected: row * rect.h as usize,
                actual: pixels.len(),
            });
        }
        for (i, y) in (rect.y..rect.bottom()).enumerate() {
            let span = self.span(rect.x, y, rect.w);
            self.rgba[span].copy_from_slice(&pixels[i * row..(i + 1) * row]);
        }
        Ok(())
    }

    /// Copies `w x h` pixels from `src` at `(sx, sy)` into `self` at `(dx, dy)`.
    pub fn copy_from(
        &mut self,
        src: &Frame,
        src_rect: Rect,
        dst_x: u32,
        dst_y: u32,
    ) -> Result<(), VisualError> {
        let dst_rect = Rect::new(dst_x, dst_y, src_rect.w, src_rect.h);
        if src_rect.is_empty()
            || !src.bounds().contains_rect(&src_rect)
            || !self.bounds().contains_rect(&dst_rect)
        {
            return Err(VisualError::OutOfBounds(dst_rect));
        }
        for row in 0..src_rect.h {
            let s = src.span(src_rect.x, src_rect.y + row, src_rect.w);
            let d = self.span(dst_x, dst_y + row, src_rect.w);
            self.rgba[d].copy_from_slice(&src.rgba[s]);
        }
        Ok(())
    }

    /// Returns `true` if `rect` has identical pixels in both frames (same geometry assumed).
    pub fn rect_equals(&self, other: &Frame, rect: Rect) -> bool {
        (rect.y..rect.bottom())
            .all(|y| self.row_slice(rect.x, y, rect.w) == other.row_slice(rect.x, y, rect.w))
    }

    /// Bounding box of all pixels that differ between two same-geometry frames.
    pub fn dirty_bounds(&self, other: &Frame) -> Option<Rect> {
        if !self.same_geometry(other) {
            return Some(self.bounds());
        }
        let w = self.width;
        let mut y0 = None;
        let mut y1 = 0;
        let mut x0 = u32::MAX;
        let mut x1 = 0;
        for y in 0..self.height {
            let a = self.row_slice(0, y, w);
            let b = other.row_slice(0, y, w);
            if a == b {
                continue;
            }
            y0.get_or_insert(y);
            y1 = y + 1;
            let first = a
                .as_chunks::<4>()
                .0
                .iter()
                .zip(b.as_chunks::<4>().0.iter())
                .position(|(p, q)| p != q)
                .unwrap_or(0) as u32;
            let last = w - a
                .as_chunks::<4>()
                .0
                .iter()
                .rev()
                .zip(b.as_chunks::<4>().0.iter().rev())
                .position(|(p, q)| p != q)
                .unwrap_or(0) as u32;
            x0 = x0.min(first);
            x1 = x1.max(last);
        }
        y0.map(|y0| Rect::new(x0, y0, x1 - x0, y1 - y0))
    }
}

fn check_dims(width: u32, height: u32) -> Result<(), VisualError> {
    if width == 0 || height == 0 || width > MAX_DIMENSION || height > MAX_DIMENSION {
        return Err(VisualError::BadDimensions { width, height });
    }
    Ok(())
}

/// Tile rectangles of a `width x height` frame in deterministic row-major order.
pub fn tile_grid(width: u32, height: u32) -> impl Iterator<Item = Rect> {
    (0..height).step_by(TILE_SIZE as usize).flat_map(move |y| {
        (0..width)
            .step_by(TILE_SIZE as usize)
            .map(move |x| Rect::new(x, y, TILE_SIZE.min(width - x), TILE_SIZE.min(height - y)))
    })
}

/// Grid tiles intersecting `rect` (clipped to the frame), row-major.
pub fn tiles_covering(width: u32, height: u32, rect: Rect) -> Vec<Rect> {
    let Some(r) = rect.intersect(&Rect::new(0, 0, width, height)) else {
        return Vec::new();
    };
    let tx0 = r.x / TILE_SIZE;
    let ty0 = r.y / TILE_SIZE;
    let tx1 = (r.right() - 1) / TILE_SIZE;
    let ty1 = (r.bottom() - 1) / TILE_SIZE;
    let mut out = Vec::new();
    for ty in ty0..=ty1 {
        for tx in tx0..=tx1 {
            let x = tx * TILE_SIZE;
            let y = ty * TILE_SIZE;
            out.push(Rect::new(
                x,
                y,
                TILE_SIZE.min(width - x),
                TILE_SIZE.min(height - y),
            ));
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn grid_covers_frame_with_partial_edges() {
        let tiles: Vec<_> = tile_grid(130, 70).collect();
        assert_eq!(tiles.len(), 3 * 2);
        assert_eq!(tiles[2], Rect::new(128, 0, 2, 64));
        assert_eq!(tiles[5], Rect::new(128, 64, 2, 6));
        let area: u64 = tiles.iter().map(Rect::area).sum();
        assert_eq!(area, 130 * 70);
    }

    #[test]
    fn dirty_bounds_is_tight() {
        let a = Frame::new(100, 50, [0, 0, 0, 255]).unwrap();
        let mut b = a.clone();
        assert_eq!(a.dirty_bounds(&b), None);
        b.set_pixel(10, 5, [1, 2, 3, 255]);
        b.set_pixel(40, 20, [1, 2, 3, 255]);
        assert_eq!(a.dirty_bounds(&b), Some(Rect::new(10, 5, 31, 16)));
    }

    #[test]
    fn tiles_covering_clips() {
        let t = tiles_covering(200, 100, Rect::new(60, 60, 10, 100));
        assert_eq!(
            t,
            vec![
                Rect::new(0, 0, 64, 64),
                Rect::new(64, 0, 64, 64),
                Rect::new(0, 64, 64, 36),
                Rect::new(64, 64, 64, 36),
            ]
        );
    }
}
