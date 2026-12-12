use aether_bench::{BenchConfig, Workload, WorkloadParams, report, report_json, run};
use aether_visual::CacheLimits;

fn small() -> BenchConfig {
    BenchConfig {
        params: WorkloadParams {
            width: 384,
            height: 256,
            frames: 16,
            seed: 0x5EED,
        },
        cache: CacheLimits::default(),
        workloads: Workload::ALL.to_vec(),
        loss_permille: 100,
        include_fovea: false,
    }
}

#[test]
fn all_arms_bit_exact_in_sync_and_motion_where_expected() {
    let out = run(&small()).unwrap();
    let r = &out.report;
    assert_eq!(r.arms.len(), 4 * 3);
    for a in &r.arms {
        assert_eq!(a.bit_exact_frames, a.frames, "{} / {}", a.workload, a.mode);
        assert!(a.mirror_in_sync, "{} / {}", a.workload, a.mode);
    }
    assert_eq!(r.loss.len(), 4);
    for l in &r.loss {
        assert_eq!(l.bit_exact_frames_after_repair, l.frames, "{}", l.workload);
        assert!(
            l.ops_dropped > 0,
            "{}: loss experiment dropped nothing",
            l.workload
        );
    }

    // Motion reuse must kick in where content moves, and never on the idle desktop.
    let get = |wl: &str, mode: &str| {
        out.report
            .arms
            .iter()
            .find(|a| a.workload == wl && a.mode == mode)
            .unwrap()
            .clone()
    };
    for wl in ["code_editor_scroll", "window_drag"] {
        let m = get(wl, "tiles_cache_plus_motion");
        let b = get(wl, "baseline_dirty_tiles");
        assert!(m.frames_with_motion > 0, "{wl}: no motion detected");
        assert!(
            m.steady_wire_bytes < b.steady_wire_bytes,
            "{wl}: motion did not help"
        );
    }
    let idle = get("idle_desktop", "tiles_cache_plus_motion");
    assert_eq!(idle.frames_with_motion, 0);
}

#[test]
fn report_is_byte_identical_across_runs() {
    let cfg = BenchConfig {
        loss_permille: 200,
        workloads: vec![Workload::WindowDrag],
        ..small()
    };
    let a = run(&cfg).unwrap();
    let b = run(&cfg).unwrap();
    assert_eq!(
        report_json(&a.report).unwrap(),
        report_json(&b.report).unwrap()
    );
    assert_eq!(
        report::to_markdown(&a.report, "cmd", None),
        report::to_markdown(&b.report, "cmd", None)
    );
}

#[test]
fn fovea_arm_benchmarks_rich_media_and_settles_exact() {
    let cfg = BenchConfig {
        params: WorkloadParams {
            width: 384,
            height: 256,
            frames: 12,
            seed: 0xF0FE,
        },
        workloads: vec![Workload::RichMediaMotion],
        include_fovea: true,
        loss_permille: 0,
        ..small()
    };
    let out = run(&cfg).unwrap();
    assert_eq!(out.report.arms.len(), 4);
    let base = out
        .report
        .arms
        .iter()
        .find(|a| a.mode == "baseline_dirty_tiles")
        .unwrap();
    let fovea = out
        .report
        .arms
        .iter()
        .find(|a| a.mode == "aether_fovea")
        .unwrap();
    assert!(fovea.steady_wire_bytes < base.steady_wire_bytes);
    assert!(fovea.frames_with_motion > 0);
    assert!(fovea.mirror_in_sync);
}
