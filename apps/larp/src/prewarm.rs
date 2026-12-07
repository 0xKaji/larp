//! Headless pre-launch D3D12 pipeline prewarming (`larp prewarm`).

use std::path::{Path, PathBuf};
use std::time::Duration;

use anyhow::Result;
use larp_hle::modules::d3d12x::PrewarmReport;

pub fn run(cfg: larp_core::Config, jobs: Option<usize>, timeout_secs: u64) -> Result<()> {
    let settings = title_settings_path(&cfg);
    let pipelines = crate::run::pipelines_dir(&cfg, settings.as_deref())?;
    let catalog_path = pipelines.join("created-pipelines.bin");
    larp_hle::modules::d3d12x::use_shader_cache(cfg.cache_subdir("shaders")?, pipelines);
    larp_hle::modules::d3d12x::shader_replace::open().map_err(anyhow::Error::msg)?;
    // Explicitly initialize the headless device so render-only initialization errors surface early.
    larp_hle::modules::d3d12x::init_headless().map_err(anyhow::Error::msg)?;

    let report = larp_hle::modules::d3d12x::prewarm_catalog(jobs, Duration::from_secs(timeout_secs))
        .map_err(anyhow::Error::msg)?;
    println!("{}", summary_message(&report, &catalog_path));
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

/// Returns `data\<title id>\settings.ini` when `LARP_GAME_DIR` contains a readable
/// `MicrosoftGame.config`, matching `run::run`.
fn title_settings_path(cfg: &larp_core::Config) -> Option<PathBuf> {
    let game_dir = cfg.game_dir.as_deref()?;
    let manifest = std::fs::read_to_string(game_dir.join("MicrosoftGame.config")).ok()?;
    let title = larp_hle::runtime::Title::from_manifest(&manifest);
    Some(cfg.data_dir.join(format!("{:08X}", title.id)).join("settings.ini"))
}

#[cfg(test)]
fn resolve_pipelines_dir(cfg: &larp_core::Config, env: Option<&std::ffi::OsStr>) -> Result<PathBuf> {
    let settings = title_settings_path(cfg);
    crate::run::pipelines_dir_with_env(cfg, settings.as_deref(), env)
}

fn summary_message(report: &PrewarmReport, catalog_path: &Path) -> String {
    if !report.timed_out && report.listed == 0 && report.without_shader == 0 {
        return format!(
            "pipelines      0 listed: {} does not exist yet.\n\
             Run the game once (`larp run <game_exe> --execute`) to capture its pipeline catalog, \
             then run `larp prewarm` to pre-compile listed pipelines offline before launching.",
            catalog_path.display()
        );
    }
    if report.without_shader > 0 && report.listed == 0 {
        let shaders_path = catalog_path
            .parent()
            .map(|dir| dir.join("created-shaders.bin"))
            .unwrap_or_else(|| PathBuf::from("created-shaders.bin"));
        return format!(
            "pipelines      0 listed: catalog {} exists ({} entry/entries), but shader cache entries in {} are missing.\n\
             Run the game once (`larp run <game_exe> --execute`) to repopulate the shader cache before running `larp prewarm`.",
            catalog_path.display(),
            report.without_shader,
            shaders_path.display(),
        );
    }
    let missing_shaders = if report.without_shader > 0 {
        format!(" ({} missing shader cache entries)", report.without_shader)
    } else {
        String::new()
    };
    format!(
        "pipelines      {} listed: {} compiled, {} cached, {} skipped in {:.2}s{missing_shaders}",
        report.listed,
        report.compiled,
        report.cached,
        report.skipped,
        report.elapsed_ms as f64 / 1000.0,
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn summary_distinguishes_missing_catalog_from_missing_shader_cache_and_timeout() {
        let catalog = Path::new(r"C:\cache\pipelines\created-pipelines.bin");

        let missing_catalog = summary_message(&PrewarmReport::default(), catalog);
        assert!(missing_catalog.contains("created-pipelines.bin does not exist yet"));

        let missing_shaders = summary_message(
            &PrewarmReport {
                listed: 0,
                without_shader: 12,
                ..PrewarmReport::default()
            },
            catalog,
        );
        assert!(!missing_shaders.contains("does not exist yet"));
        assert!(missing_shaders.contains("12"));
        assert!(missing_shaders.contains("created-shaders.bin"));
        assert!(missing_shaders.contains("missing"));

        let timed_out_empty = summary_message(
            &PrewarmReport {
                timed_out: true,
                ..PrewarmReport::default()
            },
            catalog,
        );
        assert!(!timed_out_empty.contains("does not exist yet"));
        assert!(timed_out_empty.contains("0 listed"));

        let partial = summary_message(
            &PrewarmReport {
                listed: 10,
                compiled: 4,
                cached: 5,
                skipped: 1,
                without_shader: 2,
                elapsed_ms: 1500,
                ..PrewarmReport::default()
            },
            catalog,
        );
        assert!(partial.contains("10 listed: 4 compiled, 5 cached, 1 skipped in 1.50s"));
        assert!(partial.contains("2 missing shader cache entries"));
    }

    struct ScratchDir(PathBuf);

    impl ScratchDir {
        fn new(name: &str) -> Self {
            static NEXT: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
            let id = NEXT.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
            let dir = std::env::temp_dir().join(format!("larp-prewarm-{name}-{}-{id}", std::process::id()));
            let _ = std::fs::remove_dir_all(&dir);
            std::fs::create_dir_all(&dir).unwrap();
            Self(dir)
        }
    }

    impl Drop for ScratchDir {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }

    #[test]
    fn pipelines_dir_honors_env_then_title_settings_then_default_cache_and_formats_hint() {
        use std::ffi::OsStr;

        let root = ScratchDir::new("pipelines-dir");
        let game_dir = root.0.join("game");
        let cache_dir = root.0.join("cache");
        let data_dir = root.0.join("data");
        let env_pipelines = root.0.join("env-pso");
        let settings_pipelines = root.0.join("settings-pso");
        std::fs::create_dir_all(&game_dir).unwrap();
        std::fs::write(
            game_dir.join("MicrosoftGame.config"),
            "<Game><TitleId>1234ABCD</TitleId></Game>",
        )
        .unwrap();
        let title_data = data_dir.join("1234ABCD");
        std::fs::create_dir_all(&title_data).unwrap();
        std::fs::write(
            title_data.join("settings.ini"),
            format!("[layer]\npipeline_cache_dir = {}\n", settings_pipelines.display()),
        )
        .unwrap();

        let cfg = larp_core::Config {
            game_dir: Some(game_dir.clone()),
            cache_dir: cache_dir.clone(),
            data_dir,
        };

        // 1. LARP_PIPELINE_CACHE_DIR overrides both settings.ini and <cache>/pipelines.
        let from_env = resolve_pipelines_dir(&cfg, Some(env_pipelines.as_os_str())).unwrap();
        assert_eq!(from_env, std::path::absolute(&env_pipelines).unwrap());
        assert!(from_env.is_dir());
        let env_catalog = from_env.join("created-pipelines.bin");
        let env_hint = summary_message(&PrewarmReport::default(), &env_catalog);
        assert!(env_hint.contains(&format!("{} does not exist yet", env_catalog.display())));

        // 2. Without LARP_PIPELINE_CACHE_DIR (or when empty), settings.ini's pipeline_cache_dir is used.
        let from_settings = resolve_pipelines_dir(&cfg, Some(OsStr::new(""))).unwrap();
        assert_eq!(from_settings, std::path::absolute(&settings_pipelines).unwrap());
        assert!(from_settings.is_dir());
        let settings_catalog = from_settings.join("created-pipelines.bin");
        let settings_hint = summary_message(&PrewarmReport::default(), &settings_catalog);
        assert!(settings_hint.contains(&format!("{} does not exist yet", settings_catalog.display())));

        // 3. Without a manifest/game_dir or override, it falls back to <cache>/pipelines.
        let no_game = larp_core::Config { game_dir: None, ..cfg.clone() };
        let fallback = resolve_pipelines_dir(&no_game, None).unwrap();
        assert_eq!(fallback, cache_dir.join("pipelines"));
        assert!(fallback.is_dir());

        std::fs::remove_file(game_dir.join("MicrosoftGame.config")).unwrap();
        let missing_manifest = resolve_pipelines_dir(&cfg, None).unwrap();
        assert_eq!(missing_manifest, cache_dir.join("pipelines"));
    }
}
