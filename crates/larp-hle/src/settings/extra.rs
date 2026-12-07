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
    Start {
        key: "ds_trigger_strength",
        store: Store::Menu,
        values: &[
            ("strong", "look.intensity.strong"),
            ("medium", "look.intensity.medium"),
            ("weak", "look.intensity.weak"),
            ("off", "menu.choice.off"),
        ],
        first: Some("LARP_DS_TRIGGER_STRENGTH"),
    },
    Start {
        key: "ds_lightbar",
        store: Store::Menu,
        values: &[
            ("dynamic", "look.lightbar.dynamic"),
            ("off", "menu.choice.off"),
            ("blue", "look.lightbar.blue"),
            ("red", "look.lightbar.red"),
            ("amber", "look.lightbar.amber"),
            ("magenta", "look.lightbar.magenta"),
            ("white", "look.lightbar.white"),
        ],
        first: Some("LARP_DS_LIGHTBAR"),
    },
    Start {
        key: "ds_haptics",
        store: Store::Menu,
        values: &[("auto", "menu.choice.auto"), ("1", "menu.choice.on"), ("0", "menu.choice.off")],
        first: Some("LARP_DS_HAPTICS"),
    },
    Start {
        key: "haptics_gain",
        store: Store::Menu,
        values: &[
            ("8", "+8 dB"),
            ("0", "0 dB"),
            ("4", "+4 dB"),
            ("6", "+6 dB"),
            ("10", "+10 dB"),
            ("12", "+12 dB"),
            ("14", "+14 dB"),
        ],
        first: Some("LARP_HAPTICS_GAIN_DB"),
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
    if o.key == "ds_trigger_strength" {
        crate::modules::gameinput::set_dualsense_trigger_intensity(value);
        println!("settings       menu: ds_trigger_strength -> {}", name(o.values[to].1));
        return;
    }
    if o.key == "ds_lightbar" {
        crate::modules::gameinput::set_dualsense_lightbar((value != "dynamic").then_some(value));
        println!("settings       menu: ds_lightbar -> {}", name(o.values[to].1));
        return;
    }
    if o.key == "ds_haptics" {
        let now = crate::modules::gameinput::set_dualsense_haptics(value);
        println!(
            "settings       menu: ds_haptics -> {}{}",
            name(o.values[to].1),
            if now { "" } else { " at the next start" }
        );
        return;
    }
    if o.key == "haptics_gain" {
        if let Ok(db) = value.parse::<f32>() {
            crate::modules::gameinput::set_dualsense_haptics_gain_db(db);
        }
        println!("settings       menu: haptics_gain -> {}", name(o.values[to].1));
        return;
    }
    println!("settings       menu: {} at the next start -> {}", o.key, name(o.values[to].1));
}

/// Alt+Enter switched the window (`larp_gpu::on_alt_enter`): the display
/// mode is kept as the menu's row keeps it, so the row shows what is on the
/// screen and the next start opens in it. Nothing is kept while the
/// environment or the command line fixes the option, as it goes first at the
/// next start anyway.
pub(super) fn alt_enter_switched(s: &mut State, borderless: bool) {
    let Some(i) = STARTS.iter().position(|o| o.key == "display_mode") else {
        return;
    };
    if fixed(i) {
        return;
    }
    let o = &STARTS[i];
    let wanted = if borderless { "borderless" } else { "windowed" };
    let to = o.values.iter().position(|(v, _)| *v == wanted).unwrap_or(0);
    if current(s, i) == to {
        return;
    }
    menu::set_value(s, o.key, (to != 0).then_some(o.values[to].0));
    println!("settings       Alt+Enter: display_mode -> {} (kept for the next start)", name(o.values[to].1));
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
    ("object_detail_distance", "0.5"),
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
    ("object_detail_distance", "0.5"),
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
    ("texture_upgrades_a_frame", "2"),
    ("decoration_texture_shift", "2"),
    ("people_texture_limit", "low"),
    ("people_props_texture_limit", "low"),
    ("vehicle_texture_limit", "low"),
    ("weapon_texture_limit", "low"),
];

const MEDIUM_SETTINGS: &[(&str, &str)] = &[
    ("object_detail_distance", "0.75"),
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
    ("texture_upgrades_a_frame", "5"),
    ("decoration_texture_shift", "1"),
    ("people_texture_limit", "medium"),
    ("people_props_texture_limit", "medium"),
    ("vehicle_texture_limit", "medium"),
    ("weapon_texture_limit", "medium"),
];

const HIGH_SETTINGS: &[(&str, &str)] = &[
    ("object_detail_distance", "1"),
    ("small_cull_threshold", "1"),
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
    ("texture_upgrades_a_frame", "10"),
    ("decoration_texture_shift", "0"),
    ("people_texture_limit", "high"),
    ("people_props_texture_limit", "high"),
    ("vehicle_texture_limit", "high"),
    ("weapon_texture_limit", "high"),
];

const ULTRA_SETTINGS: &[(&str, &str)] = &[
    ("object_detail_distance", "1"),
    ("small_cull_threshold", "1"),
    ("grass_lod", "1"),
    ("vehicle_hd_count", "4"),
    ("vehicle_lod_bias", "0"),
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
    ("ssro_sample_count", "4"),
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
    ("water_reflection_res_x", "1024"),
    ("water_reflection_res_y", "512"),
    ("water_reflection_ssr", "on"),
    ("water_simulation_quality", "ultra"),
    ("water_surface_wave_sim_quality", "ultra"),
    ("water_tessellation_quality", "ultra"),
    ("volumetrics_quality", "ultra"),
    ("volumetrics_lighting_quality", "ultra"),
    ("volumetrics_raymarch_resolution_unclamped", "off"),
    ("texture_streaming_quality", "ultra"),
    ("texture_upgrades_a_frame", "10"),
    ("decoration_texture_shift", "0"),
    ("people_texture_limit", "ultra"),
    ("people_props_texture_limit", "ultra"),
    ("vehicle_texture_limit", "ultra"),
    ("weapon_texture_limit", "ultra"),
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

/// Whether applying or restoring the preset at `index` touches any non-env-fixed
/// option that requires a restart (`When::Start`).
pub(super) fn preset_needs_restart(s: &State, index: usize) -> bool {
    let i = index.min(GRAPHICS_PRESET_CHOICES.len() - 1);
    if i == 0 {
        return preset_backup_available(s)
            && all_preset_managed_keys().into_iter().any(|key| {
                read_backup_value(s, key).is_some()
                    && s.opts.iter().any(|o| {
                        o.def.key == key
                            && o.env.is_none()
                            && matches!(o.when(s.live), larp_game::settings::When::Start(_))
                    })
            });
    }
    let id = GRAPHICS_PRESET_CHOICES[i].0;
    let Some(&(_, _, entries)) = GRAPHICS_PRESETS.iter().find(|&&(p, _, _)| p == id) else {
        return false;
    };
    entries.iter().any(|&(key, _)| {
        s.opts.iter().any(|o| {
            o.def.key == key
                && o.env.is_none()
                && matches!(o.when(s.live), larp_game::settings::When::Start(_))
        })
    })
}

/// Whether any preset-managed setting currently has a restart-pending change.
pub(super) fn any_preset_pending_restart(s: &State) -> bool {
    all_preset_managed_keys().into_iter().any(|key| {
        s.opts.iter().any(|o| {
            o.def.key == key
                && o.env.is_none()
                && o.wanted != o.running
                && matches!(o.when(s.live), larp_game::settings::When::Start(_))
        })
    })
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
        // Always drop the backup entry (even if fixed by an env var now) so
        // switching presets never leaves stale backup keys in menu_style.ini.
        backup_updates.push((graphics_backup_key(key), None));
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
            backup_updates.push((graphics_backup_key(key), Some(previous)));
        } else if menu::value(s, &graphics_backup_key(key)).is_none()
            && let Some(legacy) = menu::value(s, &legacy_backup_key(key))
        {
            backup_updates.push((graphics_backup_key(key), Some(legacy)));
        }
        if menu::value(s, &legacy_backup_key(key)).is_some() {
            backup_updates.push((legacy_backup_key(key), None));
        }
        changes.push((index, pick));
    }

    let mut menu_updates: Vec<(&str, Option<&str>)> = backup_updates
        .iter()
        .map(|(k, v)| (k.as_str(), v.as_deref()))
        .collect();
    menu_updates.push((GRAPHICS_BACKUP_MARKER, Some("1")));
    menu_updates.push((GRAPHICS_ACTIVE_MARKER, Some(id)));
    menu_updates.push((PERFORMANCE_BACKUP_MARKER, None));
    menu::set_values(s, &menu_updates);
    let changed = menu::change_many(s, &changes);

    let preset_name = name(label_key);
    tracing::info!("settings: applied graphics preset '{}' ({} changed)", id, changed);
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
            // Skip modifying settings.ini while an env var overrides this key,
            // but still clear its backup entry above so stale pre-preset
            // state does not linger in menu_style.ini if the env var is unset later.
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

    let changed = menu::change_many(s, &changes);
    menu::set_values(s, &clears);
    tracing::info!("settings: restored previous graphics settings ({} changed)", changed);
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

    /// Alt+Enter keeps the mode it switched to in the menu's file, the way
    /// the menu's row does: borderless written, windowed (the default) taken
    /// out, and a switch to what is already kept writes nothing.
    #[test]
    fn alt_enter_keeps_the_display_mode_for_the_next_start() {
        if fixed(STARTS.iter().position(|o| o.key == "display_mode").expect("display_mode")) {
            return; // LARP_DISPLAY_MODE set where the tests run: the option is fixed
        }
        let dir = std::env::temp_dir().join(format!("larp-extra-alt-enter-{}", std::process::id()));
        std::fs::create_dir_all(&dir).expect("a scratch folder");
        let mut s = State {
            path: dir.join("settings.ini"),
            file: super::super::file::File::parse(""),
            opts: Vec::new(),
            menu: super::super::menu::Menu::default(),
            manager: None,
            live: false,
            applied: false,
        };
        let kept = |s: &State| menu::value(s, "display_mode");
        alt_enter_switched(&mut s, true);
        let after_on = kept(&s);
        let file_on = std::fs::read_to_string(dir.join("menu_style.ini")).unwrap_or_default();
        alt_enter_switched(&mut s, true);
        let after_again = kept(&s);
        alt_enter_switched(&mut s, false);
        let after_off = kept(&s);
        let file_off = std::fs::read_to_string(dir.join("menu_style.ini")).unwrap_or_default();
        let _ = std::fs::remove_dir_all(&dir);
        assert_eq!(after_on.as_deref(), Some("borderless"));
        assert!(file_on.contains("display_mode = borderless"), "{file_on:?}");
        assert_eq!(after_again.as_deref(), Some("borderless"));
        assert_eq!(after_off, None);
        assert!(!file_off.contains("display_mode"), "{file_off:?}");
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

    fn test_state(tag: &str) -> (PathBuf, State) {
        let stamp = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let dir = std::env::temp_dir().join(format!("larp-{tag}-{}-{stamp}", std::process::id()));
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
        let state = State {
            path: settings_path,
            file,
            opts,
            menu: super::super::menu::Menu::default(),
            manager: None,
            live: false,
            applied: false,
        };
        (dir, state)
    }

    fn parsed_numeric(key: &str, value: &str) -> f64 {
        let setting = larp_game::settings::SETTINGS
            .iter()
            .find(|s| s.key == key)
            .unwrap_or_else(|| panic!("unknown setting {key}"));
        let idx = super::super::parse(setting, value)
            .flatten()
            .unwrap_or_else(|| panic!("invalid choice {value:?} for {key}"));
        setting.choices[idx].value
    }

    #[test]
    fn every_graphics_preset_stays_valid_and_within_console_defaults() {
        for &(id, _) in &GRAPHICS_PRESET_CHOICES[1..] {
            assert!(
                GRAPHICS_PRESETS.iter().any(|&(p, _, _)| p == id),
                "preset choice {id} missing from GRAPHICS_PRESETS"
            );
        }
        for &(id, _, entries) in GRAPHICS_PRESETS {
            let mut seen_keys = Vec::new();
            for &(key, value) in entries {
                assert!(!seen_keys.contains(&key), "preset {id} lists {key} twice");
                seen_keys.push(key);
                let setting = larp_game::settings::SETTINGS
                    .iter()
                    .find(|s| s.key == key)
                    .unwrap_or_else(|| panic!("preset {id} references unknown setting {key}"));
                let idx = super::super::parse(setting, value)
                    .flatten()
                    .unwrap_or_else(|| panic!("preset {id}: setting {key} does not offer choice {value:?}"));
                let num = setting.choices[idx].value;
                match key {
                    "upscaler_mode" => {
                        assert!(
                            matches!(id, "performance" | "low"),
                            "preset {id} must leave user's upscaler_mode untouched"
                        );
                        assert!(num <= 0.5, "preset {id}: upscaler_mode {value} exceeds default 0.5");
                    }
                    "texture_detail" => {
                        assert!(
                            matches!(id, "performance" | "low"),
                            "preset {id} must leave user's texture_detail untouched"
                        );
                        assert!(num >= 1.0, "preset {id}: texture_detail {value} must stay at or below full");
                    }
                    "object_detail_distance" | "grass_lod" => {
                        assert!(num <= 1.0, "preset {id}: {key}={value} exceeds console default 1.0");
                    }
                    "small_cull_threshold" => {
                        assert!(num >= 1.0, "preset {id}: small_cull_threshold={value} draws smaller objects than default 1.0");
                    }
                    "vehicle_hd_count" => {
                        assert!(num <= 4.0, "preset {id}: vehicle_hd_count={value} exceeds console default 4");
                    }
                    "vehicle_lod_bias" => {
                        assert!(num <= 0.0, "preset {id}: vehicle_lod_bias={value} exceeds console default 0");
                    }
                    "ssro_sample_count" => {
                        assert!(num <= 4.0, "preset {id}: ssro_sample_count={value} exceeds console cap 4");
                    }
                    "water_reflection_res_x" => {
                        assert!(num <= 1024.0, "preset {id}: water_reflection_res_x={value} exceeds console cap 1024");
                    }
                    "water_reflection_res_y" => {
                        assert!(num <= 512.0, "preset {id}: water_reflection_res_y={value} exceeds console cap 512");
                    }
                    "volumetrics_raymarch_resolution_unclamped" => {
                        assert_eq!(num, 0.0, "preset {id}: volumetrics_raymarch_resolution_unclamped must stay off");
                    }
                    "texture_upgrades_a_frame" => {
                        assert!(num <= 10.0, "preset {id}: texture_upgrades_a_frame={value} exceeds console cap 10");
                    }
                    "decoration_texture_shift" => {
                        assert!(num >= 0.0, "preset {id}: decoration_texture_shift={value} invalid");
                    }
                    "directional_screen_space_shadow_quality" | "world_height_shadow_quality" => {
                        assert!(num <= 3.0, "preset {id}: {key}={value} exceeds max tier 3");
                    }
                    _ => {
                        // Quality enums (0..=3) and switches (0..=1) must remain in standard console range.
                        assert!(num <= 3.0, "preset {id}: {key}={value} exceeds tier 3");
                    }
                }
            }
        }
        assert!(
            !CPU_BOOST_SETTINGS
                .iter()
                .any(|&(k, _)| matches!(k, "upscaler_mode" | "texture_detail" | "resolution")),
            "cpu_boost must leave resolution, upscaler, and texture detail untouched"
        );
        // Tiered progression: Low <= Medium <= High <= Ultra (with small_cull_threshold / decoration_texture_shift inverted).
        for &(key, low_val) in LOW_SETTINGS {
            if matches!(key, "upscaler_mode" | "texture_detail") {
                continue;
            }
            let med_val = MEDIUM_SETTINGS.iter().find(|&&(k, _)| k == key).unwrap().1;
            let high_val = HIGH_SETTINGS.iter().find(|&&(k, _)| k == key).unwrap().1;
            let ultra_val = ULTRA_SETTINGS.iter().find(|&&(k, _)| k == key).unwrap().1;
            let (l, m, h, u) = (
                parsed_numeric(key, low_val),
                parsed_numeric(key, med_val),
                parsed_numeric(key, high_val),
                parsed_numeric(key, ultra_val),
            );
            if matches!(key, "small_cull_threshold" | "decoration_texture_shift") {
                assert!(l >= m && m >= h && h >= u, "{key} tier order broken: {l}, {m}, {h}, {u}");
            } else {
                assert!(l <= m && m <= h && h <= u, "{key} tier order broken: {l}, {m}, {h}, {u}");
            }
        }
    }

    #[test]
    fn graphics_preset_switch_and_restore_roundtrip() {
        let (dir, mut s) = test_state("preset-roundtrip");
        let upscaler_idx = s.opts.iter().position(|o| o.def.key == "upscaler_mode").unwrap();
        let tex_idx = s.opts.iter().position(|o| o.def.key == "texture_detail").unwrap();
        let gi_idx = s.opts.iter().position(|o| o.def.key == "global_illumination_quality").unwrap();
        let lod_idx = s.opts.iter().position(|o| o.def.key == "object_detail_distance").unwrap();
        let water_x_idx = s.opts.iter().position(|o| o.def.key == "water_reflection_res_x").unwrap();

        let quality_pick = super::super::parse(s.opts[upscaler_idx].def, "quality").unwrap();
        let one_down_pick = super::super::parse(s.opts[tex_idx].def, "1 level down").unwrap();
        menu::change(&mut s, upscaler_idx, quality_pick);
        menu::change(&mut s, tex_idx, one_down_pick);
        let initial_gi = s.opts[gi_idx].wanted;
        let initial_lod = s.opts[lod_idx].wanted;
        let initial_water_x = s.opts[water_x_idx].wanted;

        // Apply Performance (Safe) (index 2): updates upscaler_mode & texture_detail only.
        apply_graphics_preset_index(&mut s, 2);
        assert_eq!(graphics_preset_current(&s), 2);
        assert_eq!(s.opts[upscaler_idx].text(s.opts[upscaler_idx].wanted), "ultra performance");
        assert_eq!(s.opts[tex_idx].text(s.opts[tex_idx].wanted), "2 levels down");
        assert_eq!(s.opts[gi_idx].wanted, initial_gi);

        // Apply Low (index 3): changes upscaler_mode, GI, and object_detail_distance.
        apply_graphics_preset_index(&mut s, 3);
        assert_eq!(graphics_preset_current(&s), 3);
        assert_eq!(s.opts[upscaler_idx].text(s.opts[upscaler_idx].wanted), "performance");
        assert_eq!(s.opts[tex_idx].text(s.opts[tex_idx].wanted), "1 level down");
        assert_eq!(s.opts[gi_idx].text(s.opts[gi_idx].wanted), "low");
        assert_eq!(s.opts[lod_idx].text(s.opts[lod_idx].wanted), "0.5");

        // Switch to Medium (index 4): restores user's upscaler_mode & texture_detail, applies medium.
        apply_graphics_preset_index(&mut s, 4);
        assert_eq!(graphics_preset_current(&s), 4);
        assert_eq!(s.opts[upscaler_idx].wanted, quality_pick);
        assert_eq!(s.opts[tex_idx].wanted, one_down_pick);
        assert_eq!(s.opts[gi_idx].text(s.opts[gi_idx].wanted), "medium");

        // Switch to High (index 5) and Ultra (index 6): user's upscaler & textures remain untouched,
        // and Ultra caps water_reflection_res_x at 1024 and object_detail_distance at 1.
        apply_graphics_preset_index(&mut s, 5);
        assert_eq!(graphics_preset_current(&s), 5);
        assert_eq!(s.opts[upscaler_idx].wanted, quality_pick);
        assert_eq!(s.opts[tex_idx].wanted, one_down_pick);
        assert_eq!(s.opts[gi_idx].text(s.opts[gi_idx].wanted), "high");

        apply_graphics_preset_index(&mut s, 6);
        assert_eq!(graphics_preset_current(&s), 6);
        assert_eq!(s.opts[upscaler_idx].wanted, quality_pick);
        assert_eq!(s.opts[tex_idx].wanted, one_down_pick);
        assert_eq!(s.opts[gi_idx].text(s.opts[gi_idx].wanted), "ultra");
        assert_eq!(s.opts[lod_idx].text(s.opts[lod_idx].wanted), "1");
        assert_eq!(s.opts[water_x_idx].text(s.opts[water_x_idx].wanted), "1024");

        // Switch to CPU Boost (index 1): restores GI & water_reflection_res_x, keeps CPU settings.
        apply_graphics_preset_index(&mut s, 1);
        assert_eq!(graphics_preset_current(&s), 1);
        assert_eq!(s.opts[upscaler_idx].wanted, quality_pick);
        assert_eq!(s.opts[tex_idx].wanted, one_down_pick);
        assert_eq!(s.opts[gi_idx].wanted, initial_gi);
        assert_eq!(s.opts[water_x_idx].wanted, initial_water_x);
        assert_eq!(s.opts[lod_idx].text(s.opts[lod_idx].wanted), "0.5");

        // Restore (index 0): restores everything and clears backup markers.
        apply_graphics_preset_index(&mut s, 0);
        assert_eq!(graphics_preset_current(&s), 0);
        assert!(!preset_backup_available(&s));
        assert_eq!(s.opts[upscaler_idx].wanted, quality_pick);
        assert_eq!(s.opts[tex_idx].wanted, one_down_pick);
        assert_eq!(s.opts[gi_idx].wanted, initial_gi);
        assert_eq!(s.opts[lod_idx].wanted, initial_lod);

        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn legacy_performance_preset_backup_migrates_and_restores_cleanly() {
        let (dir, mut s) = test_state("legacy-backup");
        let upscaler_idx = s.opts.iter().position(|o| o.def.key == "upscaler_mode").unwrap();
        let tex_idx = s.opts.iter().position(|o| o.def.key == "texture_detail").unwrap();
        let quality_pick = super::super::parse(s.opts[upscaler_idx].def, "quality").unwrap();
        let one_down_pick = super::super::parse(s.opts[tex_idx].def, "1 level down").unwrap();

        // Simulate legacy single-tier backup written by older builds.
        let ultra_perf = super::super::parse(s.opts[upscaler_idx].def, "ultra performance").unwrap();
        let two_down = super::super::parse(s.opts[tex_idx].def, "2 levels down").unwrap();
        menu::change(&mut s, upscaler_idx, ultra_perf);
        menu::change(&mut s, tex_idx, two_down);
        menu::set_values(
            &mut s,
            &[
                (PERFORMANCE_BACKUP_MARKER, Some("1")),
                (&legacy_backup_key("upscaler_mode"), Some("quality")),
                (&legacy_backup_key("texture_detail"), Some("1 level down")),
            ],
        );

        assert!(preset_backup_available(&s));
        assert_eq!(graphics_preset_current(&s), 2);

        // Switching to Low migrates legacy backups to graphics_preset_backup_* and clears legacy keys.
        apply_graphics_preset_index(&mut s, 3);
        assert_eq!(graphics_preset_current(&s), 3);
        assert_eq!(menu::value(&s, PERFORMANCE_BACKUP_MARKER), None);
        assert_eq!(menu::value(&s, &legacy_backup_key("upscaler_mode")), None);
        assert_eq!(menu::value(&s, &graphics_backup_key("upscaler_mode")).as_deref(), Some("quality"));
        assert_eq!(menu::value(&s, &graphics_backup_key("texture_detail")).as_deref(), Some("1 level down"));

        // Restoring returns the exact legacy baseline values and removes all backup markers.
        apply_graphics_preset_index(&mut s, 0);
        assert!(!preset_backup_available(&s));
        assert_eq!(s.opts[upscaler_idx].wanted, quality_pick);
        assert_eq!(s.opts[tex_idx].wanted, one_down_pick);
        assert_eq!(menu::value(&s, &graphics_backup_key("upscaler_mode")), None);

        // Also verify direct transition from legacy Performance -> Medium restores legacy keys at once.
        menu::change(&mut s, upscaler_idx, ultra_perf);
        menu::change(&mut s, tex_idx, two_down);
        menu::set_values(
            &mut s,
            &[
                (PERFORMANCE_BACKUP_MARKER, Some("1")),
                (&legacy_backup_key("upscaler_mode"), Some("quality")),
                (&legacy_backup_key("texture_detail"), Some("1 level down")),
            ],
        );
        apply_graphics_preset_index(&mut s, 4);
        assert_eq!(graphics_preset_current(&s), 4);
        assert_eq!(s.opts[upscaler_idx].wanted, quality_pick);
        assert_eq!(s.opts[tex_idx].wanted, one_down_pick);
        assert_eq!(menu::value(&s, &legacy_backup_key("upscaler_mode")), None);
        assert_eq!(menu::value(&s, &graphics_backup_key("upscaler_mode")), None);

        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn env_var_fixed_keys_skip_apply_and_clear_backups_on_restore() {
        let (dir, mut s) = test_state("env-restore");
        let upscaler_idx = s.opts.iter().position(|o| o.def.key == "upscaler_mode").unwrap();
        let tex_idx = s.opts.iter().position(|o| o.def.key == "texture_detail").unwrap();

        let quality_pick = super::super::parse(s.opts[upscaler_idx].def, "quality").unwrap();
        let full_pick = super::super::parse(s.opts[tex_idx].def, "full").unwrap();
        menu::change(&mut s, upscaler_idx, quality_pick);
        menu::change(&mut s, tex_idx, full_pick);

        // If upscaler_mode is already env-fixed before applying Performance (Safe),
        // only texture_detail is modified and backed up.
        s.opts[upscaler_idx].env = Some(("native".to_owned(), 1.0));
        apply_graphics_preset_index(&mut s, 2);
        assert_eq!(s.opts[upscaler_idx].wanted, quality_pick);
        assert_eq!(s.opts[tex_idx].text(s.opts[tex_idx].wanted), "2 levels down");
        assert_eq!(menu::value(&s, &graphics_backup_key("upscaler_mode")), None);
        assert_eq!(menu::value(&s, &graphics_backup_key("texture_detail")).as_deref(), Some("full"));

        // Now mark texture_detail env-fixed before restoring: restore keeps settings.ini
        // untouched for the env-fixed key, while still clearing its backup entry in menu_style.ini.
        let modified_tex_pick = s.opts[tex_idx].wanted;
        s.opts[tex_idx].env = Some(("1 level down".to_owned(), 1.0));
        restore_performance_preset(&mut s);
        assert!(!preset_backup_available(&s));
        assert_eq!(s.opts[tex_idx].wanted, modified_tex_pick);
        assert_eq!(menu::value(&s, &graphics_backup_key("texture_detail")), None);
        assert_eq!(menu::value(&s, GRAPHICS_BACKUP_MARKER), None);
        assert_eq!(menu::value(&s, GRAPHICS_ACTIVE_MARKER), None);

        std::fs::remove_dir_all(&dir).unwrap();
    }
}
