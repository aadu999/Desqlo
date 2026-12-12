//! `Channel::VisualCache` operations and their binary wire format.
//!
//! All integers are little-endian. Coordinates are `u16` (frames are at most 65535 px on
//! each edge). Every op starts with a one-byte tag:
//!
//! | tag | op           | body                                                        |
//! |----:|--------------|-------------------------------------------------------------|
//! | 1   | `PutTile`    | `x y w h:u16, codec:u8, len:u32, payload`                   |
//! | 2   | `DefineTile` | `x y w h:u16, id:[u8;32], codec:u8, len:u32, payload`       |
//! | 3   | `RefTile`    | `x y:u16, id:[u8;32]` (size comes from the cached entry)    |
//! | 4   | `CopyRect`   | `src_x src_y dst_x dst_y w h:u16`                           |
//! | 5   | `Evict`      | `id:[u8;32]`                                                |
//!
//! A frame is terminated by `FRAME_END` (`tag 0xF0, seq:u64, op_count:u32`).

use image::{ExtendedColorType, ImageEncoder, ImageFormat};

use crate::{ContentId, Rect, VisualError};

const TAG_PUT: u8 = 1;
const TAG_DEFINE: u8 = 2;
const TAG_REF: u8 = 3;
const TAG_COPY: u8 = 4;
const TAG_EVICT: u8 = 5;
const TAG_FRAME_END: u8 = 0xF0;

/// Wire size of the `FRAME_END` marker.
pub const FRAME_END_LEN: usize = 1 + 8 + 4;

/// Pixel payload codec of a tile.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum TileCodec {
    /// Uncompressed RGBA8.
    Raw = 0,
    /// Lossless WebP (RGBA8). Bit-exact.
    WebpLossless = 1,
    /// Fast JPEG (q80) for photographic / high-motion regions; upgraded lazily when settled.
    Jpeg = 2,
}

impl TileCodec {
    fn from_u8(v: u8) -> Result<Self, VisualError> {
        match v {
            0 => Ok(Self::Raw),
            1 => Ok(Self::WebpLossless),
            2 => Ok(Self::Jpeg),
            other => Err(VisualError::Codec(format!("unknown tile codec {other}"))),
        }
    }

    /// Compresses tightly packed RGBA pixels.
    pub fn encode(self, w: u32, h: u32, rgba: &[u8]) -> Result<Vec<u8>, VisualError> {
        match self {
            Self::Raw => Ok(rgba.to_vec()),
            Self::WebpLossless => {
                let mut buf = Vec::new();
                image::codecs::webp::WebPEncoder::new_lossless(&mut buf)
                    .write_image(rgba, w, h, ExtendedColorType::Rgba8)
                    .map_err(|e| VisualError::Codec(e.to_string()))?;
                Ok(buf)
            }
            Self::Jpeg => {
                let mut rgb = Vec::with_capacity((w as usize) * (h as usize) * 3);
                for px in rgba.as_chunks::<4>().0 {
                    rgb.extend_from_slice(&px[..3]);
                }
                let mut buf = Vec::new();
                image::codecs::jpeg::JpegEncoder::new_with_quality(&mut buf, 75)
                    .write_image(&rgb, w, h, ExtendedColorType::Rgb8)
                    .map_err(|e| VisualError::Codec(e.to_string()))?;
                Ok(buf)
            }
        }
    }

    /// Decompresses a payload back to tightly packed RGBA pixels of the given size.
    pub fn decode(self, w: u32, h: u32, payload: &[u8]) -> Result<Vec<u8>, VisualError> {
        let expected = w as usize * h as usize * 4;
        let rgba = match self {
            Self::Raw => payload.to_vec(),
            Self::WebpLossless => {
                let img = image::load_from_memory_with_format(payload, ImageFormat::WebP)
                    .map_err(|e| VisualError::Codec(e.to_string()))?;
                if img.width() != w || img.height() != h {
                    return Err(VisualError::Codec(format!(
                        "webp is {}x{}, op says {w}x{h}",
                        img.width(),
                        img.height()
                    )));
                }
                img.into_rgba8().into_raw()
            }
            Self::Jpeg => {
                let img = image::load_from_memory_with_format(payload, ImageFormat::Jpeg)
                    .map_err(|e| VisualError::Codec(e.to_string()))?;
                if img.width() != w || img.height() != h {
                    return Err(VisualError::Codec(format!(
                        "jpeg is {}x{}, op says {w}x{h}",
                        img.width(),
                        img.height()
                    )));
                }
                img.into_rgba8().into_raw()
            }
        };
        if rgba.len() != expected {
            return Err(VisualError::BadPayloadLength {
                expected,
                actual: rgba.len(),
            });
        }
        Ok(rgba)
    }
}

/// One visual operation. Ops in a frame are applied in order, except that `CopyRect`
/// always reads from the framebuffer as it was at the *start* of the frame.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum VisualOp {
    /// Uncached tile (baseline Desqlo `TILE_UPDATE`).
    PutTile {
        rect: Rect,
        codec: TileCodec,
        payload: Vec<u8>,
    },
    /// Draw a tile and store it in the viewer cache under `id`.
    DefineTile {
        rect: Rect,
        id: ContentId,
        codec: TileCodec,
        payload: Vec<u8>,
    },
    /// Draw a previously defined tile at `(x, y)`.
    RefTile { x: u32, y: u32, id: ContentId },
    /// Copy a rectangle of the previous frame to a new position (scroll / move).
    CopyRect { src_x: u32, src_y: u32, dst: Rect },
    /// Drop a cache entry.
    Evict { id: ContentId },
}

impl VisualOp {
    /// Destination rectangle drawn by this op, if known without cache state.
    pub fn dst_rect(&self) -> Option<Rect> {
        match self {
            Self::PutTile { rect, .. } | Self::DefineTile { rect, .. } => Some(*rect),
            Self::CopyRect { dst, .. } => Some(*dst),
            Self::RefTile { .. } | Self::Evict { .. } => None,
        }
    }

    /// Exact number of bytes this op occupies on the wire.
    pub fn wire_len(&self) -> usize {
        match self {
            Self::PutTile { payload, .. } => 1 + 8 + 1 + 4 + payload.len(),
            Self::DefineTile { payload, .. } => 1 + 8 + 32 + 1 + 4 + payload.len(),
            Self::RefTile { .. } => 1 + 4 + 32,
            Self::CopyRect { .. } => 1 + 12,
            Self::Evict { .. } => 1 + 32,
        }
    }

    /// Payload bytes carried by the op (compressed pixels only).
    pub fn payload_len(&self) -> usize {
        match self {
            Self::PutTile { payload, .. } | Self::DefineTile { payload, .. } => payload.len(),
            _ => 0,
        }
    }

    pub fn encode_into(&self, out: &mut Vec<u8>) -> Result<(), VisualError> {
        match self {
            Self::PutTile {
                rect,
                codec,
                payload,
            } => {
                out.push(TAG_PUT);
                put_rect(out, *rect)?;
                out.push(*codec as u8);
                put_payload(out, payload)?;
            }
            Self::DefineTile {
                rect,
                id,
                codec,
                payload,
            } => {
                out.push(TAG_DEFINE);
                put_rect(out, *rect)?;
                out.extend_from_slice(&id.0);
                out.push(*codec as u8);
                put_payload(out, payload)?;
            }
            Self::RefTile { x, y, id } => {
                out.push(TAG_REF);
                put_u16(out, *x)?;
                put_u16(out, *y)?;
                out.extend_from_slice(&id.0);
            }
            Self::CopyRect { src_x, src_y, dst } => {
                out.push(TAG_COPY);
                put_u16(out, *src_x)?;
                put_u16(out, *src_y)?;
                put_rect(out, *dst)?;
            }
            Self::Evict { id } => {
                out.push(TAG_EVICT);
                out.extend_from_slice(&id.0);
            }
        }
        Ok(())
    }

    pub fn decode_from(r: &mut Reader<'_>) -> Result<Self, VisualError> {
        let tag = r.u8()?;
        Ok(match tag {
            TAG_PUT => {
                let rect = r.rect()?;
                let codec = TileCodec::from_u8(r.u8()?)?;
                let payload = r.payload()?;
                Self::PutTile {
                    rect,
                    codec,
                    payload,
                }
            }
            TAG_DEFINE => {
                let rect = r.rect()?;
                let id = r.id()?;
                let codec = TileCodec::from_u8(r.u8()?)?;
                let payload = r.payload()?;
                Self::DefineTile {
                    rect,
                    id,
                    codec,
                    payload,
                }
            }
            TAG_REF => {
                let x = r.u16()?;
                let y = r.u16()?;
                let id = r.id()?;
                Self::RefTile { x, y, id }
            }
            TAG_COPY => {
                let src_x = r.u16()?;
                let src_y = r.u16()?;
                let dst = r.rect()?;
                Self::CopyRect { src_x, src_y, dst }
            }
            TAG_EVICT => Self::Evict { id: r.id()? },
            other => return Err(VisualError::Codec(format!("unknown op tag {other:#x}"))),
        })
    }
}

/// Serializes a frame: its ops followed by `FRAME_END`.
pub fn encode_frame(seq: u64, ops: &[VisualOp]) -> Result<Vec<u8>, VisualError> {
    let mut out = Vec::with_capacity(ops.iter().map(VisualOp::wire_len).sum::<usize>() + 13);
    for op in ops {
        op.encode_into(&mut out)?;
    }
    out.push(TAG_FRAME_END);
    out.extend_from_slice(&seq.to_le_bytes());
    let count =
        u32::try_from(ops.len()).map_err(|_| VisualError::Codec("too many ops in frame".into()))?;
    out.extend_from_slice(&count.to_le_bytes());
    Ok(out)
}

/// Parses a frame produced by [`encode_frame`]; returns `(seq, ops)`.
pub fn decode_frame(bytes: &[u8]) -> Result<(u64, Vec<VisualOp>), VisualError> {
    let mut r = Reader { buf: bytes, pos: 0 };
    let mut ops = Vec::new();
    loop {
        if r.peek()? == TAG_FRAME_END {
            r.u8()?;
            let seq = u64::from_le_bytes(r.take(8)?.try_into().expect("8 bytes"));
            let count = u32::from_le_bytes(r.take(4)?.try_into().expect("4 bytes"));
            if count as usize != ops.len() {
                return Err(VisualError::Codec(format!(
                    "frame end declares {count} ops, decoded {}",
                    ops.len()
                )));
            }
            if r.pos != bytes.len() {
                return Err(VisualError::Codec("trailing bytes after frame end".into()));
            }
            return Ok((seq, ops));
        }
        ops.push(VisualOp::decode_from(&mut r)?);
    }
}

fn put_u16(out: &mut Vec<u8>, v: u32) -> Result<(), VisualError> {
    let v = u16::try_from(v).map_err(|_| VisualError::Codec(format!("{v} exceeds u16")))?;
    out.extend_from_slice(&v.to_le_bytes());
    Ok(())
}

fn put_rect(out: &mut Vec<u8>, r: Rect) -> Result<(), VisualError> {
    put_u16(out, r.x)?;
    put_u16(out, r.y)?;
    put_u16(out, r.w)?;
    put_u16(out, r.h)
}

fn put_payload(out: &mut Vec<u8>, p: &[u8]) -> Result<(), VisualError> {
    let len = u32::try_from(p.len()).map_err(|_| VisualError::Codec("payload too big".into()))?;
    out.extend_from_slice(&len.to_le_bytes());
    out.extend_from_slice(p);
    Ok(())
}

/// Bounds-checked little-endian reader.
pub struct Reader<'a> {
    buf: &'a [u8],
    pos: usize,
}

impl Reader<'_> {
    fn take(&mut self, n: usize) -> Result<&[u8], VisualError> {
        let end = self
            .pos
            .checked_add(n)
            .filter(|&e| e <= self.buf.len())
            .ok_or(VisualError::Truncated)?;
        let s = &self.buf[self.pos..end];
        self.pos = end;
        Ok(s)
    }

    fn peek(&self) -> Result<u8, VisualError> {
        self.buf
            .get(self.pos)
            .copied()
            .ok_or(VisualError::Truncated)
    }

    fn u8(&mut self) -> Result<u8, VisualError> {
        Ok(self.take(1)?[0])
    }

    fn u16(&mut self) -> Result<u32, VisualError> {
        let b = self.take(2)?;
        Ok(u16::from_le_bytes([b[0], b[1]]) as u32)
    }

    fn rect(&mut self) -> Result<Rect, VisualError> {
        Ok(Rect::new(
            self.u16()?,
            self.u16()?,
            self.u16()?,
            self.u16()?,
        ))
    }

    fn id(&mut self) -> Result<ContentId, VisualError> {
        let mut id = [0u8; 32];
        id.copy_from_slice(self.take(32)?);
        Ok(ContentId(id))
    }

    fn payload(&mut self) -> Result<Vec<u8>, VisualError> {
        let b = self.take(4)?;
        let len = u32::from_le_bytes([b[0], b[1], b[2], b[3]]) as usize;
        Ok(self.take(len)?.to_vec())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sample_ops() -> Vec<VisualOp> {
        let id = ContentId::of_tile(2, 1, &[1, 2, 3, 4, 5, 6, 7, 8]);
        vec![
            VisualOp::CopyRect {
                src_x: 0,
                src_y: 16,
                dst: Rect::new(0, 0, 640, 464),
            },
            VisualOp::Evict { id },
            VisualOp::DefineTile {
                rect: Rect::new(64, 128, 2, 1),
                id,
                codec: TileCodec::Raw,
                payload: vec![1, 2, 3, 4, 5, 6, 7, 8],
            },
            VisualOp::RefTile { x: 0, y: 64, id },
            VisualOp::PutTile {
                rect: Rect::new(1, 2, 1, 1),
                codec: TileCodec::Raw,
                payload: vec![9, 9, 9, 255],
            },
        ]
    }

    #[test]
    fn frame_roundtrip_and_exact_wire_len() {
        let ops = sample_ops();
        let bytes = encode_frame(42, &ops).unwrap();
        let expected: usize = ops.iter().map(VisualOp::wire_len).sum::<usize>() + FRAME_END_LEN;
        assert_eq!(bytes.len(), expected);
        let (seq, decoded) = decode_frame(&bytes).unwrap();
        assert_eq!(seq, 42);
        assert_eq!(decoded, ops);
    }

    #[test]
    fn truncated_and_garbage_frames_are_rejected() {
        let bytes = encode_frame(1, &sample_ops()).unwrap();
        for cut in 0..bytes.len() {
            assert!(decode_frame(&bytes[..cut]).is_err(), "cut at {cut}");
        }
        assert!(decode_frame(&[0x77]).is_err());
    }

    #[test]
    fn webp_lossless_is_bit_exact() {
        let (w, h) = (64u32, 37u32);
        let mut rgba = Vec::new();
        for i in 0..w * h {
            let v = i.wrapping_mul(2_654_435_761);
            rgba.extend_from_slice(&[(v >> 3) as u8, (v >> 11) as u8, (v >> 19) as u8, 255]);
        }
        let payload = TileCodec::WebpLossless.encode(w, h, &rgba).unwrap();
        assert_eq!(
            TileCodec::WebpLossless.decode(w, h, &payload).unwrap(),
            rgba
        );
        assert!(TileCodec::WebpLossless.decode(w + 1, h, &payload).is_err());
    }
}
