//! Host encoder -> wire -> viewer framebuffer, including loss, desync and repair.

use aether_visual::{
    CacheLimits, ClientFramebuffer, EncodedFrame, EncoderConfig, EncoderMode, Frame, Rect,
    RepairRequest, TileCodec, VisualEncoder, VisualOp, decode_frame, encode_frame,
};

fn textured(w: u32, h: u32, seed: u32) -> Frame {
    let mut f = Frame::new(w, h, [24, 26, 33, 255]).unwrap();
    for y in 0..h {
        for x in 0..w {
            let v = (x.wrapping_mul(73_856_093) ^ (y + seed).wrapping_mul(19_349_663))
                .wrapping_mul(2_654_435_761);
            if v.is_multiple_of(4) {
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

fn cfg(mode: EncoderMode, cache: CacheLimits) -> EncoderConfig {
    EncoderConfig {
        cache,
        ..EncoderConfig::new(mode)
    }
}

/// Serializes, parses and applies a frame losslessly; returns repairs.
fn deliver(client: &mut ClientFramebuffer, enc: &EncodedFrame) -> Vec<RepairRequest> {
    let bytes = encode_frame(enc.seq, &enc.ops).unwrap();
    assert_eq!(bytes.len(), enc.stats.wire_bytes);
    let (seq, ops) = decode_frame(&bytes).unwrap();
    client.apply_ops(seq, &ops).repairs
}

#[test]
fn every_mode_reconstructs_bit_exact() {
    let a = textured(200, 150, 0);
    let mut b = a.clone();
    b.copy_from(&a, Rect::new(0, 9, 200, 141), 0, 0).unwrap();
    b.copy_from(&textured(200, 150, 50), Rect::new(0, 141, 200, 9), 0, 141)
        .unwrap();
    for mode in EncoderMode::ALL {
        let mut enc = VisualEncoder::new(EncoderConfig::new(mode));
        let mut client = ClientFramebuffer::new(200, 150, CacheLimits::default()).unwrap();
        for f in [&a, &b, &a, &b] {
            let e = enc.encode(f).unwrap();
            assert!(deliver(&mut client, &e).is_empty());
            assert_eq!(client.frame(), f, "{mode:?}");
        }
    }
}

#[test]
fn cache_turns_revisited_content_into_refs() {
    let a = textured(256, 128, 1);
    let b = textured(256, 128, 2);
    let mut totals = Vec::new();
    for mode in [EncoderMode::BaselineDirtyTiles, EncoderMode::TilesPlusCache] {
        let mut enc = VisualEncoder::new(EncoderConfig::new(mode));
        let mut client = ClientFramebuffer::new(256, 128, CacheLimits::default()).unwrap();
        let mut last = None;
        for f in [&a, &b, &a, &b] {
            let e = enc.encode(f).unwrap();
            assert!(deliver(&mut client, &e).is_empty());
            assert_eq!(client.frame(), f);
            last = Some(e);
        }
        let last = last.unwrap();
        if mode.uses_cache() {
            assert_eq!(last.stats.ref_tiles, 8);
            assert_eq!(last.stats.tile_encodes, 0);
            assert!(
                last.ops
                    .iter()
                    .all(|o| matches!(o, VisualOp::RefTile { .. }))
            );
        }
        totals.push(last.stats.wire_bytes);
    }
    assert!(
        totals[1] * 10 < totals[0],
        "cache {} vs baseline {}",
        totals[1],
        totals[0]
    );
}

#[test]
fn repeated_tiles_within_one_frame_are_defined_once() {
    let f = Frame::new(256, 256, [255, 255, 255, 255]).unwrap();
    let mut enc = VisualEncoder::new(EncoderConfig::new(EncoderMode::TilesPlusCache));
    let e = enc.encode(&f).unwrap();
    assert_eq!(e.stats.define_tiles, 1);
    assert_eq!(e.stats.ref_tiles, 15);
    let mut client = ClientFramebuffer::new(256, 256, CacheLimits::default()).unwrap();
    assert!(deliver(&mut client, &e).is_empty());
    assert_eq!(client.frame(), &f);
}

#[test]
fn dropped_ops_are_repaired_selectively() {
    let a = textured(320, 192, 3);
    let mut b = a.clone();
    b.copy_from(&a, Rect::new(0, 21, 320, 171), 0, 0).unwrap();
    b.copy_from(&textured(320, 192, 9), Rect::new(0, 171, 320, 21), 0, 171)
        .unwrap();
    // (mode, lose the first op?) — in motion mode op 0 is the CopyRect.
    let cases = EncoderMode::ALL
        .iter()
        .flat_map(|&m| [(m, false), (m, true)]);
    for (mode, lose_first) in cases {
        let mut enc = VisualEncoder::new(EncoderConfig::new(mode));
        let mut client = ClientFramebuffer::new(320, 192, CacheLimits::default()).unwrap();
        assert!(deliver(&mut client, &enc.encode(&a).unwrap()).is_empty());

        let e = enc.encode(&b).unwrap();
        assert!(e.ops.len() >= 3, "{mode:?} produced {} ops", e.ops.len());
        let last = e.ops.len() as u32 - 1;
        let lost = if lose_first {
            vec![0, last]
        } else {
            vec![1, last]
        };
        let delivered: Vec<(u32, &VisualOp)> = e
            .ops
            .iter()
            .enumerate()
            .map(|(i, o)| (i as u32, o))
            .filter(|(i, _)| !lost.contains(i))
            .collect();
        let report = client.apply_frame(e.seq, e.ops.len() as u32, &delivered);
        assert_eq!(
            report.repairs,
            vec![RepairRequest::LostOps {
                seq: e.seq,
                indices: lost.clone()
            }]
        );
        assert_ne!(client.frame(), &b);
        let untouched = client.frame().clone();

        let fix = enc.repair(&report.repairs).unwrap();
        if !lose_first {
            assert_eq!(fix.stats.residual_tiles, 2, "repair should be selective");
        }
        let fixed_tiles: Vec<Rect> = fix.ops.iter().filter_map(VisualOp::dst_rect).collect();
        assert!(deliver(&mut client, &fix).is_empty());
        assert_eq!(client.frame(), &b, "{mode:?}");
        // Repair rewrote only the requested tiles.
        for t in aether_visual::frame::tile_grid(320, 192) {
            if !fixed_tiles.contains(&t) {
                assert!(untouched.rect_equals(client.frame(), t));
            }
        }
        // The stream continues normally afterwards.
        let e = enc.encode(&a).unwrap();
        assert!(deliver(&mut client, &e).is_empty());
        assert_eq!(client.frame(), &a);
    }
}

#[test]
fn stale_reference_triggers_missing_object_and_recovers() {
    let a = textured(256, 128, 4);
    let b = textured(256, 128, 5);
    // The host believes the viewer holds 64 tiles; the viewer actually only keeps 8, so
    // revisiting `a` references ids the viewer already evicted.
    let mut enc = VisualEncoder::new(cfg(
        EncoderMode::TilesPlusCache,
        CacheLimits {
            max_entries: 64,
            max_bytes: 64 * 16384,
        },
    ));
    let viewer_limits = CacheLimits {
        max_entries: 8,
        max_bytes: 8 * 16384,
    };
    let mut client = ClientFramebuffer::new(256, 128, viewer_limits).unwrap();
    for f in [&a, &b] {
        assert!(deliver(&mut client, &enc.encode(f).unwrap()).is_empty());
    }
    // `b` is untouched by the desync and must stay correct after repair.
    let e = enc.encode(&a).unwrap();
    let repairs = deliver(&mut client, &e);
    assert_eq!(repairs.len(), 8);
    assert!(
        repairs
            .iter()
            .all(|r| matches!(r, RepairRequest::MissingObject { .. }))
    );
    let fix = enc.repair(&repairs).unwrap();
    assert_eq!(fix.stats.define_tiles, 8);
    assert_eq!(fix.stats.ref_tiles, 0);
    assert!(deliver(&mut client, &fix).is_empty());
    assert_eq!(client.frame(), &a);
    assert!(client.cache().len() <= viewer_limits.max_entries);
}

#[test]
fn corrupt_payload_is_reported_as_region_and_repaired() {
    let a = textured(128, 128, 6);
    let mut enc = VisualEncoder::new(EncoderConfig::new(EncoderMode::TilesPlusCache));
    let mut client = ClientFramebuffer::new(128, 128, CacheLimits::default()).unwrap();
    let mut e = enc.encode(&a).unwrap();
    let VisualOp::DefineTile { rect, payload, .. } = &mut e.ops[1] else {
        panic!("expected define");
    };
    let bad_rect = *rect;
    payload.truncate(payload.len() / 2);
    let repairs = client.apply_ops(e.seq, &e.ops).repairs;
    assert_eq!(repairs, vec![RepairRequest::Region { rect: bad_rect }]);
    let fix = enc.repair(&repairs).unwrap();
    assert_eq!(fix.stats.residual_tiles, 1);
    assert!(deliver(&mut client, &fix).is_empty());
    assert_eq!(client.frame(), &a);
}

/// Adversarial churn through the full encoder/viewer pair: bounds always hold and the
/// host mirror stays identical to the viewer cache.
#[test]
fn cache_bounds_and_mirror_sync_under_tile_churn() {
    let limits = CacheLimits {
        max_entries: 23,
        max_bytes: 19 * 64 * 64 * 4,
    };
    let (w, h) = (320u32, 200u32);
    let palette: Vec<Frame> = (0..40).map(|s| textured(64, 64, s * 7)).collect();
    let mut enc = VisualEncoder::new(EncoderConfig {
        codec: TileCodec::Raw,
        ..cfg(EncoderMode::TilesPlusCache, limits)
    });
    let mut client = ClientFramebuffer::new(w, h, limits).unwrap();
    let mut frame = Frame::new(w, h, [0, 0, 0, 255]).unwrap();
    let mut s = 0xDEAD_BEEFu64;
    for _ in 0..120 {
        for _ in 0..6 {
            s ^= s << 13;
            s ^= s >> 7;
            s ^= s << 17;
            let tx = (s % 5) as u32 * 64;
            let ty = ((s >> 8) % 4) as u32 * 64;
            let src = &palette[((s >> 16) % 40) as usize];
            let r = Rect::new(tx, ty, 64, 64.min(h - ty));
            frame
                .copy_from(src, Rect::new(0, 0, r.w, r.h), r.x, r.y)
                .unwrap();
        }
        let e = enc.encode(&frame).unwrap();
        assert!(deliver(&mut client, &e).is_empty());
        assert_eq!(client.frame(), &frame);
        assert!(client.cache().len() <= limits.max_entries);
        assert!(client.cache().bytes() <= limits.max_bytes);
        assert_eq!(
            client.cache().ids_by_recency(),
            enc.mirror().ids_by_recency()
        );
    }
    let (entries, bytes) = client.cache_high_water();
    assert!(entries <= limits.max_entries && bytes <= limits.max_bytes);
}
