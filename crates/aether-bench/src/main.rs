use std::path::PathBuf;

use aether_bench::{BenchConfig, Workload, WorkloadParams, report, report_json, run};
use aether_visual::CacheLimits;
use anyhow::{Context, Result, bail};
use clap::Parser;

/// Deterministic visual cache / motion ablation benchmark.
#[derive(Debug, Parser)]
#[command(name = "aether-bench", version)]
struct Args {
    #[arg(long, default_value_t = 1920)]
    width: u32,
    #[arg(long, default_value_t = 1080)]
    height: u32,
    #[arg(long, default_value_t = 60)]
    frames: u32,
    #[arg(long, default_value_t = 0xAE7E_0001)]
    seed: u64,
    /// Viewer cache capacity in entries.
    #[arg(long, default_value_t = 2048)]
    cache_entries: usize,
    /// Viewer cache capacity in MiB of decoded RGBA.
    #[arg(long, default_value_t = 32)]
    cache_mib: usize,
    /// Per-op drop probability (permille) for the selective-repair experiment; 0 disables.
    #[arg(long, default_value_t = 50)]
    loss_permille: u32,
    /// Restrict to these workloads (repeatable).
    #[arg(long = "workload")]
    workloads: Vec<String>,
    /// Write the deterministic JSON report here.
    #[arg(long)]
    json_out: Option<PathBuf>,
    /// Write the Markdown report here.
    #[arg(long)]
    md_out: Option<PathBuf>,
    /// Include wall-clock timings in the Markdown report (never in JSON).
    #[arg(long)]
    timing: bool,
    /// Also benchmark the Aether-Fovea hybrid JPEG + settled lossless WebP arm and `rich_media_motion`.
    #[arg(long)]
    fovea: bool,
}

fn main() -> Result<()> {
    let args = Args::parse();
    let workloads = if args.workloads.is_empty() {
        if args.fovea {
            Workload::ALL_WITH_FOVEA.to_vec()
        } else {
            Workload::ALL.to_vec()
        }
    } else {
        args.workloads
            .iter()
            .map(|n| Workload::from_name(n).with_context(|| format!("unknown workload {n}")))
            .collect::<Result<Vec<_>>>()?
    };
    if args.loss_permille > 1000 {
        bail!("--loss-permille must be <= 1000");
    }
    let cfg = BenchConfig {
        params: WorkloadParams {
            width: args.width,
            height: args.height,
            frames: args.frames,
            seed: args.seed,
        },
        cache: CacheLimits {
            max_entries: args.cache_entries,
            max_bytes: args.cache_mib * 1024 * 1024,
        },
        workloads,
        loss_permille: args.loss_permille,
        include_fovea: args.fovea,
    };
    let out = run(&cfg)?;
    let json = report_json(&out.report)?;

    let mut command = format!(
        "cargo run -p aether-bench --release -- --width {} --height {} --frames {} --seed {:#x} --cache-entries {} --cache-mib {} --loss-permille {}",
        args.width,
        args.height,
        args.frames,
        args.seed,
        args.cache_entries,
        args.cache_mib,
        args.loss_permille
    );
    for w in &args.workloads {
        command.push_str(&format!(" --workload {w}"));
    }
    if let Some(p) = &args.json_out {
        command.push_str(&format!(" --json-out {}", p.display()));
    }
    if let Some(p) = &args.md_out {
        command.push_str(&format!(" --md-out {}", p.display()));
    }
    if args.timing {
        command.push_str(" --timing");
    }
    if args.fovea {
        command.push_str(" --fovea");
    }
    let md = report::to_markdown(
        &out.report,
        &command,
        args.timing.then_some(&out.timings[..]),
    );

    if let Some(p) = &args.json_out {
        std::fs::write(p, &json).with_context(|| format!("writing {}", p.display()))?;
    }
    if let Some(p) = &args.md_out {
        std::fs::write(p, &md).with_context(|| format!("writing {}", p.display()))?;
    }
    if args.json_out.is_none() && args.md_out.is_none() {
        print!("{json}");
    } else {
        print!("{md}");
    }
    Ok(())
}
