//! The new look's rows for what the layer reads at its start from
//! elsewhere than the settings file: the start options kept in the menu's
//! own file (read by `larp run` before the title starts, the environment
//! and the command line going first), the mouse and camera lines of
//! `controls.ini` (read by `crate::modules::gameinput`), and NVIDIA's
//! shader heap (read at the start, set by `larp nv-profile` as
//! Administrator).

use std::path::PathBuf;
use std::sync::Mutex;

use super::State;
use super::menu;

/// Where a start option is kept.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(super) enum Store {
    /// The menu's own file, by its key.
    Menu,
    /// `controls.ini`, by its key.
    Controls,
}

/// A row the layer takes at its next start.
pub(super) struct Start {
    pub(super) key: &'static str,
    pub(super) store: Store,
    /// Its values as kept and the message key of each one's name (or the
    /// name itself when it has no key); the first is the default.
    pub(super) values: &'static [(&'static str, &'static str)],
    /// The variable or option of the command line that goes first.
    pub(super) first: Option<&'static str>,
}

const OFF_ON: &[(&str, &str)] = &[("0", "menu.choice.off"), ("1", "menu.choice.on")];
const ON_OFF: &[(&str, &str)] = &[("1", "menu.choice.on"), ("0", "menu.choice.off")];

/// Every start option, by its key in `LAYOUT` (`+key`).
pub(super) const STARTS: &[Start] = &[
    Start {
        key: "vehicle_auto_center",
        store: Store::Controls,
        values: &[("1", "menu.choice.on"), ("auto", "menu.choice.auto"), ("0", "menu.choice.off")],
        first: Some("LARP_VEHICLE_AUTO_CENTER"),
    },
    Start {
        key: "sensitivity",
        store: Store::Controls,
        values: &[("1", "1"), ("0.25", "0.25"), ("0.5", "0.5"), ("0.75", "0.75"), ("1.25", "1.25"), ("1.5", "1.5"), ("2", "2"), ("3", "3")],
        first: Some("LARP_MOUSE_SENS"),
    },
    Start { key: "invert_y", store: Store::Controls, values: OFF_ON, first: Some("LARP_MOUSE_INVERT_Y") },
    Start { key: "wheel_invert", store: Store::Controls, values: OFF_ON, first: Some("LARP_WHEEL_SCROLL_INVERT") },
    Start {
        key: "controls",
        store: Store::Menu,
        values: &[("auto", "menu.choice.auto"), ("mnk", "look.controls.mnk"), ("pad", "look.controls.pad")],
        first: Some("LARP_CONTROLS"),
    },
    Start {
        key: "prompts",
        store: Store::Menu,
        values: &[("auto", "menu.choice.auto"), ("xbox", "Xbox"), ("playstation", "PlayStation"), ("keys", "look.prompts.keys")],
        first: Some("LARP_PROMPTS"),
    },
    Start {
        key: "ds_triggers",
        store: Store::Menu,
        values: &[("auto", "menu.choice.auto"), ("1", "menu.choice.on"), ("0", "menu.choice.off")],
        first: Some("LARP_DS_TRIGGERS"),
    },
    Start { key: "mfg_unlocker", store: Store::Menu, values: OFF_ON, first: Some("LARP_MFG_UNLOCKER") },
    Start {
        key: "fg_backend",
        store: Store::Menu,
        values: &[("ngx", "look.fg_backend.larp"), ("streamline", "Streamline")],
        first: Some("LARP_FG_BACKEND"),
    },
    Start {
        key: "perf_overlay",
        store: Store::Menu,
        values: &[("0", "menu.choice.off"), ("mini", "look.perf.small"), ("1", "look.perf.medium")],
        first: Some("LARP_PERF_OVERLAY"),
    },
    Start { key: "advisor", store: Store::Menu, values: ON_OFF, first: Some("LARP_NO_ADVISOR") },
    Start {
        key: "panel_shown",
        store: Store::Menu,
        values: &[("0", "menu.choice.off"), ("mini", "look.perf.small"), ("1", "look.perf.medium")],
        first: None,
    },
    Start {
        key: "panel_scale",
        store: Store::Menu,
        values: &[("50", "50%"), ("60", "60%"), ("70", "70%"), ("80", "80%"), ("90", "90%"), ("100", "100%"), ("110", "110%"), ("120", "120%"), ("130", "130%"), ("140", "140%"), ("150", "150%")],
        first: Some("LARP_PANEL_SCALE"),
    },
    Start {
        key: "panel_corner",
        store: Store::Menu,
        values: &[
            ("top-left", "look.corner.top_left"),
            ("top-right", "look.corner.top_right"),
            ("bottom-left", "look.corner.bottom_left"),
            ("bottom-right", "look.corner.bottom_right"),
        ],
        first: Some("LARP_PANEL_CORNER"),
    },
    Start {
        key: "panel_opacity",
        store: Store::Menu,
        values: &[("50", "50%"), ("0", "0%"), ("25", "25%"), ("75", "75%"), ("100", "100%")],
        first: Some("LARP_PANEL_OPACITY"),
    },
    Start {
        key: "panel_color",
        store: Store::Menu,
        values: &[("black", "look.color.black"), ("plum", "look.color.plum"), ("graphite", "look.color.graphite"), ("navy", "look.color.navy"), ("petrol", "look.color.petrol"), ("forest", "look.color.forest"), ("wine", "look.color.wine"), ("violet", "look.color.violet"), ("brown", "look.color.brown"), ("midnight", "look.color.midnight")],
        first: Some("LARP_PANEL_COLOR"),
    },
    Start { key: "panel_small_detail", store: Store::Menu, values: ON_OFF, first: Some("LARP_PANEL_SMALL_DETAIL") },
    Start {
        key: "display_mode",
        store: Store::Menu,
        values: &[("windowed", "look.display.windowed"), ("borderless", "look.display.borderless")],
        first: Some("LARP_DISPLAY_MODE"),
    },
    Start { key: "stretch", store: Store::Menu, values: OFF_ON, first: Some("LARP_STRETCH") },
    Start {
        key: "stream_budget",
        store: Store::Menu,
        values: &[("", "menu.value.default"), ("2000", "2000 MB"), ("3000", "3000 MB"), ("4000", "4000 MB"), ("5000", "5000 MB"), ("6000", "6000 MB")],
        first: Some("--stream-budget"),
    },
    Start {
        key: "card_budget",
        store: Store::Menu,
        values: &[("", "menu.value.default"), ("4096", "4096 MB"), ("6144", "6144 MB"), ("8192", "8192 MB"), ("10240", "10240 MB"), ("12288", "12288 MB")],
        first: Some("--card-budget"),
    },
    Start {
        key: "graphics_preset",
        store: Store::Menu,
        values: GRAPHICS_PRESET_CHOICES,
        first: None,
    },
];

pub(super) fn start(key: &str) -> Option<usize> {
    STARTS.iter().position(|s| s.key == key)
}

/// A value's name as shown.
pub(super) fn name(text: &'static str) -> &'static str {
    larp_core::i18n::lookup(text).unwrap_or(text)
}

/// The `controls.ini` the layer reads: the first of its places that is
/// there (as `crate::modules::gameinput` looks), else one beside larp.exe.
fn controls_path() -> PathBuf {
    let mut places = Vec::new();
    if let Ok(p) = std::env::var("LARP_CONTROLS_INI")
        && !p.trim().is_empty()
    {
        places.push(PathBuf::from(p.trim()));
    }
    let exe = std::env::current_exe().ok();
    if let Some(root) = exe.as_deref().and_then(|e| e.parent()).and_then(|p| p.parent()) {
        places.push(root.join("controls.ini"));
        places.push(root.join("data").join("7952987A").join("controls.ini"));
    }
    let beside = exe.as_deref().and_then(|e| e.parent()).map(|b| b.join("controls.ini"));
    places.extend(beside.clone());
    if let Ok(cwd) = std::env::current_dir() {
        places.push(cwd.join("controls.ini"));
    }
    places.into_iter().find(|p| p.is_file()).or(beside).unwrap_or_else(|| PathBuf::from("controls.ini"))
}

fn controls_value(key: &str) -> Option<String> {
    let text = std::fs::read_to_string(controls_path()).ok()?;
    text.lines().find_map(|l| {
        let t = l.split([';', '#']).next()?.trim();
        let (k, v) = t.split_once('=')?;
        k.trim().eq_ignore_ascii_case(key).then(|| v.trim().to_owned())
    })
}

/// `key = to` in `controls.ini`, its other lines kept.
fn set_controls_value(key: &str, to: &str) -> std::io::Result<()> {
    set_controls_value_at(&controls_path(), key, to)
}

/// `key = to` in the `controls.ini` at `path`, decoded as the game reads it
/// (UTF-16 or a code page too). A file that is there but cannot be read is
/// left as it is: written from nothing, it would lose every other line.
fn set_controls_value_at(path: &std::path::Path, key: &str, to: &str) -> std::io::Result<()> {
    let text = match std::fs::read(path) {
        Ok(bytes) => crate::modules::gameinput::mouse::decode_controls(&bytes),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => String::new(),
        Err(e) => {
            tracing::warn!(path = %path.display(), %e, "controls.ini not read, so not written");
            return Err(e);
        }
    };
    let mut found = false;
    let mut out: Vec<String> = text
        .lines()
        .map(|l| {
            let k = l.split([';', '#']).next().unwrap_or("").split_once('=').map(|(k, _)| k.trim().to_owned());
            if k.is_some_and(|k| k.eq_ignore_ascii_case(key)) {
                found = true;
                format!("{key} = {to}")
            } else {
                l.to_owned()
            }
        })
        .collect();
    if !found {
        out.push(format!("{key} = {to}"));
    }
    std::fs::write(path, out.join("\r\n") + "\r\n")
}

/// The index of a start option's value as kept (0, the default, when not kept).
pub(super) fn current(s: &State, i: usize) -> usize {
    if STARTS[i].key == "graphics_preset" {
        return graphics_preset_current(s);
    }
    let o = &STARTS[i];
    if o.key == "panel_shown" {
        // (What shows now: F9 changes it too.)
        return larp_gpu::overlay::perf::size() as usize;
    }
    let kept = match o.store {
        Store::Menu => menu::value(s, o.key),
        Store::Controls => controls_value(o.key),
    };
    kept.and_then(|k| o.values.iter().position(|(v, _)| *v == k)).unwrap_or_else(|| default_of(o))
}

/// The value an option has when the file has none: the first, but for the panels' size, whose
/// default (100 %) is in the middle so that smaller sizes come before it.
fn default_of(o: &Start) -> usize {
    if o.key == "panel_scale" { o.values.iter().position(|(v, _)| *v == "100").unwrap_or(0) } else { 0 }
}

/// Whether what goes first (the environment, the command line) fixes the option.
pub(super) fn fixed(i: usize) -> bool {
    match STARTS[i].first {
        Some(first) if first.starts_with("--") => std::env::args().any(|a| a == first || a.starts_with(&format!("{first}="))),
        Some(var) => std::env::var_os(var).is_some_and(|v| !v.is_empty()) && !SET_BY_MENU.lock().unwrap_or_else(|e| e.into_inner()).contains(&var),
        None => false,
    }
}

/// The variables `larp run` set from the menu's file (not fixed by the user).
static SET_BY_MENU: Mutex<Vec<&'static str>> = Mutex::new(Vec::new());

/// Notes that `var` was set from the menu's file at the start.
pub fn set_by_menu(var: &'static str) {
    SET_BY_MENU.lock().unwrap_or_else(|e| e.into_inner()).push(var);
}

/// A start option set to its value `to` and kept.
pub(super) fn set(s: &mut State, i: usize, to: usize) {
    let o = &STARTS[i];
    if o.key == "graphics_preset" {
        apply_graphics_preset_index(s, to);
        return;
    }
    let value = o.values[to].0;
    if o.key == "panel_shown" {
        // At once and not kept: the panel at the start is `perf_overlay`'s.
        larp_gpu::overlay::perf::set_size(larp_gpu::overlay::perf::Size::of(to as u32));
        println!("settings       menu: panel_shown -> {}", name(o.values[to].1));
        return;
    }
    match o.store {
        Store::Menu => menu::set_value(s, o.key, (to != default_of(o) && !value.is_empty()).then_some(value)),
        Store::Controls => {
            if let Err(e) = set_controls_value(o.key, value) {
                println!("settings       menu: controls.ini not written ({e})");
            }
        }
    }
    if o.key.starts_with("panel_") {
        // At once: the panels read it at their next painting.
        larp_gpu::overlay::panels::set(o.key, value);
        println!("settings       menu: {} -> {}", o.key, name(o.values[to].1));
        return;
    }
    if o.key == "display_mode" {
        // Also at once, as Alt+Enter does.
        let now = larp_gpu::set_borderless(value == "borderless");
        println!("settings       menu: display_mode -> {}{}", name(o.values[to].1), if now { "" } else { " at the next start" });
        return;
    }
    println!("settings       menu: {} at the next start -> {}", o.key, name(o.values[to].1));
}

const GRAPHICS_PRESET_CHOICES: &[(&str, &str)] = &[
    ("restore", "look.preset.default_restore"),
    ("cpu_boost", "look.preset.cpu_boost"),
    ("performance", "look.preset.performance_safe"),
    ("low", "menu.choice.low"),
    ("medium", "menu.choice.medium"),
    ("high", "menu.choice.high"),
    ("ultra", "menu.choice.ultra"),
];

const PERFORMANCE_SETTINGS: &[(&str, &str)] = &[
    ("upscaler_mode", "ultra performance"),
    ("texture_detail", "2 levels down"),
];

/// CPU-bottleneck relief preset: reduces CPU draw calls, LOD/geometry,
/// simulation, and BVH/RT shadow submission work while preserving
/// resolution, upscaling, texture detail, and core lighting.
const CPU_BOOST_SETTINGS: &[(&str, &str)] = &[
    ("lod_scale", "0.5"),
    ("small_cull_threshold", "2"),
    ("grass_lod", "0.5"),
    ("vehicle_hd_count", "2"),
    ("vehicle_lod_bias", "-0.5"),
    ("tree_quality", "low"),
    ("tree_tessellation_enabled", "off"),
    ("tessellation", "low"),
    ("imposter_quality", "low"),
    ("damage_models_enabled", "off"),
    ("hair_simulation_quality", "low"),
    ("water_simulation_quality", "low"),
    ("water_surface_wave_sim_quality", "low"),
    ("particle_quality", "low"),
    ("bvh_quality", "low"),
    ("rt_directional_shadows", "low"),
    ("rt_local_shadows", "low"),
    ("rt_lod_light_shadows", "off"),
    ("rt_dynamic_shadows", "off"),
    ("directional_shadow_quality", "medium"),
    ("local_shadow_quality", "low"),
    ("shadow_grass_shadows", "low"),
    ("shadow_long_shadows", "off"),
    ("shadow_particle_shadows", "off"),
];

const LOW_SETTINGS: &[(&str, &str)] = &[
    ("upscaler_mode", "performance"),
    ("texture_detail", "1 level down"),
    ("lod_scale", "0.5"),
    ("small_cull_threshold", "2"),
    ("grass_lod", "0.25"),
    ("vehicle_hd_count", "1"),
    ("vehicle_lod_bias", "-1"),
    ("tree_quality", "low"),
    ("tree_tessellation_enabled", "off"),
    ("tessellation", "low"),
    ("imposter_quality", "low"),
    ("damage_models_enabled", "off"),
    ("hair_simulation_quality", "low"),
    ("hair_gpu_memory_budget", "low"),
    ("fur_display_quality", "low"),
    ("particle_quality", "low"),
    ("decal_quality", "low"),
    ("deepsurface_quality", "low"),
    ("global_illumination_quality", "low"),
    ("lighting_quality", "low"),
    ("reflection_quality", "low"),
    ("mirror_quality", "low"),
    ("ssro_sample_count", "1"),
    ("subsurface_scatter_quality", "low"),
    ("alpha_transmission", "low"),
    ("pom_quality", "low"),
    ("timecycle_quality", "low"),
    ("bvh_quality", "low"),
    ("rt_directional_shadows", "low"),
    ("rt_local_shadows", "low"),
    ("rt_lod_light_shadows", "off"),
    ("rt_dynamic_shadows", "off"),
    ("directional_shadow_quality", "low"),
    ("local_shadow_quality", "low"),
    ("shadow_soft_shadows", "low"),
    ("shadow_grass_shadows", "low"),
    ("shadow_alpha_shadow_quality", "low"),
    ("shadow_alpha_tinted_shadows", "off"),
    ("shadow_long_shadows", "off"),
    ("shadow_particle_shadows", "off"),
    ("directional_screen_space_shadow_quality", "0"),
    ("world_height_shadow_quality", "0"),
    ("water_quality", "low"),
    ("water_lighting_quality", "low"),
    ("water_reflection_res_x", "256"),
    ("water_reflection_res_y", "128"),
    ("water_reflection_ssr", "off"),
    ("water_simulation_quality", "low"),
    ("water_surface_wave_sim_quality", "low"),
    ("water_tessellation_quality", "low"),
    ("volumetrics_quality", "low"),
    ("volumetrics_lighting_quality", "low"),
    ("volumetrics_raymarch_resolution_unclamped", "off"),
    ("texture_streaming_quality", "low"),
    ("max_tex_upgrades_per_frame", "2"),
    ("decoration_resolution_shift", "2"),
    ("ped_max_texture_quality", "low"),
    ("ped_prop_max_texture_quality", "low"),
    ("vehicle_max_texture_quality", "low"),
    ("weapon_max_texture_quality", "low"),
];

const MEDIUM_SETTINGS: &[(&str, &str)] = &[
    ("upscaler_mode", "balanced"),
    ("texture_detail", "full"),
    ("lod_scale", "1"),
    ("small_cull_threshold", "1"),
    ("grass_lod", "0.75"),
    ("vehicle_hd_count", "2"),
    ("vehicle_lod_bias", "0"),
    ("tree_quality", "medium"),
    ("tree_tessellation_enabled", "off"),
    ("tessellation", "medium"),
    ("imposter_quality", "medium"),
    ("damage_models_enabled", "on"),
    ("hair_simulation_quality", "medium"),
    ("hair_gpu_memory_budget", "medium"),
    ("fur_display_quality", "medium"),
    ("particle_quality", "medium"),
    ("decal_quality", "medium"),
    ("deepsurface_quality", "medium"),
    ("global_illumination_quality", "medium"),
    ("lighting_quality", "medium"),
    ("reflection_quality", "medium"),
    ("mirror_quality", "medium"),
    ("ssro_sample_count", "2"),
    ("subsurface_scatter_quality", "medium"),
    ("alpha_transmission", "medium"),
    ("pom_quality", "medium"),
    ("timecycle_quality", "medium"),
    ("bvh_quality", "medium"),
    ("rt_directional_shadows", "medium"),
    ("rt_local_shadows", "medium"),
    ("rt_lod_light_shadows", "off"),
    ("rt_dynamic_shadows", "on"),
    ("directional_shadow_quality", "medium"),
    ("local_shadow_quality", "medium"),
    ("shadow_soft_shadows", "medium"),
    ("shadow_grass_shadows", "medium"),
    ("shadow_alpha_shadow_quality", "medium"),
    ("shadow_alpha_tinted_shadows", "off"),
    ("shadow_long_shadows", "on"),
    ("shadow_particle_shadows", "off"),
    ("directional_screen_space_shadow_quality", "1"),
    ("world_height_shadow_quality", "1"),
    ("water_quality", "medium"),
    ("water_lighting_quality", "medium"),
    ("water_reflection_res_x", "512"),
    ("water_reflection_res_y", "256"),
    ("water_reflection_ssr", "on"),
    ("water_simulation_quality", "medium"),
    ("water_surface_wave_sim_quality", "medium"),
    ("water_tessellation_quality", "medium"),
    ("volumetrics_quality", "medium"),
    ("volumetrics_lighting_quality", "medium"),
    ("volumetrics_raymarch_resolution_unclamped", "off"),
    ("texture_streaming_quality", "medium"),
    ("max_tex_upgrades_per_frame", "5"),
    ("decoration_resolution_shift", "1"),
    ("ped_max_texture_quality", "medium"),
    ("ped_prop_max_texture_quality", "medium"),
    ("vehicle_max_texture_quality", "medium"),
    ("weapon_max_texture_quality", "medium"),
];

const HIGH_SETTINGS: &[(&str, &str)] = &[
    ("upscaler_mode", "quality"),
    ("texture_detail", "full"),
    ("lod_scale", "1"),
    ("small_cull_threshold", "0.5"),
    ("grass_lod", "1"),
    ("vehicle_hd_count", "4"),
    ("vehicle_lod_bias", "0"),
    ("tree_quality", "high"),
    ("tree_tessellation_enabled", "on"),
    ("tessellation", "high"),
    ("imposter_quality", "high"),
    ("damage_models_enabled", "on"),
    ("hair_simulation_quality", "high"),
    ("hair_gpu_memory_budget", "high"),
    ("fur_display_quality", "high"),
    ("particle_quality", "high"),
    ("decal_quality", "high"),
    ("deepsurface_quality", "high"),
    ("global_illumination_quality", "high"),
    ("lighting_quality", "high"),
    ("reflection_quality", "high"),
    ("mirror_quality", "high"),
    ("ssro_sample_count", "4"),
    ("subsurface_scatter_quality", "high"),
    ("alpha_transmission", "high"),
    ("pom_quality", "high"),
    ("timecycle_quality", "high"),
    ("bvh_quality", "high"),
    ("rt_directional_shadows", "high"),
    ("rt_local_shadows", "high"),
    ("rt_lod_light_shadows", "on"),
    ("rt_dynamic_shadows", "on"),
    ("directional_shadow_quality", "high"),
    ("local_shadow_quality", "high"),
    ("shadow_soft_shadows", "high"),
    ("shadow_grass_shadows", "high"),
    ("shadow_alpha_shadow_quality", "high"),
    ("shadow_alpha_tinted_shadows", "on"),
    ("shadow_long_shadows", "on"),
    ("shadow_particle_shadows", "on"),
    ("directional_screen_space_shadow_quality", "2"),
    ("world_height_shadow_quality", "2"),
    ("water_quality", "high"),
    ("water_lighting_quality", "high"),
    ("water_reflection_res_x", "1024"),
    ("water_reflection_res_y", "512"),
    ("water_reflection_ssr", "on"),
    ("water_simulation_quality", "high"),
    ("water_surface_wave_sim_quality", "high"),
    ("water_tessellation_quality", "high"),
    ("volumetrics_quality", "high"),
    ("volumetrics_lighting_quality", "high"),
    ("volumetrics_raymarch_resolution_unclamped", "off"),
    ("texture_streaming_quality", "high"),
    ("max_tex_upgrades_per_frame", "10"),
    ("decoration_resolution_shift", "0"),
    ("ped_max_texture_quality", "high"),
    ("ped_prop_max_texture_quality", "high"),
    ("vehicle_max_texture_quality", "high"),
    ("weapon_max_texture_quality", "high"),
];

const ULTRA_SETTINGS: &[(&str, &str)] = &[
    ("upscaler_mode", "ultra quality"),
    ("texture_detail", "full"),
    ("lod_scale", "1.5"),
    ("small_cull_threshold", "0"),
    ("grass_lod", "1.5"),
    ("vehicle_hd_count", "8"),
    ("vehicle_lod_bias", "0.5"),
    ("tree_quality", "ultra"),
    ("tree_tessellation_enabled", "on"),
    ("tessellation", "ultra"),
    ("imposter_quality", "ultra"),
    ("damage_models_enabled", "on"),
    ("hair_simulation_quality", "ultra"),
    ("hair_gpu_memory_budget", "ultra"),
    ("fur_display_quality", "ultra"),
    ("particle_quality", "ultra"),
    ("decal_quality", "ultra"),
    ("deepsurface_quality", "ultra"),
    ("global_illumination_quality", "ultra"),
    ("lighting_quality", "ultra"),
    ("reflection_quality", "ultra"),
    ("mirror_quality", "ultra"),
    ("ssro_sample_count", "8"),
    ("subsurface_scatter_quality", "ultra"),
    ("alpha_transmission", "ultra"),
    ("pom_quality", "ultra"),
    ("timecycle_quality", "ultra"),
    ("bvh_quality", "ultra"),
    ("rt_directional_shadows", "ultra"),
    ("rt_local_shadows", "ultra"),
    ("rt_lod_light_shadows", "on"),
    ("rt_dynamic_shadows", "on"),
    ("directional_shadow_quality", "ultra"),
    ("local_shadow_quality", "ultra"),
    ("shadow_soft_shadows", "ultra"),
    ("shadow_grass_shadows", "ultra"),
    ("shadow_alpha_shadow_quality", "ultra"),
    ("shadow_alpha_tinted_shadows", "on"),
    ("shadow_long_shadows", "on"),
    ("shadow_particle_shadows", "on"),
    ("directional_screen_space_shadow_quality", "3"),
    ("world_height_shadow_quality", "3"),
    ("water_quality", "ultra"),
    ("water_lighting_quality", "ultra"),
    ("water_reflection_res_x", "2048"),
    ("water_reflection_res_y", "1024"),
    ("water_reflection_ssr", "on"),
    ("water_simulation_quality", "ultra"),
    ("water_surface_wave_sim_quality", "ultra"),
    ("water_tessellation_quality", "ultra"),
    ("volumetrics_quality", "ultra"),
    ("volumetrics_lighting_quality", "ultra"),
    ("volumetrics_raymarch_resolution_unclamped", "on"),
    ("texture_streaming_quality", "ultra"),
    ("max_tex_upgrades_per_frame", "20"),
    ("decoration_resolution_shift", "0"),
    ("ped_max_texture_quality", "ultra"),
    ("ped_prop_max_texture_quality", "ultra"),
    ("vehicle_max_texture_quality", "ultra"),
    ("weapon_max_texture_quality", "ultra"),
];

const GRAPHICS_PRESETS: &[(&str, &str, &[(&str, &str)])] = &[
    ("cpu_boost", "look.preset.cpu_boost", CPU_BOOST_SETTINGS),
    ("performance", "look.preset.performance_safe", PERFORMANCE_SETTINGS),
    ("low", "menu.choice.low", LOW_SETTINGS),
    ("medium", "menu.choice.medium", MEDIUM_SETTINGS),
    ("high", "menu.choice.high", HIGH_SETTINGS),
    ("ultra", "menu.choice.ultra", ULTRA_SETTINGS),
];

const PERFORMANCE_BACKUP_MARKER: &str = "performance_preset_backup";
const GRAPHICS_BACKUP_MARKER: &str = "graphics_preset_backup";
const GRAPHICS_ACTIVE_MARKER: &str = "graphics_preset_active";

fn legacy_backup_key(key: &str) -> String {
    format!("{PERFORMANCE_BACKUP_MARKER}_{key}")
}

fn graphics_backup_key(key: &str) -> String {
    format!("{GRAPHICS_BACKUP_MARKER}_{key}")
}

fn read_backup_value(s: &State, key: &str) -> Option<String> {
    menu::value(s, &graphics_backup_key(key)).or_else(|| menu::value(s, &legacy_backup_key(key)))
}

fn all_preset_managed_keys() -> Vec<&'static str> {
    let mut keys = Vec::new();
    for &(_, _, entries) in GRAPHICS_PRESETS {
        for &(key, _) in entries {
            if !keys.contains(&key) {
                keys.push(key);
            }
        }
    }
    keys
}

pub(super) fn graphics_preset_count() -> usize {
    GRAPHICS_PRESET_CHOICES.len()
}

pub(super) fn graphics_preset_label(index: usize) -> &'static str {
    let i = index.min(GRAPHICS_PRESET_CHOICES.len() - 1);
    name(GRAPHICS_PRESET_CHOICES[i].1)
}

pub(super) fn graphics_preset_current(s: &State) -> usize {
    if !preset_backup_available(s) {
        return 0;
    }
    if let Some(active) = menu::value(s, GRAPHICS_ACTIVE_MARKER)
        && let Some(idx) = GRAPHICS_PRESET_CHOICES.iter().position(|(id, _)| *id == active)
        && idx > 0
    {
        return idx;
    }
    if menu::value(s, PERFORMANCE_BACKUP_MARKER).as_deref() == Some("1") {
        2
    } else {
        0
    }
}

pub(super) fn preset_backup_available(s: &State) -> bool {
    menu::value(s, GRAPHICS_BACKUP_MARKER).as_deref() == Some("1")
        || menu::value(s, PERFORMANCE_BACKUP_MARKER).as_deref() == Some("1")
}

/// Apply one of the multi-tier presets cleanly and reversibly. Previously
/// backed-up keys not targeted by the new preset are restored before the new
/// preset's values are applied in a single settings-file write.
fn apply_named_preset(s: &mut State, id: &str, label_key: &'static str, entries: &[(&str, &str)]) {
    let targets: Vec<(usize, &str, super::Pick)> = entries
        .iter()
        .filter_map(|&(key, value)| {
            let index = s.opts.iter().position(|o| o.def.key == key)?;
            let opt = &s.opts[index];
            if opt.env.is_some() {
                return None;
            }
            Some((index, key, super::parse(opt.def, value)?))
        })
        .collect();

    if targets.is_empty() {
        let preset_name = name(label_key);
        s.menu.note = Some(larp_core::i18n::format("look.preset.fixed", &[&preset_name]));
        return;
    }

    let mut backup_keys = Vec::new();
    let mut backup_updates: Vec<(String, Option<String>)> = Vec::new();
    let mut changes: Vec<(usize, super::Pick)> = Vec::new();

    // Restore any previously modified preset keys outside the new preset back
    // to their captured pre-preset baseline and drop their per-key backup.
    for key in all_preset_managed_keys() {
        if entries.iter().any(|&(k, _)| k == key) {
            continue;
        }
        let Some(prev) = read_backup_value(s, key) else { continue };
        if let Some(index) = s.opts.iter().position(|o| o.def.key == key)
            && s.opts[index].env.is_none()
            && let Some(pick) = super::parse(s.opts[index].def, &prev)
        {
            changes.push((index, pick));
        }
        backup_keys.push(graphics_backup_key(key));
        backup_updates.push((graphics_backup_key(key), None));
        backup_keys.push(legacy_backup_key(key));
        backup_updates.push((legacy_backup_key(key), None));
    }

    // Snapshot pre-preset baseline for every newly managed key not yet saved.
    for &(index, key, pick) in &targets {
        if read_backup_value(s, key).is_none() {
            let opt = &s.opts[index];
            let previous = opt.wanted.map_or_else(
                || "default".to_owned(),
                |i| opt.def.choices[i].text.to_owned(),
            );
            backup_keys.push(graphics_backup_key(key));
            backup_updates.push((graphics_backup_key(key), Some(previous)));
        } else if menu::value(s, &graphics_backup_key(key)).is_none()
            && let Some(legacy) = menu::value(s, &legacy_backup_key(key))
        {
            backup_keys.push(graphics_backup_key(key));
            backup_updates.push((graphics_backup_key(key), Some(legacy)));
        }
        if menu::value(s, &legacy_backup_key(key)).is_some() {
            backup_keys.push(legacy_backup_key(key));
            backup_updates.push((legacy_backup_key(key), None));
        }
        changes.push((index, pick));
    }
    let _ = backup_keys;

    let mut menu_updates: Vec<(&str, Option<&str>)> = backup_updates
        .iter()
        .map(|(k, v)| (k.as_str(), v.as_deref()))
        .collect();
    menu_updates.push((GRAPHICS_BACKUP_MARKER, Some("1")));
    menu_updates.push((GRAPHICS_ACTIVE_MARKER, Some(id)));
    menu_updates.push((PERFORMANCE_BACKUP_MARKER, None));
    menu::set_values(s, &menu_updates);
    menu::change_many(s, &changes);

    let preset_name = name(label_key);
    s.menu.note = Some(larp_core::i18n::format("look.preset.applied", &[&preset_name]));
}

/// Restore the exact values captured before any preset was applied.
pub(super) fn restore_performance_preset(s: &mut State) {
    if !preset_backup_available(s) {
        s.menu.note = Some(larp_core::i18n::text("look.preset.performance.no_backup").to_owned());
        return;
    }

    let managed = all_preset_managed_keys();
    let mut changes: Vec<(usize, super::Pick)> = Vec::new();
    let mut clears: Vec<(&str, Option<&str>)> = Vec::new();
    let mut clear_names: Vec<String> = Vec::new();

    for key in &managed {
        clear_names.push(graphics_backup_key(key));
        clear_names.push(legacy_backup_key(key));
        let Some(value) = read_backup_value(s, key) else { continue };
        let Some(index) = s.opts.iter().position(|o| o.def.key == *key) else { continue };
        if s.opts[index].env.is_some() {
            continue;
        }
        if let Some(pick) = super::parse(s.opts[index].def, &value) {
            changes.push((index, pick));
        }
    }

    for k in &clear_names {
        clears.push((k.as_str(), None));
    }
    clears.push((GRAPHICS_BACKUP_MARKER, None));
    clears.push((GRAPHICS_ACTIVE_MARKER, None));
    clears.push((PERFORMANCE_BACKUP_MARKER, None));

    menu::change_many(s, &changes);
    menu::set_values(s, &clears);
    s.menu.note = Some(larp_core::i18n::text("look.preset.performance.restored").to_owned());
}

pub(super) fn apply_graphics_preset_index(s: &mut State, to: usize) {
    let i = to.min(GRAPHICS_PRESET_CHOICES.len() - 1);
    if i == 0 {
        restore_performance_preset(s);
        return;
    }
    let id = GRAPHICS_PRESET_CHOICES[i].0;
    if let Some(&(id, label_key, entries)) = GRAPHICS_PRESETS.iter().find(|&&(p, _, _)| p == id) {
        apply_named_preset(s, id, label_key, entries);
    }
}

#[cfg(test)]
#[allow(dead_code)]
pub(super) fn apply_performance_preset(s: &mut State) {
    apply_graphics_preset_index(s, 2);
}

#[cfg(test)]
#[allow(dead_code)]
pub(super) fn toggle_performance_preset(s: &mut State) {
    if preset_backup_available(s) {
        restore_performance_preset(s);
    } else {
        apply_graphics_preset_index(s, 2);
    }
}

// ---------------------------------------------------------------- restart

/// Starts larp again with the same command line and ends this run. The
/// variables `larp run` set from the menu's file are left out, so the new
/// run reads that file again. False if the new run could not be started.
pub(super) fn restart() -> bool {
    let Ok(exe) = std::env::current_exe() else { return false };
    let mut cmd = std::process::Command::new(exe);
    cmd.args(std::env::args_os().skip(1));
    for var in SET_BY_MENU.lock().unwrap_or_else(|e| e.into_inner()).iter() {
        cmd.env_remove(var);
    }
    match cmd.spawn() {
        Ok(_) => {
            println!("settings       menu: restarting");
            crate::modules::gameinput::shutdown();
            std::process::exit(0);
        }
        Err(e) => {
            println!("settings       menu: restart not started ({e})");
            false
        }
    }
}

// ------------------------------------------------------------ shader heap

/// NVIDIA's shader heap for larp.exe as read at the start: none if it
/// could not be read (no NVIDIA driver), else the profile's size in MiB
/// (none: the driver's default, 512).
static HEAP: Mutex<Option<Option<u32>>> = Mutex::new(None);

/// The shader heap as `larp run` read it at the start.
pub fn shader_heap_is(read: Option<Option<u32>>) {
    *HEAP.lock().unwrap_or_else(|e| e.into_inner()) = read;
}

pub(super) fn heap() -> Option<Option<u32>> {
    *HEAP.lock().unwrap_or_else(|e| e.into_inner())
}

/// The sizes `larp nv-profile` sets.
pub(super) const HEAPS: [u32; 2] = [1024, 2048];

/// The heap's size asked of `larp nv-profile` in this run, if any.
static ASKED: Mutex<Option<u32>> = Mutex::new(None);

pub(super) fn asked() -> Option<u32> {
    *ASKED.lock().unwrap_or_else(|e| e.into_inner())
}

#[link(name = "shell32")]
unsafe extern "system" {
    fn ShellExecuteW(
        hwnd: *mut std::ffi::c_void,
        verb: *const u16,
        file: *const u16,
        params: *const u16,
        dir: *const u16,
        show: i32,
    ) -> isize;
}

/// Runs `larp nv-profile --mb <mb>` as Administrator (Windows asks first)
/// for larp.exe and the title's executable. True if it was started.
pub(super) fn set_heap(mb: u32) -> bool {
    let Ok(exe) = std::env::current_exe() else { return false };
    let mut params = format!("nv-profile --mb {mb}");
    // `larp run <title exe> ...`: the title's executable by its name.
    if let Some(title) = std::env::args().nth(2).as_deref().and_then(|a| std::path::Path::new(a).file_name().map(|n| n.to_string_lossy().into_owned()))
        && title.to_ascii_lowercase().ends_with(".exe")
    {
        params.push_str(&format!(" --exe \"{title}\""));
    }
    let wide = |t: &str| t.encode_utf16().chain([0]).collect::<Vec<u16>>();
    let (verb, file, params) = (wide("runas"), wide(&exe.to_string_lossy()), wide(&params));
    // SAFETY: zero-ended strings that live through the call; no window.
    let r = unsafe { ShellExecuteW(std::ptr::null_mut(), verb.as_ptr(), file.as_ptr(), params.as_ptr(), std::ptr::null(), 0) };
    let started = r > 32;
    if started {
        *ASKED.lock().unwrap_or_else(|e| e.into_inner()) = Some(mb);
    }
    println!("settings       menu: shader heap {mb} MiB {}", if started { "asked as Administrator" } else { "not asked (refused)" });
    started
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A start option toggled in a UTF-16 controls.ini (PowerShell 5's `>`)
    /// changes its line and keeps the others, instead of writing a file of
    /// that one line.
    #[test]
    fn a_toggle_in_a_utf16_controls_ini_keeps_its_other_lines() {
        let dir = std::env::temp_dir().join(format!("larp-extra-{}", std::process::id()));
        std::fs::create_dir_all(&dir).expect("a scratch folder");
        let path = dir.join("controls.ini");
        let text = "jump = E\r\nkeyboard_driving = 0\r\nsensitivity = 2\r\n";
        let mut bytes = vec![0xFF, 0xFE];
        bytes.extend(text.encode_utf16().flat_map(u16::to_le_bytes));
        std::fs::write(&path, bytes).expect("the file written");
        set_controls_value_at(&path, "keyboard_driving", "1").expect("written");
        let after = std::fs::read_to_string(&path).unwrap_or_default();
        let _ = std::fs::remove_dir_all(&dir);
        assert_eq!(
            after,
            "jump = E\r\nkeyboard_driving = 1\r\nsensitivity = 2\r\n"
        );
    }

    /// A missing controls.ini is made with the one line; one that is there
    /// but cannot be read (here a folder by that name) is not written over.
    #[test]
    fn a_controls_ini_that_cannot_be_read_is_not_written_over() {
        let dir = std::env::temp_dir().join(format!("larp-extra-unread-{}", std::process::id()));
        std::fs::create_dir_all(dir.join("folder.ini")).expect("a scratch folder");
        let missing = dir.join("missing.ini");
        set_controls_value_at(&missing, "keyboard_driving", "1").expect("made");
        let made = std::fs::read_to_string(&missing).unwrap_or_default();
        let refused = set_controls_value_at(&dir.join("folder.ini"), "keyboard_driving", "1");
        let still_a_folder = dir.join("folder.ini").is_dir();
        let _ = std::fs::remove_dir_all(&dir);
        assert_eq!(made, "keyboard_driving = 1\r\n");
        assert!(refused.is_err());
        assert!(still_a_folder);
    }

    #[test]
    fn performance_preset_only_uses_known_picture_settings() {
        for &(key, value) in PERFORMANCE_SETTINGS {
            let setting = larp_game::settings::SETTINGS
                .iter()
                .find(|setting| setting.key == key)
                .unwrap();
            assert_eq!(
                setting.page,
                larp_game::settings::Page::Picture,
                "{key} must remain a tested picture setting"
            );
            assert!(super::super::parse(setting, value).is_some(), "{key} must offer {value}");
        }
    }

    #[test]
    fn every_start_option_has_a_default_first_and_distinct_values() {
        for o in STARTS {
            let mut seen: Vec<&str> = Vec::new();
            for (v, _) in o.values {
                assert!(!seen.contains(v), "{}: {v} twice", o.key);
                seen.push(v);
            }
        }
    }

    #[test]
    fn every_graphics_preset_only_uses_valid_settings_and_choices() {
        for &(id, _, entries) in GRAPHICS_PRESETS {
            let mut seen_keys = Vec::new();
            for &(key, value) in entries {
                assert!(!seen_keys.contains(&key), "preset {id} lists {key} twice");
                seen_keys.push(key);
                let setting = larp_game::settings::SETTINGS
                    .iter()
                    .find(|s| s.key == key)
                    .unwrap_or_else(|| panic!("preset {id} references unknown setting {key}"));
                assert!(
                    super::super::parse(setting, value).is_some(),
                    "preset {id}: setting {key} does not offer choice {value:?}"
                );
            }
        }
        assert!(
            !CPU_BOOST_SETTINGS
                .iter()
                .any(|&(k, _)| matches!(k, "upscaler_mode" | "texture_detail" | "resolution")),
            "cpu_boost must leave resolution, upscaler, and texture detail untouched"
        );
    }

    #[test]
    fn graphics_preset_switch_and_restore_roundtrip() {
        let stamp = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let dir = std::env::temp_dir().join(format!("larp-preset-test-{}-{stamp}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let settings_path = dir.join("settings.ini");
        std::fs::write(&settings_path, super::super::file::default_text()).unwrap();

        let text = std::fs::read_to_string(&settings_path).unwrap();
        let file = super::super::file::File::parse(&text);
        let opts = larp_game::settings::SETTINGS
            .iter()
            .map(|def| super::super::Opt {
                def,
                wanted: None,
                running: None,
                queued: None,
                title: None,
                env: None,
            })
            .collect();
        let mut s = State {
            path: settings_path,
            file,
            opts,
            menu: super::super::menu::Menu::default(),
            manager: None,
            live: false,
            applied: false,
        };
        let upscaler_idx = s.opts.iter().position(|o| o.def.key == "upscaler_mode").unwrap();
        let gi_idx = s.opts.iter().position(|o| o.def.key == "global_illumination_quality").unwrap();
        let lod_idx = s.opts.iter().position(|o| o.def.key == "lod_scale").unwrap();

        let quality_pick = super::super::parse(s.opts[upscaler_idx].def, "quality").unwrap();
        menu::change(&mut s, upscaler_idx, quality_pick);
        let initial_gi = s.opts[gi_idx].wanted;
        let initial_lod = s.opts[lod_idx].wanted;

        // Apply Low (index 3): changes upscaler_mode, GI, and lod_scale.
        apply_graphics_preset_index(&mut s, 3);
        assert_eq!(graphics_preset_current(&s), 3);
        assert_eq!(s.opts[upscaler_idx].text(s.opts[upscaler_idx].wanted), "performance");
        assert_eq!(s.opts[gi_idx].text(s.opts[gi_idx].wanted), "low");
        assert_eq!(s.opts[lod_idx].text(s.opts[lod_idx].wanted), "0.5");

        // Switch to CPU Boost (index 1): restores upscaler_mode & GI to baseline, keeps CPU settings.
        apply_graphics_preset_index(&mut s, 1);
        assert_eq!(graphics_preset_current(&s), 1);
        assert_eq!(s.opts[upscaler_idx].wanted, quality_pick);
        assert_eq!(s.opts[gi_idx].wanted, initial_gi);
        assert_eq!(s.opts[lod_idx].text(s.opts[lod_idx].wanted), "0.5");

        // Restore (index 0): restores everything and clears backup markers.
        apply_graphics_preset_index(&mut s, 0);
        assert_eq!(graphics_preset_current(&s), 0);
        assert!(!preset_backup_available(&s));
        assert_eq!(s.opts[upscaler_idx].wanted, quality_pick);
        assert_eq!(s.opts[gi_idx].wanted, initial_gi);
        assert_eq!(s.opts[lod_idx].wanted, initial_lod);

        std::fs::remove_dir_all(&dir).unwrap();
    }
}
