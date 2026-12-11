//! Aether Lab: deterministic visual workloads and the Sprint 0 ablation harness comparing
//! `baseline_dirty_tiles`, `tiles_plus_cache` and `tiles_cache_plus_motion`.

pub mod report;
pub mod runner;
pub mod workloads;

pub use runner::{ArmResult, BenchConfig, BenchOutput, BenchReport, LossResult, run};
pub use workloads::{Workload, WorkloadParams};

/// Serializes a report as pretty JSON with a trailing newline (byte-stable).
pub fn report_json(report: &BenchReport) -> anyhow::Result<String> {
    let mut s = serde_json::to_string_pretty(report)?;
    s.push('\n');
    Ok(s)
}
