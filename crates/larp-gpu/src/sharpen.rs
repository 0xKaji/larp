//! Sharpening of the upscaled picture, one strength for whichever upscaler
//! answers the title's (the layer's settings, [`ask`]): FSR sharpens with
//! its own RCAS, given the strength in its dispatch (`crate::fsr`); DLSS
//! has no sharpening of its own, so an NVIDIA Image Scaling pass of ours in
//! its sharpen-only mode runs on DLSS's output, in the title's list where
//! the dispatch stands. With the title's own upscaler nothing is sharpened.
//!
//! The title sharpens neither: its FidelityFX dispatch asks for none (the
//! FSR object's sharpness, 0 from its constructor), and its own sharpening
//! pass runs only below upscaler mode 2, so never with TAA2 (6) or
//! FidelityFX (7). Off
//! by default, as on the console.
//!
//! # The pass ([`prepare`] + [`record_prepared`])
//!
//! NVIDIA's sources (Image Scaling SDK 1.0.3, MIT: `nis/LICENSE.txt`),
//! unchanged, `NVSharpen` with the options NVIDIA's `NISOptimizer` gives
//! sharpening alone on its own cards (DLSS runs on no other), compiled by
//! `D3DCompile` at optimization level 3 (`crate::host::compile`, cs_5_1; NIS's
//! HLSL 5 path takes both compilers it may be, Microsoft's and Wine's
//! vkd3d-shader). NIS reads one texture and writes another; [`prepare`] hands
//! DLSS an intermediate UAV texture of ours (resting in
//! `LAYOUT_UNORDERED_ACCESS`, made for the output's size and format) as its
//! direct output, and [`record_prepared`] transitions only that intermediate
//! texture (`UAV -> SRV` before dispatch, `SRV -> UAV` after) while NIS writes
//! straight into the title's output (which never leaves
//! `LAYOUT_UNORDERED_ACCESS`), avoiding a full-resolution `CopyTextureRegion`
//! and `SYNC_ALL` barriers on the title's output. Root
//! signature, pipeline and the shader-visible heap of the two views are
//! ours; the title's next draw or dispatch sets its own again
//! (`crate::draw::State::after_foreign`, as after NGX).
//!
//! The mode follows the context's FFX_HDR. With it the upscaler's output
//! is linear and scene-referred (the title's tone mapping comes after it):
//! NIS's linear HDR mode, which sharpens the square root of the luminance
//! and scales the colour by the change, never below 0, and with no clamp
//! (its clamp, at 12.5, would cut the highlights the tone mapping has yet
//! to compress). Without it the input is in [0, 1], as FSR takes it: the
//! SDR mode, which adds the change to each channel, clamped to [0, 1].
//! Not known: where the title's unexposed values lie against the scale
//! NIS's linear mode is tuned for (1.0 is 80 nits, 12.5 is 1000); its edge
//! threshold and its luminance ramp are absolute, its correction relative.
//!
//! A failure (the compiler, the host's objects, a format the host cannot
//! sample or store) is said once and gives the pass up for the run: the
//! picture stays as DLSS made it.

use std::ffi::c_void;
use std::sync::atomic::{AtomicBool, AtomicU32, AtomicU64, Ordering::Relaxed};
use std::sync::{Mutex, OnceLock};

use windows::Win32::Graphics::Direct3D12::*;
use windows::Win32::Graphics::Dxgi::Common::*;
use windows::core::Interface;

use crate::host::HostList;

/// The strength asked for, 0 (off) to 1, as an `f32`'s bits.
static ASKED: AtomicU32 = AtomicU32::new(0);

/// Asks for a strength, 0 (off) to 1; taken at the next dispatch.
pub fn ask(strength: f64) {
    let s = if strength.is_finite() { strength.clamp(0.0, 1.0) as f32 } else { 0.0 };
    ASKED.store(s.to_bits(), Relaxed);
}

/// The strength asked for, 0 (off) to 1.
pub fn strength() -> f32 {
    f32::from_bits(ASKED.load(Relaxed))
}

const NIS_MAIN: &str = include_str!("nis/NIS_Main.hlsl");
const NIS_SCALER: &str = include_str!("nis/NIS_Scaler.h");

/// `NISOptimizer` (`NIS_Config.h`) for sharpening alone on NVIDIA's cards:
/// 32 by 32 pixels to a group of 128 threads.
const BLOCK: u32 = 32;
const THREADS: u32 = 128;

/// Views in our heap, used as a ring: a pass writes two (our texture's
/// shader view, the output's unordered access view), which last until its
/// list has run.
const VIEWS: u32 = 64;

/// The first subresource, as a barrier's range.
const FIRST: [u32; 6] = [0; 6];

/// Why the pass was given up for the run.
static GIVEN_UP: OnceLock<String> = OnceLock::new();
/// The frame of the last DLSS evaluation ([`record`]; 0: none yet) and
/// whether it was HDR.
static LAST_DLSS: AtomicU64 = AtomicU64::new(0);
static HDR: AtomicBool = AtomicBool::new(false);
/// Passes recorded since the last report; copies of the output made since
/// the start.
static PASSES: AtomicU64 = AtomicU64::new(0);
static MADE: AtomicU64 = AtomicU64::new(0);

fn give_up(why: String) {
    if GIVEN_UP.set(why.clone()).is_ok() {
        tracing::warn!("sharpening: NVIDIA Image Scaling given up for the run; DLSS's picture is not sharpened: {why}");
    }
}

/// `NISConfig` (`NIS_Config.h`), the shader's constants in their order
/// (read by the shader alone, from the bytes).
#[repr(C)]
#[derive(Clone, Copy)]
#[allow(dead_code)]
struct Config {
    detect_ratio: f32,
    detect_thres: f32,
    min_contrast_ratio: f32,
    ratio_norm: f32,
    contrast_boost: f32,
    eps: f32,
    sharp_start_y: f32,
    sharp_scale_y: f32,
    sharp_strength_min: f32,
    sharp_strength_scale: f32,
    sharp_limit_min: f32,
    sharp_limit_scale: f32,
    scale: [f32; 2],
    dst_norm: [f32; 2],
    src_norm: [f32; 2],
    input_viewport: [u32; 4],
    output_viewport: [u32; 4],
    reserved: [f32; 2],
}

/// The constants' 32-bit values.
const CONSTANTS: u32 = (size_of::<Config>() / 4) as u32;
const _: () = assert!(CONSTANTS == 28);

/// `NVSharpenUpdateConfig` (`NIS_Config.h`) for the whole of a `width` x
/// `height` texture, sharpness `sharpness`, linear HDR (`hdr`) or SDR.
fn config(sharpness: f32, width: u32, height: u32, hdr: bool) -> Config {
    let slider = sharpness.clamp(0.0, 1.0) - 0.5;
    // Different scales below and above the middle: 0 sharpens nothing, 1
    // not too much.
    let (max_scale, min_scale, limit_scale) = if slider >= 0.0 { (1.25, 1.25, 1.25) } else { (1.75, 1.0, 1.0) };
    let (detect_thres, min_contrast, max_contrast, start_y, end_y) =
        if hdr { (32.0 / 1024.0, 1.5, 5.0, 0.3, 0.5) } else { (64.0 / 1024.0, 2.0, 10.0, 0.45, 0.9) };
    let (strength_min, strength_max, limit_min, limit_max) = if hdr {
        (
            (0.4 + slider * min_scale * 1.1f32).max(0.0),
            2.2 + slider * max_scale * 1.8,
            (0.10 + slider * limit_scale * 0.28f32).max(0.06),
            0.6 + slider * limit_scale * 0.6,
        )
    } else {
        (
            (0.4 + slider * min_scale * 1.2f32).max(0.0),
            1.6 + slider * max_scale * 1.8,
            (0.14 + slider * limit_scale * 0.32f32).max(0.1),
            0.5 + slider * limit_scale * 0.6,
        )
    };
    let norm = [1.0 / width as f32, 1.0 / height as f32];
    Config {
        detect_ratio: 2.0 * 1127.0 / 1024.0,
        detect_thres,
        min_contrast_ratio: min_contrast,
        ratio_norm: 1.0 / (max_contrast - min_contrast),
        contrast_boost: 1.0,
        eps: 1.0 / 255.0,
        sharp_start_y: start_y,
        sharp_scale_y: 1.0 / (end_y - start_y),
        sharp_strength_min: strength_min,
        sharp_strength_scale: strength_max - strength_min,
        sharp_limit_min: limit_min,
        sharp_limit_scale: limit_max - limit_min,
        scale: [1.0, 1.0],
        dst_norm: norm,
        src_norm: norm,
        input_viewport: [0, 0, width, height],
        output_viewport: [0, 0, width, height],
        reserved: [0.0; 2],
    }
}

/// The shader's source: NIS's options ahead of its main file, its header
/// in the place the main file includes it.
fn source(hdr: bool) -> String {
    let options = format!(
        "#define NIS_SCALER 0\n#define NIS_HDR_MODE {}\n#define NIS_CLAMP_OUTPUT {}\n#define NIS_BLOCK_WIDTH {BLOCK}\n\
         #define NIS_BLOCK_HEIGHT {BLOCK}\n#define NIS_THREAD_GROUP_SIZE {THREADS}\n",
        u8::from(hdr),
        u8::from(!hdr)
    );
    options + &NIS_MAIN.replacen("#include \"NIS_Scaler.h\"", NIS_SCALER, 1)
}

/// What the pass records with: the heap of its views, the root signature,
/// a pipeline for each mode (SDR, linear HDR; made at its first pass, None
/// if it could not be), and our texture.
struct Pass {
    views: ID3D12DescriptorHeap,
    cpu: usize,
    gpu: u64,
    step: u32,
    next: AtomicU32,
    root: ID3D12RootSignature,
    pipelines: [OnceLock<Option<ID3D12PipelineState>>; 2],
    copy: Mutex<Option<ID3D12Resource>>,
}

// SAFETY: D3D12 objects are free-threaded.
unsafe impl Send for Pass {}
// SAFETY: as above.
unsafe impl Sync for Pass {}

fn pass(device: &ID3D12Device) -> Option<&'static Pass> {
    static PASS: OnceLock<Option<Pass>> = OnceLock::new();
    PASS.get_or_init(|| Pass::new(device).map_err(|e| give_up(format!("its heap or root signature ({e})"))).ok())
        .as_ref()
}

impl Pass {
    fn new(device: &ID3D12Device) -> windows::core::Result<Pass> {
        let kind = D3D12_DESCRIPTOR_HEAP_TYPE_CBV_SRV_UAV;
        let range = |kind, at| D3D12_DESCRIPTOR_RANGE {
            RangeType: kind,
            NumDescriptors: 1,
            BaseShaderRegister: 0,
            RegisterSpace: 0,
            OffsetInDescriptorsFromTableStart: at,
        };
        // t0, then u0.
        let ranges = [range(D3D12_DESCRIPTOR_RANGE_TYPE_SRV, 0), range(D3D12_DESCRIPTOR_RANGE_TYPE_UAV, 1)];
        let params = [
            crate::host::root_param_constants(0, CONSTANTS),
            D3D12_ROOT_PARAMETER {
                ParameterType: D3D12_ROOT_PARAMETER_TYPE_DESCRIPTOR_TABLE,
                Anonymous: D3D12_ROOT_PARAMETER_0 {
                    DescriptorTable: D3D12_ROOT_DESCRIPTOR_TABLE {
                        NumDescriptorRanges: ranges.len() as u32,
                        pDescriptorRanges: ranges.as_ptr(),
                    },
                },
                ShaderVisibility: D3D12_SHADER_VISIBILITY_ALL,
            },
        ];
        // s0: NIS's `samplerLinearClamp`.
        let sampler = D3D12_STATIC_SAMPLER_DESC {
            Filter: D3D12_FILTER_MIN_MAG_MIP_LINEAR,
            AddressU: D3D12_TEXTURE_ADDRESS_MODE_CLAMP,
            AddressV: D3D12_TEXTURE_ADDRESS_MODE_CLAMP,
            AddressW: D3D12_TEXTURE_ADDRESS_MODE_CLAMP,
            ComparisonFunc: D3D12_COMPARISON_FUNC_NEVER,
            MaxLOD: f32::MAX,
            ShaderRegister: 0,
            RegisterSpace: 0,
            ShaderVisibility: D3D12_SHADER_VISIBILITY_ALL,
            ..Default::default()
        };
        let desc = D3D12_ROOT_SIGNATURE_DESC {
            NumParameters: params.len() as u32,
            pParameters: params.as_ptr(),
            NumStaticSamplers: 1,
            pStaticSamplers: &sampler,
            Flags: D3D12_ROOT_SIGNATURE_FLAG_NONE,
        };
        // SAFETY: the description points at the live parameters, ranges and
        // sampler; the blob's bytes are used before it is dropped; plain
        // heap creation and queries.
        unsafe {
            let mut blob: Option<windows::Win32::Graphics::Direct3D::ID3DBlob> = None;
            D3D12SerializeRootSignature(&desc, D3D_ROOT_SIGNATURE_VERSION_1, &mut blob, None)?;
            let blob = blob.ok_or_else(windows::core::Error::empty)?;
            let bytes = std::slice::from_raw_parts(blob.GetBufferPointer().cast::<u8>(), blob.GetBufferSize());
            let root: ID3D12RootSignature = device.CreateRootSignature(0, bytes)?;
            let views: ID3D12DescriptorHeap = device.CreateDescriptorHeap(&D3D12_DESCRIPTOR_HEAP_DESC {
                Type: kind,
                NumDescriptors: VIEWS,
                Flags: D3D12_DESCRIPTOR_HEAP_FLAG_SHADER_VISIBLE,
                NodeMask: 0,
            })?;
            Ok(Pass {
                cpu: views.GetCPUDescriptorHandleForHeapStart().ptr,
                gpu: views.GetGPUDescriptorHandleForHeapStart().ptr,
                step: device.GetDescriptorHandleIncrementSize(kind),
                views,
                next: AtomicU32::new(0),
                root,
                pipelines: [OnceLock::new(), OnceLock::new()],
                copy: Mutex::new(None),
            })
        }
    }

    /// The pipeline of the linear HDR mode (`hdr`) or the SDR one.
    fn pipeline(&self, device: &ID3D12Device, hdr: bool) -> Option<&ID3D12PipelineState> {
        self.pipelines[usize::from(hdr)]
            .get_or_init(|| {
                let made = self.make(device, hdr);
                made.map_err(|e| give_up(format!("its pipeline, HDR {hdr} ({e})"))).ok()
            })
            .as_ref()
    }

    fn make(&self, device: &ID3D12Device, hdr: bool) -> windows::core::Result<ID3D12PipelineState> {
        use windows::core::s;
        let code = crate::host::compile(&source(hdr), s!("main"), s!("cs_5_1"))?;
        // SAFETY: the description points at the live code and root
        // signature through the call.
        unsafe {
            device.CreateComputePipelineState(&D3D12_COMPUTE_PIPELINE_STATE_DESC {
                pRootSignature: std::mem::transmute_copy(&self.root),
                CS: D3D12_SHADER_BYTECODE { pShaderBytecode: code.as_ptr().cast(), BytecodeLength: code.len() },
                ..Default::default()
            })
        }
    }

    /// Our texture for an output of `desc`: the one there is if it has the
    /// output's size and format, else a new one in the common layout.
    fn copy(&self, device: &ID3D12Device, desc: &D3D12_RESOURCE_DESC, hdr: bool) -> Option<ID3D12Resource> {
        let mut copy = self.copy.lock().unwrap_or_else(|e| e.into_inner());
        if let Some(c) = copy.as_ref() {
            // SAFETY: a live resource.
            let d = unsafe { c.GetDesc() };
            if (d.Width, d.Height, d.Format) == (desc.Width, desc.Height, desc.Format) {
                return Some(c.clone());
            }
        }
        if desc.Dimension != D3D12_RESOURCE_DIMENSION_TEXTURE2D || desc.DepthOrArraySize != 1 || desc.SampleDesc.Count != 1 {
            give_up(format!("the output is no plain 2D texture ({desc:?})"));
            return None;
        }
        if !usable(device, desc.Format) {
            give_up(format!("the output's format {} cannot be sampled and stored by shaders on this host", desc.Format.0));
            return None;
        }
        let made_desc = D3D12_RESOURCE_DESC {
            MipLevels: 1,
            Alignment: 0,
            Layout: D3D12_TEXTURE_LAYOUT_UNKNOWN,
            Flags: D3D12_RESOURCE_FLAG_ALLOW_UNORDERED_ACCESS,
            ..*desc
        };
        let heap = D3D12_HEAP_PROPERTIES { Type: D3D12_HEAP_TYPE_DEFAULT, ..Default::default() };
        let mut made: Option<ID3D12Resource> = None;
        // SAFETY: plain creation of a texture; starts in UNORDERED_ACCESS so
        // DLSS can write directly into it without a copy or transition.
        let result = unsafe {
            device.CreateCommittedResource(
                &heap,
                D3D12_HEAP_FLAG_NONE,
                &made_desc,
                D3D12_RESOURCE_STATE_UNORDERED_ACCESS,
                None,
                &mut made,
            )
        };
        let made = match (result, made) {
            (Ok(()), Some(t)) => t,
            (result, _) => {
                give_up(format!("a copy of the output ({}x{}, format {}: {result:?})", desc.Width, desc.Height, desc.Format.0));
                return None;
            }
        };
        crate::hostmem::committed(crate::hostmem::Pool::Sharpen, &heap, &made);
        crate::residency::set_resource(device, &made, crate::residency::Priority::Critical);
        MADE.fetch_add(1, Relaxed);
        tracing::info!(
            size = format_args!("{}x{}", desc.Width, desc.Height),
            format = desc.Format.0,
            mode = if hdr { "linear HDR" } else { "SDR" },
            strength = strength(),
            "sharpening: NVIDIA Image Scaling on DLSS's picture; a copy of the output made for its size and format"
        );
        *copy = Some(made.clone());
        Some(made)
    }
}

/// Whether shaders on the host can sample `format` and store to it through
/// a typed unordered access view.
fn usable(device: &ID3D12Device, format: DXGI_FORMAT) -> bool {
    let mut support = D3D12_FEATURE_DATA_FORMAT_SUPPORT { Format: format, ..Default::default() };
    // SAFETY: a plain query into a struct of its size.
    let asked = unsafe {
        device.CheckFeatureSupport(D3D12_FEATURE_FORMAT_SUPPORT, (&raw mut support).cast(), size_of_val(&support) as u32)
    };
    asked.is_ok()
        && support.Support1.0 & D3D12_FORMAT_SUPPORT1_SHADER_SAMPLE.0 != 0
        && support.Support1.0 & D3D12_FORMAT_SUPPORT1_TYPED_UNORDERED_ACCESS_VIEW.0 != 0
        && support.Support2.0 & D3D12_FORMAT_SUPPORT2_UAV_TYPED_STORE.0 != 0
}

/// Prepared zero-copy sharpening target handed to DLSS before `ngx.evaluate`:
/// DLSS writes directly into `copy` (resting in `LAYOUT_UNORDERED_ACCESS`),
/// and [`record_prepared`] then sharpens from `copy` straight into the title's
/// `output`, eliminating the per-frame full-resolution `CopyTextureRegion` and
/// both `SYNC_ALL` barrier pairs.
pub(crate) struct Prepared {
    pass: &'static Pass,
    pipeline: &'static ID3D12PipelineState,
    copy: ID3D12Resource,
    format: DXGI_FORMAT,
    width: u32,
    height: u32,
    strength: f32,
}

impl Prepared {
    /// Raw `ID3D12Resource*` of the intermediate UAV texture for DLSS's `Output`
    /// parameter.
    pub(crate) fn copy_raw(&self) -> *mut c_void {
        self.copy.as_raw()
    }

    /// Keeps the intermediate texture alive for the lifetime of `list`.
    pub(crate) fn keep_on(&self, list: &HostList) {
        list.keep(&self.copy);
    }
}

/// Checks whether NIS sharpening should run for this DLSS evaluation and, if
/// so, returns a [`Prepared`] intermediate UAV texture matching `output`'s size
/// and format so DLSS can write directly into it (zero-copy).
pub(crate) fn prepare(output: *mut c_void, hdr: bool) -> Option<Prepared> {
    LAST_DLSS.store(crate::frame::current().max(1), Relaxed);
    HDR.store(hdr, Relaxed);
    let strength = strength();
    if strength <= 0.0 || GIVEN_UP.get().is_some() {
        return None;
    }
    // SAFETY: the host texture of the title's output, alive while the
    // title's resource is, through this call.
    let output = unsafe { ID3D12Resource::from_raw_borrowed(&output) }?;
    let host = crate::host::host()?;
    let pass = pass(&host.device)?;
    let pipeline = pass.pipeline(&host.device, hdr)?;
    // SAFETY: a live resource.
    let desc = unsafe { output.GetDesc() };
    let copy = pass.copy(&host.device, &desc, hdr)?;
    Some(Prepared {
        pass,
        pipeline,
        copy,
        format: desc.Format,
        width: desc.Width as u32,
        height: desc.Height,
        strength,
    })
}

/// Records the NIS sharpening compute pass directly from `prepared.copy` (just
/// written by DLSS in `LAYOUT_UNORDERED_ACCESS`) into the title's `output`
/// (which stays in `LAYOUT_UNORDERED_ACCESS` throughout, requiring zero copies
/// and zero barriers on `output`).
pub(crate) fn record_prepared(
    list: &HostList,
    state: &mut crate::draw::State,
    output: *mut c_void,
    hdr: bool,
    prepared: Prepared,
) {
    // SAFETY: the host texture of the title's output, alive while the
    // title's resource is, through this call.
    let Some(output) = (unsafe { ID3D12Resource::from_raw_borrowed(&output) }) else { return };
    let Some(host) = crate::host::host() else { return };
    let Prepared { pass, pipeline, copy, format, width, height, strength } = prepared;
    let constants = config(strength, width, height, hdr);
    let slot = pass.next.fetch_add(1, Relaxed) % (VIEWS / 2) * 2;
    let cpu = |at: u32| D3D12_CPU_DESCRIPTOR_HANDLE { ptr: pass.cpu + ((slot + at) * pass.step) as usize };
    let read = D3D12_SHADER_RESOURCE_VIEW_DESC {
        Format: format,
        ViewDimension: D3D12_SRV_DIMENSION_TEXTURE2D,
        Shader4ComponentMapping: D3D12_DEFAULT_SHADER_4_COMPONENT_MAPPING,
        Anonymous: D3D12_SHADER_RESOURCE_VIEW_DESC_0 {
            Texture2D: D3D12_TEX2D_SRV { MostDetailedMip: 0, MipLevels: 1, ..Default::default() },
        },
    };
    let write = D3D12_UNORDERED_ACCESS_VIEW_DESC {
        Format: format,
        ViewDimension: D3D12_UAV_DIMENSION_TEXTURE2D,
        Anonymous: D3D12_UNORDERED_ACCESS_VIEW_DESC_0 { Texture2D: D3D12_TEX2D_UAV { MipSlice: 0, PlaneSlice: 0 } },
    };
    let [copy_to_srv, copy_to_uav] = crate::barriers::uav_to_compute_srv(&copy, FIRST);
    crate::cardzones::own(list, "layer: NIS sharpening of DLSS's picture");
    #[cfg(feature = "diagnostics")]
    list.note_op(|| "NIS sharpening (ours, zero-copy): DLSS wrote scratch UAV, sharpened directly into output".to_owned());
    let l = &list.list;
    // SAFETY: an open list; slots of our heap; `output` is live in UAV and
    // `copy` is kept on `list`; our heap, root signature and pipeline live for
    // the process; constants match the root signature's count.
    unsafe {
        host.device.CreateShaderResourceView(&copy, Some(&read), cpu(0));
        crate::shows::wrote(cpu(0), Some(&copy), "as NIS's view of DLSS's direct output");
        host.device.CreateUnorderedAccessView(output, None::<&ID3D12Resource>, Some(&write), cpu(1));
        crate::shows::wrote(cpu(1), Some(output), "as NIS's view of the upscaled picture");
        crate::barriers::record_textures(l, &[copy_to_srv]);
        l.SetDescriptorHeaps(&[Some(pass.views.clone())]);
        l.SetComputeRootSignature(&pass.root);
        l.SetPipelineState(pipeline);
        l.SetComputeRoot32BitConstants(0, CONSTANTS, (&raw const constants).cast(), 0);
        l.SetComputeRootDescriptorTable(1, D3D12_GPU_DESCRIPTOR_HANDLE { ptr: pass.gpu + u64::from(slot * pass.step) });
        l.Dispatch(width.div_ceil(BLOCK), height.div_ceil(BLOCK), 1);
        crate::barriers::record_textures(l, &[copy_to_uav]);
    }
    list.keep(&copy);
    state.after_foreign(list);
    PASSES.fetch_add(1, Relaxed);
}

/// For the settings menu: which sharpener runs, or why none.
pub fn status() -> String {
    if strength() <= 0.0 {
        return larp_core::i18n::text("status.sharpen_off").to_owned();
    }
    if let Some(why) = GIVEN_UP.get() {
        return larp_core::i18n::format("status.sharpen_nis_failed", &[why]);
    }
    match crate::dlss::upscaler() {
        crate::dlss::DLSS if LAST_DLSS.load(Relaxed) != 0 => {
            let mode = if HDR.load(Relaxed) {
                larp_core::i18n::text("status.sharpen_mode_hdr")
            } else {
                "SDR"
            };
            larp_core::i18n::format("status.sharpen_nis_mode", &[&mode])
        }
        crate::dlss::DLSS => larp_core::i18n::text("status.sharpen_nis").to_owned(),
        crate::dlss::FSR => larp_core::i18n::text("status.sharpen_fsr").to_owned(),
        _ => larp_core::i18n::text("status.sharpen_title_unsupported").to_owned(),
    }
}

/// The report's line (diagnostics builds), once DLSS has evaluated.
#[cfg(feature = "diagnostics")]
pub(crate) fn report(frames: f64) {
    if LAST_DLSS.load(Relaxed) == 0 {
        return;
    }
    tracing::debug!(
        "  sharpening (NIS on DLSS's picture) per frame: {:.2} passes; strength {:.2}; since the start {} copies of the \
         output made{}",
        PASSES.swap(0, Relaxed) as f64 / frames,
        strength(),
        MADE.load(Relaxed),
        GIVEN_UP.get().map_or(String::new(), |why| format!("; given up: {why}")),
    );
}

#[cfg(test)]
mod tests {
    use super::*;

    fn make_texture(
        device: &ID3D12Device,
        width: u32,
        height: u32,
        format: DXGI_FORMAT,
        flags: D3D12_RESOURCE_FLAGS,
        initial: D3D12_RESOURCE_STATES,
    ) -> ID3D12Resource {
        let desc = D3D12_RESOURCE_DESC {
            Dimension: D3D12_RESOURCE_DIMENSION_TEXTURE2D,
            Alignment: 0,
            Width: u64::from(width),
            Height: height,
            DepthOrArraySize: 1,
            MipLevels: 1,
            Format: format,
            SampleDesc: DXGI_SAMPLE_DESC { Count: 1, Quality: 0 },
            Layout: D3D12_TEXTURE_LAYOUT_UNKNOWN,
            Flags: flags,
        };
        let heap = D3D12_HEAP_PROPERTIES { Type: D3D12_HEAP_TYPE_DEFAULT, ..Default::default() };
        let mut res: Option<ID3D12Resource> = None;
        // SAFETY: plain texture creation on live device.
        unsafe {
            device
                .CreateCommittedResource(&heap, D3D12_HEAP_FLAG_NONE, &desc, initial, None, &mut res)
                .expect("CreateCommittedResource texture");
        }
        res.expect("texture")
    }

    fn make_buffer(device: &ID3D12Device, bytes: u64, heap_type: D3D12_HEAP_TYPE, initial: D3D12_RESOURCE_STATES) -> ID3D12Resource {
        let desc = D3D12_RESOURCE_DESC {
            Dimension: D3D12_RESOURCE_DIMENSION_BUFFER,
            Alignment: 0,
            Width: bytes,
            Height: 1,
            DepthOrArraySize: 1,
            MipLevels: 1,
            Format: DXGI_FORMAT_UNKNOWN,
            SampleDesc: DXGI_SAMPLE_DESC { Count: 1, Quality: 0 },
            Layout: D3D12_TEXTURE_LAYOUT_ROW_MAJOR,
            Flags: D3D12_RESOURCE_FLAG_NONE,
        };
        let heap = D3D12_HEAP_PROPERTIES { Type: heap_type, ..Default::default() };
        let mut res: Option<ID3D12Resource> = None;
        // SAFETY: plain buffer creation on live device.
        unsafe {
            device
                .CreateCommittedResource(&heap, D3D12_HEAP_FLAG_NONE, &desc, initial, None, &mut res)
                .expect("CreateCommittedResource buffer");
        }
        res.expect("buffer")
    }

    fn aligned_row_pitch(width: u32, bpp: u32) -> u32 {
        (width * bpp).div_ceil(D3D12_TEXTURE_DATA_PITCH_ALIGNMENT) * D3D12_TEXTURE_DATA_PITCH_ALIGNMENT
    }

    fn upload_rgba8(host: &crate::host::Host, dst: &ID3D12Resource, dst_state: D3D12_RESOURCE_STATES, width: u32, height: u32, data: &[u8]) {
        let row_pitch = aligned_row_pitch(width, 4);
        let total = u64::from(row_pitch) * u64::from(height);
        let upload = make_buffer(&host.device, total, D3D12_HEAP_TYPE_UPLOAD, D3D12_RESOURCE_STATE_GENERIC_READ);
        // SAFETY: valid mapped upload buffer.
        unsafe {
            let mut ptr = std::ptr::null_mut();
            upload.Map(0, None, Some(&mut ptr)).expect("map upload");
            let dst_slice = std::slice::from_raw_parts_mut(ptr.cast::<u8>(), total as usize);
            for y in 0..height as usize {
                let src_row = &data[y * (width as usize * 4)..(y + 1) * (width as usize * 4)];
                let dst_row = &mut dst_slice[y * row_pitch as usize..y * row_pitch as usize + width as usize * 4];
                dst_row.copy_from_slice(src_row);
            }
            upload.Unmap(0, None);
        }
        let list = host.new_list().expect("upload list");
        let l = &list.list;
        let src_loc = D3D12_TEXTURE_COPY_LOCATION {
            pResource: std::mem::ManuallyDrop::new(Some(upload.clone())),
            Type: D3D12_TEXTURE_COPY_TYPE_PLACED_FOOTPRINT,
            Anonymous: D3D12_TEXTURE_COPY_LOCATION_0 {
                PlacedFootprint: D3D12_PLACED_SUBRESOURCE_FOOTPRINT {
                    Offset: 0,
                    Footprint: D3D12_SUBRESOURCE_FOOTPRINT {
                        Format: DXGI_FORMAT_R8G8B8A8_UNORM,
                        Width: width,
                        Height: height,
                        Depth: 1,
                        RowPitch: row_pitch,
                    },
                },
            },
        };
        let dst_loc = D3D12_TEXTURE_COPY_LOCATION {
            pResource: std::mem::ManuallyDrop::new(Some(dst.clone())),
            Type: D3D12_TEXTURE_COPY_TYPE_SUBRESOURCE_INDEX,
            Anonymous: D3D12_TEXTURE_COPY_LOCATION_0 { SubresourceIndex: 0 },
        };
        // SAFETY: valid live resources and command list.
        unsafe {
            if dst_state != D3D12_RESOURCE_STATE_COPY_DEST {
                l.ResourceBarrier(&[crate::host::transition(dst, dst_state, D3D12_RESOURCE_STATE_COPY_DEST)]);
            }
            l.CopyTextureRegion(&dst_loc, 0, 0, 0, &src_loc, None);
            if dst_state != D3D12_RESOURCE_STATE_COPY_DEST {
                l.ResourceBarrier(&[crate::host::transition(dst, D3D12_RESOURCE_STATE_COPY_DEST, dst_state)]);
            }
            std::mem::ManuallyDrop::drop(&mut { src_loc }.pResource);
            std::mem::ManuallyDrop::drop(&mut { dst_loc }.pResource);
        }
        list.keep(&upload);
        list.close();
        host.execute(&[&list]);
    }

    fn readback_rgba8(host: &crate::host::Host, src: &ID3D12Resource, src_state: D3D12_RESOURCE_STATES, width: u32, height: u32) -> Vec<u8> {
        let row_pitch = aligned_row_pitch(width, 4);
        let total = u64::from(row_pitch) * u64::from(height);
        let rb = make_buffer(&host.device, total, D3D12_HEAP_TYPE_READBACK, D3D12_RESOURCE_STATE_COPY_DEST);
        let list = host.new_list().expect("readback list");
        let l = &list.list;
        let dst_loc = D3D12_TEXTURE_COPY_LOCATION {
            pResource: std::mem::ManuallyDrop::new(Some(rb.clone())),
            Type: D3D12_TEXTURE_COPY_TYPE_PLACED_FOOTPRINT,
            Anonymous: D3D12_TEXTURE_COPY_LOCATION_0 {
                PlacedFootprint: D3D12_PLACED_SUBRESOURCE_FOOTPRINT {
                    Offset: 0,
                    Footprint: D3D12_SUBRESOURCE_FOOTPRINT {
                        Format: DXGI_FORMAT_R8G8B8A8_UNORM,
                        Width: width,
                        Height: height,
                        Depth: 1,
                        RowPitch: row_pitch,
                    },
                },
            },
        };
        let src_loc = D3D12_TEXTURE_COPY_LOCATION {
            pResource: std::mem::ManuallyDrop::new(Some(src.clone())),
            Type: D3D12_TEXTURE_COPY_TYPE_SUBRESOURCE_INDEX,
            Anonymous: D3D12_TEXTURE_COPY_LOCATION_0 { SubresourceIndex: 0 },
        };
        // SAFETY: valid live resources and command list.
        unsafe {
            l.ResourceBarrier(&[crate::host::transition(src, src_state, D3D12_RESOURCE_STATE_COPY_SOURCE)]);
            l.CopyTextureRegion(&dst_loc, 0, 0, 0, &src_loc, None);
            l.ResourceBarrier(&[crate::host::transition(src, D3D12_RESOURCE_STATE_COPY_SOURCE, src_state)]);
            std::mem::ManuallyDrop::drop(&mut { dst_loc }.pResource);
            std::mem::ManuallyDrop::drop(&mut { src_loc }.pResource);
        }
        list.keep(&rb);
        list.close();
        host.execute(&[&list]);

        let mut out = vec![0u8; (width * height * 4) as usize];
        // SAFETY: GPU execution finished; valid readback mapping.
        unsafe {
            let mut ptr = std::ptr::null_mut();
            rb.Map(0, None, Some(&mut ptr)).expect("map readback");
            let src_slice = std::slice::from_raw_parts(ptr.cast::<u8>(), total as usize);
            for y in 0..height as usize {
                let src_row = &src_slice[y * row_pitch as usize..y * row_pitch as usize + width as usize * 4];
                let dst_row = &mut out[y * (width as usize * 4)..(y + 1) * (width as usize * 4)];
                dst_row.copy_from_slice(src_row);
            }
            rb.Unmap(0, None);
        }
        out
    }

    fn record_legacy_copy_sharpen(
        host: &crate::host::Host,
        list: &HostList,
        pass: &Pass,
        pipeline: &ID3D12PipelineState,
        legacy_copy: &ID3D12Resource,
        output: &ID3D12Resource,
        width: u32,
        height: u32,
        format: DXGI_FORMAT,
        strength: f32,
        hdr: bool,
    ) {
        use crate::barriers::{ACCESS_COPY_DEST, ACCESS_COPY_SOURCE, LAYOUT_COMMON, LAYOUT_UNORDERED_ACCESS};
        let constants = config(strength, width, height, hdr);
        let slot = pass.next.fetch_add(1, Relaxed) % (VIEWS / 2) * 2;
        let cpu = |at: u32| D3D12_CPU_DESCRIPTOR_HANDLE { ptr: pass.cpu + ((slot + at) * pass.step) as usize };
        let read = D3D12_SHADER_RESOURCE_VIEW_DESC {
            Format: format,
            ViewDimension: D3D12_SRV_DIMENSION_TEXTURE2D,
            Shader4ComponentMapping: D3D12_DEFAULT_SHADER_4_COMPONENT_MAPPING,
            Anonymous: D3D12_SHADER_RESOURCE_VIEW_DESC_0 {
                Texture2D: D3D12_TEX2D_SRV { MostDetailedMip: 0, MipLevels: 1, ..Default::default() },
            },
        };
        let write = D3D12_UNORDERED_ACCESS_VIEW_DESC {
            Format: format,
            ViewDimension: D3D12_UAV_DIMENSION_TEXTURE2D,
            Anonymous: D3D12_UNORDERED_ACCESS_VIEW_DESC_0 { Texture2D: D3D12_TEX2D_UAV { MipSlice: 0, PlaneSlice: 0 } },
        };
        let [output_there, output_back] = crate::barriers::around(output, FIRST, LAYOUT_UNORDERED_ACCESS, ACCESS_COPY_SOURCE);
        let [copy_there, copy_back] = crate::barriers::around(legacy_copy, FIRST, LAYOUT_COMMON, ACCESS_COPY_DEST);
        let loc = |r: &ID3D12Resource| D3D12_TEXTURE_COPY_LOCATION {
            pResource: std::mem::ManuallyDrop::new(Some(r.clone())),
            Type: D3D12_TEXTURE_COPY_TYPE_SUBRESOURCE_INDEX,
            Anonymous: D3D12_TEXTURE_COPY_LOCATION_0 { SubresourceIndex: 0 },
        };
        let l = &list.list;
        // SAFETY: valid live resources and command list.
        unsafe {
            host.device.CreateShaderResourceView(legacy_copy, Some(&read), cpu(0));
            host.device.CreateUnorderedAccessView(output, None::<&ID3D12Resource>, Some(&write), cpu(1));
            crate::barriers::record_textures(l, &[output_there, copy_there]);
            let dst_loc = loc(legacy_copy);
            let src_loc = loc(output);
            l.CopyTextureRegion(&dst_loc, 0, 0, 0, &src_loc, None);
            std::mem::ManuallyDrop::drop(&mut { dst_loc }.pResource);
            std::mem::ManuallyDrop::drop(&mut { src_loc }.pResource);
            crate::barriers::record_textures(l, &[output_back, copy_back]);
            l.SetDescriptorHeaps(&[Some(pass.views.clone())]);
            l.SetComputeRootSignature(&pass.root);
            l.SetPipelineState(pipeline);
            l.SetComputeRoot32BitConstants(0, CONSTANTS, (&raw const constants).cast(), 0);
            l.SetComputeRootDescriptorTable(1, D3D12_GPU_DESCRIPTOR_HANDLE { ptr: pass.gpu + u64::from(slot * pass.step) });
            l.Dispatch(width.div_ceil(BLOCK), height.div_ceil(BLOCK), 1);
        }
    }

    #[test]
    #[ignore = "requires a D3D12 device"]
    fn live_zerocopy_nis_dispatch_and_readback_on_hardware() {
        let host = crate::host::host().expect("D3D12 host");
        ask(0.35);

        // 1. Verify both HDR and SDR NIS pipelines prepare zero-copy UAV and
        //    execute cleanly at 1920x1080 with narrow compute barriers.
        let hdr_output = make_texture(
            &host.device,
            1920,
            1080,
            DXGI_FORMAT_R16G16B16A16_FLOAT,
            D3D12_RESOURCE_FLAG_ALLOW_UNORDERED_ACCESS,
            D3D12_RESOURCE_STATE_UNORDERED_ACCESS,
        );
        for hdr in [true, false] {
            let prepared = prepare(hdr_output.as_raw(), hdr).expect("prepare NIS zero-copy");
            assert_ne!(prepared.copy_raw(), hdr_output.as_raw());
            // SAFETY: live resource created with ALLOW_UNORDERED_ACCESS.
            let copy_desc = unsafe { prepared.copy.GetDesc() };
            assert_ne!(copy_desc.Flags & D3D12_RESOURCE_FLAG_ALLOW_UNORDERED_ACCESS, D3D12_RESOURCE_FLAG_NONE);

            let list = host.new_list().expect("host list");
            let mut state = crate::draw::State::default();
            record_prepared(&list, &mut state, hdr_output.as_raw(), hdr, prepared);
            list.close();
            host.execute(&[&list]);
        }

        // 2. Output readback equivalence check: synthetic checkerboard+edge image at 256x256
        //    comparing legacy (CopyTextureRegion + SYNC_ALL) vs zero-copy narrow barriers.
        let (w, h) = (256u32, 256u32);
        let mut pattern = vec![0u8; (w * h * 4) as usize];
        for y in 0..h {
            for x in 0..w {
                let i = ((y * w + x) * 4) as usize;
                let edge = if ((x / 16) + (y / 16)) % 2 == 0 { 220u8 } else { 40u8 };
                pattern[i] = edge.wrapping_add((x & 31) as u8);
                pattern[i + 1] = edge.wrapping_add((y & 31) as u8);
                pattern[i + 2] = if (x + y) % 7 == 0 { 250 } else { 80 };
                pattern[i + 3] = 255;
            }
        }
        let sdr_out_pr = make_texture(
            &host.device,
            w,
            h,
            DXGI_FORMAT_R8G8B8A8_UNORM,
            D3D12_RESOURCE_FLAG_ALLOW_UNORDERED_ACCESS,
            D3D12_RESOURCE_STATE_UNORDERED_ACCESS,
        );
        let sdr_out_legacy = make_texture(
            &host.device,
            w,
            h,
            DXGI_FORMAT_R8G8B8A8_UNORM,
            D3D12_RESOURCE_FLAG_ALLOW_UNORDERED_ACCESS,
            D3D12_RESOURCE_STATE_UNORDERED_ACCESS,
        );
        let legacy_copy = make_texture(
            &host.device,
            w,
            h,
            DXGI_FORMAT_R8G8B8A8_UNORM,
            D3D12_RESOURCE_FLAG_NONE,
            D3D12_RESOURCE_STATE_COMMON,
        );
        let p = pass(&host.device).expect("NIS pass");
        let sdr_pso = p.pipeline(&host.device, false).expect("NIS SDR PSO");

        // PR zero-copy path: DLSS writes directly into `prepared.copy`, then NIS sharpens into `sdr_out_pr`.
        let prepared = prepare(sdr_out_pr.as_raw(), false).expect("prepare SDR NIS");
        upload_rgba8(host, &prepared.copy, D3D12_RESOURCE_STATE_UNORDERED_ACCESS, w, h, &pattern);
        {
            let list = host.new_list().expect("pr nis list");
            let mut state = crate::draw::State::default();
            record_prepared(&list, &mut state, sdr_out_pr.as_raw(), false, prepared);
            list.close();
            host.execute(&[&list]);
        }
        let pr_pixels = readback_rgba8(host, &sdr_out_pr, D3D12_RESOURCE_STATE_UNORDERED_ACCESS, w, h);

        // Legacy path: DLSS writes into `sdr_out_legacy`, then NIS copies to `legacy_copy` and sharpens back.
        upload_rgba8(host, &sdr_out_legacy, D3D12_RESOURCE_STATE_UNORDERED_ACCESS, w, h, &pattern);
        {
            let list = host.new_list().expect("legacy nis list");
            record_legacy_copy_sharpen(
                host,
                &list,
                p,
                sdr_pso,
                &legacy_copy,
                &sdr_out_legacy,
                w,
                h,
                DXGI_FORMAT_R8G8B8A8_UNORM,
                0.35,
                false,
            );
            list.close();
            host.execute(&[&list]);
        }
        let legacy_pixels = readback_rgba8(host, &sdr_out_legacy, D3D12_RESOURCE_STATE_UNORDERED_ACCESS, w, h);

        assert_ne!(pr_pixels, pattern, "NIS pass must actually sharpen the image");
        let max_diff = pr_pixels
            .iter()
            .zip(legacy_pixels.iter())
            .map(|(&a, &b)| a.abs_diff(b))
            .max()
            .unwrap_or(0);
        println!("NIS zero-copy readback equivalence (256x256 SDR): max_diff={max_diff}");
        assert_eq!(max_diff, 0, "zero-copy NIS output diverged from legacy copy path: max_diff={max_diff}");
    }

    #[test]
    #[ignore = "manual GPU A/B benchmark"]
    fn benchmark_nis_zerocopy_ab_on_hardware() {
        let host = crate::host::host().expect("D3D12 host");
        let (_, freq) = host.queue_clock(crate::queues::GRAPHICS).expect("GPU timestamp frequency");
        ask(0.35);
        let p = pass(&host.device).expect("NIS pass");

        let mut qheap: Option<ID3D12QueryHeap> = None;
        // SAFETY: plain timestamp query heap.
        unsafe {
            host.device
                .CreateQueryHeap(
                    &D3D12_QUERY_HEAP_DESC {
                        Type: D3D12_QUERY_HEAP_TYPE_TIMESTAMP,
                        Count: 2,
                        NodeMask: 0,
                    },
                    &mut qheap,
                )
                .expect("CreateQueryHeap");
        }
        let qheap = qheap.expect("query heap");
        let qbuf = make_buffer(&host.device, 16, D3D12_HEAP_TYPE_READBACK, D3D12_RESOURCE_STATE_COPY_DEST);

        let read_gpu_us = |qbuf: &ID3D12Resource| -> f64 {
            // SAFETY: GPU finished executing; read two u64 timestamps.
            unsafe {
                let mut ptr = std::ptr::null_mut();
                qbuf.Map(0, None, Some(&mut ptr)).expect("map qbuf");
                let ts = std::slice::from_raw_parts(ptr.cast::<u64>(), 2);
                let dt = ts[1].saturating_sub(ts[0]);
                qbuf.Unmap(0, None);
                dt as f64 * 1_000_000.0 / freq as f64
            }
        };

        for (label, format, hdr) in [
            ("1920x1080 HDR (R16G16B16A16_FLOAT)", DXGI_FORMAT_R16G16B16A16_FLOAT, true),
            ("1920x1080 SDR (R8G8B8A8_UNORM)", DXGI_FORMAT_R8G8B8A8_UNORM, false),
        ] {
            let (w, h) = (1920u32, 1080u32);
            let out_pr = make_texture(
                &host.device,
                w,
                h,
                format,
                D3D12_RESOURCE_FLAG_ALLOW_UNORDERED_ACCESS,
                D3D12_RESOURCE_STATE_UNORDERED_ACCESS,
            );
            let out_legacy = make_texture(
                &host.device,
                w,
                h,
                format,
                D3D12_RESOURCE_FLAG_ALLOW_UNORDERED_ACCESS,
                D3D12_RESOURCE_STATE_UNORDERED_ACCESS,
            );
            let legacy_copy = make_texture(&host.device, w, h, format, D3D12_RESOURCE_FLAG_NONE, D3D12_RESOURCE_STATE_COMMON);
            // Verify D3D12 resource accounting: compare driver allocation size of the
            // legacy `FLAG_NONE` intermediate copy vs the zero-copy `ALLOW_UNORDERED_ACCESS`
            // intermediate texture to measure any actual VRAM delta directly.
            let prepared_probe = prepare(out_pr.as_raw(), hdr).expect("prepare VRAM probe");
            // SAFETY: live D3D12 resources and device.
            let (leg_alloc, pr_alloc) = unsafe {
                let d_leg = legacy_copy.GetDesc();
                let d_pr = prepared_probe.copy.GetDesc();
                (
                    host.device.GetResourceAllocationInfo(0, &[d_leg]).SizeInBytes,
                    host.device.GetResourceAllocationInfo(0, &[d_pr]).SizeInBytes,
                )
            };
            let vram_delta = pr_alloc as i64 - leg_alloc as i64;
            println!(
                "NIS {label} intermediate VRAM accounting: legacy={leg_alloc} B vs zero-copy={pr_alloc} B (delta={vram_delta:+} B)"
            );
            let pso = p.pipeline(&host.device, hdr).expect("NIS PSO");

            const WARMUP: usize = 10;
            const ITERS: usize = 60;
            let (mut leg_cpu, mut pr_cpu) = (Vec::with_capacity(ITERS), Vec::with_capacity(ITERS));
            let (mut leg_gpu, mut pr_gpu) = (Vec::with_capacity(ITERS), Vec::with_capacity(ITERS));

            for i in 0..(WARMUP + ITERS) {
                // Interleaved A/B order every iteration to eliminate clock/thermal drift bias.
                for &run_pr in if i % 2 == 0 { &[false, true] } else { &[true, false] } {
                    let list = host.new_list().expect("bench list");
                    let t0 = std::time::Instant::now();
                    // SAFETY: valid query heap and open command list.
                    unsafe { list.list.EndQuery(&qheap, D3D12_QUERY_TYPE_TIMESTAMP, 0) };
                    if run_pr {
                        let prepared = prepare(out_pr.as_raw(), hdr).expect("prepare");
                        let mut state = crate::draw::State::default();
                        record_prepared(&list, &mut state, out_pr.as_raw(), hdr, prepared);
                    } else {
                        record_legacy_copy_sharpen(
                            host,
                            &list,
                            p,
                            pso,
                            &legacy_copy,
                            &out_legacy,
                            w,
                            h,
                            format,
                            0.35,
                            hdr,
                        );
                    }
                    // SAFETY: valid query heap and readback buffer.
                    unsafe {
                        list.list.EndQuery(&qheap, D3D12_QUERY_TYPE_TIMESTAMP, 1);
                        list.list.ResolveQueryData(&qheap, D3D12_QUERY_TYPE_TIMESTAMP, 0, 2, &qbuf, 0);
                    }
                    list.close();
                    let cpu_us = t0.elapsed().as_secs_f64() * 1_000_000.0;
                    host.execute(&[&list]);
                    let gpu_us = read_gpu_us(&qbuf);
                    if i >= WARMUP {
                        if run_pr {
                            pr_cpu.push(cpu_us);
                            pr_gpu.push(gpu_us);
                        } else {
                            leg_cpu.push(cpu_us);
                            leg_gpu.push(gpu_us);
                        }
                    }
                }
            }
            let stats = |v: &mut Vec<f64>| {
                v.sort_by(f64::total_cmp);
                let n = v.len();
                let pct = |p: usize| v[(n.saturating_sub(1) * p) / 100];
                let mean = v.iter().sum::<f64>() / n as f64;
                (pct(50), pct(25), pct(75), pct(95), mean)
            };
            let (lc50, lc25, lc75, lc95, _) = stats(&mut leg_cpu);
            let (pc50, pc25, pc75, pc95, _) = stats(&mut pr_cpu);
            let (lg50, lg25, lg75, lg95, lg_mean) = stats(&mut leg_gpu);
            let (pg50, pg25, pg75, pg95, pg_mean) = stats(&mut pr_gpu);
            println!(
                "NIS {label} (N={ITERS} interleaved): CPU p50 {lc50:.1} [p25..p75 {lc25:.1}..{lc75:.1}, p95 {lc95:.1}] -> {pc50:.1} [{pc25:.1}..{pc75:.1}, p95 {pc95:.1}] us ({:+.1}%); GPU p50 {lg50:.1} [{lg25:.1}..{lg75:.1}, p95 {lg95:.1}, mean {lg_mean:.1}] -> {pg50:.1} [{pg25:.1}..{pg75:.1}, p95 {pg95:.1}, mean {pg_mean:.1}] us ({:+.1}%)",
                (pc50 - lc50) / lc50 * 100.0,
                (pg50 - lg50) / lg50 * 100.0,
            );
        }
    }
}
