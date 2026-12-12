//! Ablation runner: encodes every workload with every arm, ships the bytes through the real
//! wire codec into a viewer framebuffer, and asserts bit-exact reconstruction.

use std::time::{Duration, Instant};

use aether_visual::{
    CacheLimits, ClientFramebuffer, EncodedFrame, EncoderConfig, EncoderMode, MotionConfig,
    RepairRequest, TileCodec, VisualEncoder, VisualOp, decode_frame, encode_frame,
};
use anyhow::{Context, Result, bail, ensure};
use serde::Serialize;

use crate::workloads::{SplitMix64, Workload, WorkloadParams};

/// Repair round trips allowed per frame before the run is declared broken.
const MAX_REPAIR_ROUNDS: usize = 4;

#[derive(Debug, Clone)]
pub struct BenchConfig {
    pub params: WorkloadParams,
    pub cache: CacheLimits,
    pub workloads: Vec<Workload>,
    /// Independent per-op drop probability for the loss experiment, in permille (0 = off).
    pub loss_permille: u32,
    /// Include the `aether_fovea` hybrid JPEG + settled lossless WebP arm.
    pub include_fovea: bool,
}

impl Default for BenchConfig {
    fn default() -> Self {
        Self {
            params: WorkloadParams::default(),
            cache: CacheLimits::default(),
            workloads: Workload::ALL.to_vec(),
            loss_permille: 50,
            include_fovea: false,
        }
    }
}

/// Deterministic results of one (workload, arm) pair.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct ArmResult {
    pub workload: &'static str,
    pub mode: &'static str,
    pub frames: u32,
    pub keyframe_wire_bytes: u64,
    /// Bytes for frames 1.. (everything after the initial keyframe).
    pub steady_wire_bytes: u64,
    pub total_wire_bytes: u64,
    pub steady_payload_bytes: u64,
    pub steady_bytes_per_frame: f64,
    /// Steady-state bytes relative to `baseline_dirty_tiles` (1.0 = same).
    pub steady_bytes_vs_baseline: f64,
    pub max_frame_wire_bytes: u64,
    /// Changed tiles (pixel diff vs previous frame), steady state.
    pub steady_dirty_tiles: u64,
    /// Tiles that still carried or referenced pixels after motion reuse, steady state.
    pub steady_residual_tiles: u64,
    pub put_tiles: u64,
    pub define_tiles: u64,
    pub ref_tiles: u64,
    pub evicts: u64,
    pub copy_rects: u64,
    pub copy_pixels: u64,
    /// WebP encoder invocations (cache hits skip encoding).
    pub tile_encodes: u64,
    pub frames_with_motion: u32,
    pub bit_exact_frames: u32,
    pub cache_peak_entries: u64,
    pub cache_peak_bytes: u64,
    /// Host cache mirror equalled the viewer cache (ids and LRU order) after every frame.
    pub mirror_in_sync: bool,
}

/// Selective-repair experiment under random op loss (cache + motion arm).
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct LossResult {
    pub workload: &'static str,
    pub mode: &'static str,
    pub loss_permille: u32,
    pub frames: u32,
    pub ops_sent: u64,
    pub ops_dropped: u64,
    pub frames_with_loss: u32,
    pub repair_requests: u64,
    pub repair_rounds: u64,
    pub repair_tiles: u64,
    pub repair_wire_bytes: u64,
    /// Bytes a full keyframe resend would cost per loss event (`frames_with_loss` x keyframe).
    pub keyframe_resend_equivalent_bytes: u64,
    pub bit_exact_frames_after_repair: u32,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct ReportConfig {
    pub width: u32,
    pub height: u32,
    pub frames: u32,
    pub seed: u64,
    pub tile_size: u32,
    pub tile_codec: &'static str,
    pub cache_max_entries: usize,
    pub cache_max_bytes: usize,
    pub motion: MotionSummary,
    pub loss_permille: u32,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct MotionSummary {
    pub max_shift: u32,
    pub region_radius: u32,
    pub max_anchors: usize,
    pub min_votes: u32,
    pub min_area: u64,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct WorkloadInfo {
    pub name: &'static str,
    pub description: &'static str,
}

/// Machine-independent benchmark report (byte-identical across runs with the same config).
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct BenchReport {
    pub schema: &'static str,
    pub config: ReportConfig,
    pub workloads: Vec<WorkloadInfo>,
    pub arms: Vec<ArmResult>,
    pub loss: Vec<LossResult>,
}

/// Wall-clock timings (machine dependent; never part of the JSON report).
#[derive(Debug, Clone, PartialEq)]
pub struct ArmTiming {
    pub workload: &'static str,
    pub mode: &'static str,
    pub encode: Duration,
    pub decode_apply: Duration,
    pub frames: u32,
}

pub struct BenchOutput {
    pub report: BenchReport,
    pub timings: Vec<ArmTiming>,
}

fn round4(x: f64) -> f64 {
    (x * 10_000.0).round() / 10_000.0
}

/// Ships an encoded frame through the wire codec and applies it; returns repair requests.
fn ship(
    client: &mut ClientFramebuffer,
    enc: &EncodedFrame,
    decode_apply: &mut Duration,
) -> Result<Vec<RepairRequest>> {
    let bytes = encode_frame(enc.seq, &enc.ops)?;
    ensure!(
        bytes.len() == enc.stats.wire_bytes,
        "wire accounting mismatch: {} serialized vs {} accounted",
        bytes.len(),
        enc.stats.wire_bytes
    );
    let t = Instant::now();
    let (seq, ops) = decode_frame(&bytes)?;
    let report = client.apply_ops(seq, &ops);
    *decode_apply += t.elapsed();
    Ok(report.repairs)
}

fn encoder_config(mode: EncoderMode, cache: CacheLimits) -> EncoderConfig {
    EncoderConfig {
        mode,
        codec: TileCodec::WebpLossless,
        cache,
        motion: MotionConfig::default(),
    }
}

fn run_arm(cfg: &BenchConfig, wl: Workload, mode: EncoderMode) -> Result<(ArmResult, ArmTiming)> {
    let p = &cfg.params;
    let mut enc = VisualEncoder::new(encoder_config(mode, cfg.cache));
    let mut client = ClientFramebuffer::new(p.width, p.height, cfg.cache)?;
    let mut r = ArmResult {
        workload: wl.name(),
        mode: mode.name(),
        frames: p.frames,
        keyframe_wire_bytes: 0,
        steady_wire_bytes: 0,
        total_wire_bytes: 0,
        steady_payload_bytes: 0,
        steady_bytes_per_frame: 0.0,
        steady_bytes_vs_baseline: 1.0,
        max_frame_wire_bytes: 0,
        steady_dirty_tiles: 0,
        steady_residual_tiles: 0,
        put_tiles: 0,
        define_tiles: 0,
        ref_tiles: 0,
        evicts: 0,
        copy_rects: 0,
        copy_pixels: 0,
        tile_encodes: 0,
        frames_with_motion: 0,
        bit_exact_frames: 0,
        cache_peak_entries: 0,
        cache_peak_bytes: 0,
        mirror_in_sync: true,
    };
    let mut timing = ArmTiming {
        workload: wl.name(),
        mode: mode.name(),
        encode: Duration::ZERO,
        decode_apply: Duration::ZERO,
        frames: p.frames,
    };
    let mut last_frame = None;
    for i in 0..p.frames {
        let frame = wl.render(p, i);
        let t = Instant::now();
        let e = enc.encode(&frame)?;
        timing.encode += t.elapsed();
        let repairs = ship(&mut client, &e, &mut timing.decode_apply)?;
        if !repairs.is_empty() {
            bail!(
                "{} / {}: lossless frame {i} requested repair: {repairs:?}",
                wl.name(),
                mode.name()
            );
        }
        if client.frame() != &frame {
            if !mode.uses_fovea() {
                bail!(
                    "{} / {}: frame {i} is not bit-exact",
                    wl.name(),
                    mode.name()
                );
            }
        } else {
            r.bit_exact_frames += 1;
        }
        if mode.uses_cache() && client.cache().ids_by_recency() != enc.mirror().ids_by_recency() {
            r.mirror_in_sync = false;
        }
        let s = &e.stats;
        let wire = s.wire_bytes as u64;
        r.total_wire_bytes += wire;
        r.max_frame_wire_bytes = r.max_frame_wire_bytes.max(wire);
        if i == 0 {
            r.keyframe_wire_bytes = wire;
        } else {
            r.steady_wire_bytes += wire;
            r.steady_payload_bytes += s.payload_bytes as u64;
            r.steady_dirty_tiles += s.dirty_tiles as u64;
            r.steady_residual_tiles += s.residual_tiles as u64;
        }
        r.put_tiles += s.put_tiles as u64;
        r.define_tiles += s.define_tiles as u64;
        r.ref_tiles += s.ref_tiles as u64;
        r.evicts += s.evicts as u64;
        r.copy_rects += s.copy_rects as u64;
        r.copy_pixels += s.copy_pixels;
        r.tile_encodes += s.tile_encodes as u64;
        r.frames_with_motion += u32::from(s.motion.is_some());
        last_frame = Some(frame);
    }
    if mode.uses_fovea()
        && let Some(final_frame) = last_frame.as_ref()
    {
        // Drain any remaining settled lossless upgrades and assert final bit-exactness.
        for _ in 0..8 {
            if !enc.has_pending_refinement() {
                break;
            }
            let Some(rf) = enc.refine_settled(128)? else {
                // Force countdown steps if frames ended mid-motion.
                let _ = enc.encode(final_frame)?;
                continue;
            };
            let repairs = ship(&mut client, &rf, &mut timing.decode_apply)?;
            if !repairs.is_empty() {
                bail!("{} / {}: settle repair {repairs:?}", wl.name(), mode.name());
            }
        }
        if client.frame() != final_frame {
            bail!(
                "{} / {}: final settled frame is not bit-exact",
                wl.name(),
                mode.name()
            );
        }
    }
    let (entries, bytes) = client.cache_high_water();
    r.cache_peak_entries = entries as u64;
    r.cache_peak_bytes = bytes as u64;
    ensure!(entries <= cfg.cache.max_entries && bytes <= cfg.cache.max_bytes);
    r.steady_bytes_per_frame =
        round4(r.steady_wire_bytes as f64 / p.frames.saturating_sub(1).max(1) as f64);
    Ok((r, timing))
}

fn run_loss(cfg: &BenchConfig, wl: Workload, mode: EncoderMode) -> Result<LossResult> {
    let p = &cfg.params;
    let mut enc = VisualEncoder::new(encoder_config(mode, cfg.cache));
    let mut client = ClientFramebuffer::new(p.width, p.height, cfg.cache)?;
    let mut rng = SplitMix64::new(p.seed ^ 0x1055 ^ (wl as u64) << 32);
    let mut out = LossResult {
        workload: wl.name(),
        mode: mode.name(),
        loss_permille: cfg.loss_permille,
        frames: p.frames,
        ops_sent: 0,
        ops_dropped: 0,
        frames_with_loss: 0,
        repair_requests: 0,
        repair_rounds: 0,
        repair_tiles: 0,
        repair_wire_bytes: 0,
        keyframe_resend_equivalent_bytes: 0,
        bit_exact_frames_after_repair: 0,
    };
    let mut keyframe_bytes = 0u64;
    let mut sink = Duration::ZERO;
    for i in 0..p.frames {
        let frame = wl.render(p, i);
        let e = enc.encode(&frame)?;
        if i == 0 {
            keyframe_bytes = e.stats.wire_bytes as u64;
        }
        // Ops travel through the real codec; FRAME_END (seq + op count) is assumed to arrive.
        let bytes = encode_frame(e.seq, &e.ops)?;
        let (seq, ops) = decode_frame(&bytes)?;
        let delivered: Vec<(u32, &VisualOp)> = ops
            .iter()
            .enumerate()
            .filter(|_| rng.below(1000) >= cfg.loss_permille as u64)
            .map(|(k, op)| (k as u32, op))
            .collect();
        out.ops_sent += ops.len() as u64;
        let dropped = ops.len() - delivered.len();
        out.ops_dropped += dropped as u64;
        out.frames_with_loss += u32::from(dropped > 0);
        let mut repairs = client
            .apply_frame(seq, ops.len() as u32, &delivered)
            .repairs;
        let mut rounds = 0;
        while !repairs.is_empty() {
            rounds += 1;
            ensure!(
                rounds <= MAX_REPAIR_ROUNDS,
                "{}: repair did not converge at frame {i}",
                wl.name()
            );
            out.repair_requests += repairs.len() as u64;
            let fix = enc.repair(&repairs)?;
            out.repair_tiles += fix.stats.residual_tiles as u64;
            out.repair_wire_bytes += fix.stats.wire_bytes as u64;
            repairs = ship(&mut client, &fix, &mut sink)?;
        }
        out.repair_rounds += rounds as u64;
        if client.frame() != &frame {
            bail!("{} / loss: frame {i} not exact after repair", wl.name());
        }
        out.bit_exact_frames_after_repair += 1;
        ensure!(client.cache().len() <= cfg.cache.max_entries);
        ensure!(client.cache().bytes() <= cfg.cache.max_bytes);
    }
    out.keyframe_resend_equivalent_bytes = keyframe_bytes * out.frames_with_loss as u64;
    Ok(out)
}

/// Runs every configured workload through all three arms plus the loss experiment.
pub fn run(cfg: &BenchConfig) -> Result<BenchOutput> {
    ensure!(cfg.params.frames > 0, "need at least one frame");
    let motion = MotionConfig::default();
    let mut arms = Vec::new();
    let mut timings = Vec::new();
    let mut loss = Vec::new();
    let mut modes = EncoderMode::ALL.to_vec();
    if cfg.include_fovea {
        modes.push(EncoderMode::AetherFovea);
    }
    for &wl in &cfg.workloads {
        let mut baseline_steady = None;
        for &mode in &modes {
            let (mut r, t) = run_arm(cfg, wl, mode)
                .with_context(|| format!("{} / {}", wl.name(), mode.name()))?;
            let base = *baseline_steady.get_or_insert(r.steady_wire_bytes);
            r.steady_bytes_vs_baseline = if base == 0 {
                1.0
            } else {
                round4(r.steady_wire_bytes as f64 / base as f64)
            };
            arms.push(r);
            timings.push(t);
        }
        if cfg.loss_permille > 0 {
            loss.push(run_loss(cfg, wl, EncoderMode::TilesCachePlusMotion)?);
        }
    }
    let report = BenchReport {
        schema: "aether.bench.ablation.v1",
        config: ReportConfig {
            width: cfg.params.width,
            height: cfg.params.height,
            frames: cfg.params.frames,
            seed: cfg.params.seed,
            tile_size: aether_visual::TILE_SIZE,
            tile_codec: "webp_lossless",
            cache_max_entries: cfg.cache.max_entries,
            cache_max_bytes: cfg.cache.max_bytes,
            motion: MotionSummary {
                max_shift: motion.max_shift,
                region_radius: motion.region_radius,
                max_anchors: motion.max_anchors,
                min_votes: motion.min_votes,
                min_area: motion.min_area,
            },
            loss_permille: cfg.loss_permille,
        },
        workloads: cfg
            .workloads
            .iter()
            .map(|w| WorkloadInfo {
                name: w.name(),
                description: w.description(),
            })
            .collect(),
        arms,
        loss,
    };
    Ok(BenchOutput { report, timings })
}
