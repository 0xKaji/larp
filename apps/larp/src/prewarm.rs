//! Headless pre-launch D3D12 pipeline prewarming (`larp prewarm`).

use std::time::Duration;

use anyhow::Result;

pub fn run(cfg: larp_core::Config, jobs: Option<usize>, timeout_secs: u64) -> Result<()> {
    let pipelines = cfg.cache_subdir("pipelines")?;
    larp_hle::modules::d3d12x::use_shader_cache(cfg.cache_subdir("shaders")?, pipelines);
    larp_hle::modules::d3d12x::shader_replace::open().map_err(anyhow::Error::msg)?;
    // Explicitly initialize the headless device so render-only initialization errors surface early.
    larp_hle::modules::d3d12x::init_headless().map_err(anyhow::Error::msg)?;

    let report = larp_hle::modules::d3d12x::prewarm_catalog(jobs, Duration::from_secs(timeout_secs))
        .map_err(anyhow::Error::msg)?;
    if report.listed == 0 {
        println!(
            "pipelines      0 listed: {} does not exist yet.\n\
             Run the game once (`larp run <game_exe> --execute`) to capture its pipeline catalog, \
             then run `larp prewarm` to pre-compile listed pipelines offline before launching.",
            cfg.cache_dir.join("pipelines").join("created-pipelines.bin").display()
        );
    } else {
        println!(
            "pipelines      {} listed: {} compiled, {} cached, {} skipped in {:.2}s",
            report.listed,
            report.compiled,
            report.cached,
            report.skipped,
            report.elapsed_ms as f64 / 1000.0
        );
    }
    if report.timed_out {
        anyhow::bail!(
            "prewarm timed out after {}s ({} compiled, {} cached, {} skipped, {} blobs unwritten)",
            timeout_secs,
            report.compiled,
            report.cached,
            report.skipped,
            report.blobs_not_written,
        );
    }
    if report.blobs_not_written > 0 {
        anyhow::bail!(
            "blob writer timed out with {} queued blob(s) left unwritten to disk",
            report.blobs_not_written,
        );
    }
    Ok(())
}
