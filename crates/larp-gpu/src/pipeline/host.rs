//! Host pipelines for title pipelines (decision 0007, step 3): the
//! title's graphics state with the translated shaders, under a root
//! signature of our own that the translated shaders' bindings define
//! (`larp_shader::emit`): per stage one block of root constants for the
//! user data, root views for the title's root views, static samplers for
//! the immediate samplers, and directly indexed heaps.

use std::collections::{HashMap, VecDeque};
use std::ffi::{CStr, CString};
use std::sync::{Arc, Condvar, Mutex, OnceLock, RwLock};

use larp_shader::emit::{ROOT_CBV_SPACE, SAMPLER_SPACE, USER_DATA_SPACE};
use windows::Win32::Graphics::Direct3D::ID3DBlob;
use windows::Win32::Graphics::Direct3D12::*;
use windows::Win32::Graphics::Dxgi::Common::*;
use windows::core::PCSTR;

use super::{Shader, Translated};
use crate::host::host;

#[cfg(test)]
#[path = "host/tests.rs"]
mod tests;

/// A stream's graphics state, owned (the title's stream lives only for the
/// creation call). Subobjects the stream leaves out keep D3D12's defaults.
pub(crate) struct GraphicsState {
    blend: D3D12_BLEND_DESC,
    sample_mask: u32,
    rasterizer: D3D12_RASTERIZER_DESC,
    depth: D3D12_DEPTH_STENCIL_DESC,
    depth_bounds: bool,
    /// Input elements, their names pointing into `names`.
    inputs: Vec<D3D12_INPUT_ELEMENT_DESC>,
    names: Vec<CString>,
    strip_cut: D3D12_INDEX_BUFFER_STRIP_CUT_VALUE,
    pub(crate) topology: D3D12_PRIMITIVE_TOPOLOGY_TYPE,
    pub(crate) targets: D3D12_RT_FORMAT_ARRAY,
    depth_format: DXGI_FORMAT,
    samples: DXGI_SAMPLE_DESC,
}

// SAFETY: `inputs`'s `SemanticName` pointers reference the `CString` heap buffers owned by
// `names`; after construction the state is only read.
unsafe impl Send for GraphicsState {}
// SAFETY: as above.
unsafe impl Sync for GraphicsState {}

impl Default for GraphicsState {
    fn default() -> Self {
        let target = D3D12_RENDER_TARGET_BLEND_DESC {
            SrcBlend: D3D12_BLEND_ONE,
            DestBlend: D3D12_BLEND_ZERO,
            BlendOp: D3D12_BLEND_OP_ADD,
            SrcBlendAlpha: D3D12_BLEND_ONE,
            DestBlendAlpha: D3D12_BLEND_ZERO,
            BlendOpAlpha: D3D12_BLEND_OP_ADD,
            LogicOp: D3D12_LOGIC_OP_NOOP,
            RenderTargetWriteMask: D3D12_COLOR_WRITE_ENABLE_ALL.0 as u8,
            ..Default::default()
        };
        let keep = D3D12_DEPTH_STENCILOP_DESC {
            StencilFailOp: D3D12_STENCIL_OP_KEEP,
            StencilDepthFailOp: D3D12_STENCIL_OP_KEEP,
            StencilPassOp: D3D12_STENCIL_OP_KEEP,
            StencilFunc: D3D12_COMPARISON_FUNC_ALWAYS,
        };
        GraphicsState {
            blend: D3D12_BLEND_DESC {
                RenderTarget: [target; 8],
                ..Default::default()
            },
            sample_mask: u32::MAX,
            rasterizer: D3D12_RASTERIZER_DESC {
                FillMode: D3D12_FILL_MODE_SOLID,
                CullMode: D3D12_CULL_MODE_BACK,
                DepthClipEnable: true.into(),
                ..Default::default()
            },
            depth: D3D12_DEPTH_STENCIL_DESC {
                DepthEnable: true.into(),
                DepthWriteMask: D3D12_DEPTH_WRITE_MASK_ALL,
                DepthFunc: D3D12_COMPARISON_FUNC_LESS,
                StencilReadMask: 0xff,
                StencilWriteMask: 0xff,
                FrontFace: keep,
                BackFace: keep,
                ..Default::default()
            },
            depth_bounds: false,
            inputs: Vec::new(),
            names: Vec::new(),
            strip_cut: D3D12_INDEX_BUFFER_STRIP_CUT_VALUE_DISABLED,
            topology: D3D12_PRIMITIVE_TOPOLOGY_TYPE_UNDEFINED,
            targets: D3D12_RT_FORMAT_ARRAY::default(),
            depth_format: DXGI_FORMAT_UNKNOWN,
            samples: DXGI_SAMPLE_DESC {
                Count: 1,
                Quality: 0,
            },
        }
    }
}

/// Integer render target formats: D3D12 cannot blend into them.
fn integer_format(f: DXGI_FORMAT) -> bool {
    matches!(
        f,
        DXGI_FORMAT_R32G32B32A32_UINT
            | DXGI_FORMAT_R32G32B32A32_SINT
            | DXGI_FORMAT_R32G32B32_UINT
            | DXGI_FORMAT_R32G32B32_SINT
            | DXGI_FORMAT_R16G16B16A16_UINT
            | DXGI_FORMAT_R16G16B16A16_SINT
            | DXGI_FORMAT_R32G32_UINT
            | DXGI_FORMAT_R32G32_SINT
            | DXGI_FORMAT_R10G10B10A2_UINT
            | DXGI_FORMAT_R8G8B8A8_UINT
            | DXGI_FORMAT_R8G8B8A8_SINT
            | DXGI_FORMAT_R16G16_UINT
            | DXGI_FORMAT_R16G16_SINT
            | DXGI_FORMAT_R32_UINT
            | DXGI_FORMAT_R32_SINT
            | DXGI_FORMAT_R8G8_UINT
            | DXGI_FORMAT_R8G8_SINT
            | DXGI_FORMAT_R16_UINT
            | DXGI_FORMAT_R16_SINT
            | DXGI_FORMAT_R8_UINT
            | DXGI_FORMAT_R8_SINT
    )
}

/// The title's blend state as the host takes it: blending off on integer
/// render targets. The console ignores blending there, and titles leave it
/// on (the world sets it on an `R8_UINT` target), but D3D12 does not allow
/// it: vkd3d-proton refuses such a pipeline with `E_INVALIDARG` ("using
/// integer format is not supported"), and its draws are lost. With one
/// description for every target, each target gets its own copy so the
/// others keep theirs.
fn host_blend(blend: &D3D12_BLEND_DESC, targets: &D3D12_RT_FORMAT_ARRAY) -> D3D12_BLEND_DESC {
    let count = (targets.NumRenderTargets as usize).min(8);
    let per_target = blend.IndependentBlendEnable.as_bool();
    let blends = |i: usize| {
        blend.RenderTarget[if per_target { i } else { 0 }]
            .BlendEnable
            .as_bool()
    };
    if !(0..count).any(|i| integer_format(targets.RTFormats[i]) && blends(i)) {
        return *blend;
    }
    let mut host = *blend;
    if !per_target {
        host.IndependentBlendEnable = true.into();
        host.RenderTarget = [blend.RenderTarget[0]; 8];
    }
    for i in 0..count {
        if integer_format(targets.RTFormats[i]) {
            host.RenderTarget[i].BlendEnable = false.into();
        }
    }
    host
}

impl GraphicsState {
    /// Whether a draw can set the quad sample mask with this pipeline (the
    /// title's dithered fade-in, `super::quad_pipeline`): depth-tested,
    /// depth format 20, triangles, one sample. Every quad mask variant seen
    /// in a catalog was of such a pipeline, but most pipelines of that kind
    /// never get one asked for.
    pub(crate) fn takes_quad_mask(&self) -> bool {
        self.depth.DepthEnable.as_bool() && self.depth_format.0 == 20 && self.topology.0 == 3 && self.samples.Count == 1
    }

    /// Takes in one subobject of a stream: its type, then its data at +4
    /// (+8 for those holding pointers). Whether it took anything from it.
    ///
    /// # Safety
    /// `at` points at a whole subobject of type `kind`.
    pub(crate) unsafe fn read(&mut self, kind: u32, at: *const u8) -> bool {
        // SAFETY: the caller passes a whole subobject.
        unsafe {
            let data = at.add(4);
            match kind {
                8 => self.blend = data.cast::<D3D12_BLEND_DESC>().read_unaligned(),
                9 => self.sample_mask = data.cast::<u32>().read_unaligned(),
                10 => self.rasterizer = data.cast::<D3D12_RASTERIZER_DESC>().read_unaligned(),
                11 => {
                    self.depth = data.cast::<D3D12_DEPTH_STENCIL_DESC>().read_unaligned();
                    self.depth_bounds = false;
                }
                21 => {
                    let d = data.cast::<D3D12_DEPTH_STENCIL_DESC1>().read_unaligned();
                    self.depth_bounds = d.DepthBoundsTestEnable.as_bool();
                    self.depth = D3D12_DEPTH_STENCIL_DESC {
                        DepthEnable: d.DepthEnable,
                        DepthWriteMask: d.DepthWriteMask,
                        DepthFunc: d.DepthFunc,
                        StencilEnable: d.StencilEnable,
                        StencilReadMask: d.StencilReadMask,
                        StencilWriteMask: d.StencilWriteMask,
                        FrontFace: d.FrontFace,
                        BackFace: d.BackFace,
                    };
                }
                12 => {
                    let layout = at.add(8).cast::<D3D12_INPUT_LAYOUT_DESC>().read_unaligned();
                    if layout.pInputElementDescs.is_null() {
                        return false;
                    }
                    let elements = std::slice::from_raw_parts(
                        layout.pInputElementDescs,
                        layout.NumElements as usize,
                    );
                    self.names = elements
                        .iter()
                        .map(|e| CStr::from_ptr(e.SemanticName.0.cast()).to_owned())
                        .collect();
                    self.inputs = elements
                        .iter()
                        .zip(&self.names)
                        .map(|(e, name)| D3D12_INPUT_ELEMENT_DESC {
                            SemanticName: PCSTR(name.as_ptr().cast()),
                            Format: DXGI_FORMAT(
                                crate::resource::pc_format(e.Format.0 as u32) as i32
                            ),
                            ..*e
                        })
                        .collect();
                }
                13 => {
                    self.strip_cut =
                        D3D12_INDEX_BUFFER_STRIP_CUT_VALUE(data.cast::<i32>().read_unaligned())
                }
                14 => {
                    self.topology =
                        D3D12_PRIMITIVE_TOPOLOGY_TYPE(data.cast::<i32>().read_unaligned())
                }
                15 => {
                    self.targets = data.cast::<D3D12_RT_FORMAT_ARRAY>().read_unaligned();
                    for f in &mut self.targets.RTFormats {
                        f.0 = crate::resource::target_format(crate::resource::pc_format(
                            f.0 as u32,
                        )) as i32;
                    }
                }
                16 => {
                    let f = data.cast::<u32>().read_unaligned();
                    self.depth_format = DXGI_FORMAT(crate::resource::pc_format(f) as i32);
                }
                17 => self.samples = data.cast::<DXGI_SAMPLE_DESC>().read_unaligned(),
                _ => return false,
            }
        }
        true
    }

    /// Installs input layout elements directly from owned semantic names and
    /// `[semantic_index, format, input_slot, aligned_byte_offset, input_slot_class, instance_data_step_rate]`
    /// records (matching `read(12, ...)` without an intermediate copy).
    pub(crate) fn set_input_layout(
        &mut self,
        names: Vec<CString>,
        fields: impl IntoIterator<Item = [u32; 6]>,
    ) {
        self.names = names;
        self.inputs = self
            .names
            .iter()
            .zip(fields)
            .map(|(name, f)| D3D12_INPUT_ELEMENT_DESC {
                SemanticName: PCSTR(name.as_ptr().cast()),
                SemanticIndex: f[0],
                Format: DXGI_FORMAT(crate::resource::pc_format(f[1]) as i32),
                InputSlot: f[2],
                AlignedByteOffset: f[3],
                InputSlotClass: D3D12_INPUT_CLASSIFICATION(f[4] as i32),
                InstanceDataStepRate: f[5],
            })
            .collect();
    }

    /// Everything the state holds, as text: part of a pipeline's name in
    /// its blob on disk and of the key a title pipeline has across runs.
    pub(crate) fn describe(&self) -> String {
        let inputs: Vec<String> = self
            .inputs
            .iter()
            .zip(&self.names)
            .map(|(e, name)| {
                format!(
                    "{name:?} {} {} {} {} {} {}",
                    e.SemanticIndex, e.Format.0, e.InputSlot, e.AlignedByteOffset, e.InputSlotClass.0, e.InstanceDataStepRate
                )
            })
            .collect();
        let bounds = if self.depth_bounds {
            " depth-bounds"
        } else {
            ""
        };
        format!(
            "{:?} {} {:?} {:?}{bounds} {inputs:?} {} {} {:?} {} {:?}",
            self.blend,
            self.sample_mask,
            self.rasterizer,
            self.depth,
            self.strip_cut.0,
            self.topology.0,
            self.targets,
            self.depth_format.0,
            self.samples
        )
    }

    fn depth1(&self) -> D3D12_DEPTH_STENCIL_DESC1 {
        let d = &self.depth;
        D3D12_DEPTH_STENCIL_DESC1 {
            DepthEnable: d.DepthEnable,
            DepthWriteMask: d.DepthWriteMask,
            DepthFunc: d.DepthFunc,
            StencilEnable: d.StencilEnable,
            StencilReadMask: d.StencilReadMask,
            StencilWriteMask: d.StencilWriteMask,
            FrontFace: d.FrontFace,
            BackFace: d.BackFace,
            DepthBoundsTestEnable: self.depth_bounds.into(),
        }
    }

    /// The vertex buffer slots the input layout reads.
    fn slots(&self) -> u32 {
        self.inputs
            .iter()
            .fold(0, |m, e| m | 1 << e.InputSlot.min(31))
    }

    /// The input elements with their byte offsets worked out.
    fn elements(&self) -> Vec<Input> {
        let mut next = [0u32; 32];
        self.inputs
            .iter()
            .map(|e| {
                let slot = e.InputSlot.min(31) as usize;
                let format = e.Format.0 as u32;
                let offset = if e.AlignedByteOffset == D3D12_APPEND_ALIGNED_ELEMENT {
                    next[slot]
                } else {
                    e.AlignedByteOffset
                };
                let bytes = crate::resource::element(format).map_or(0, |(b, _)| b as u32);
                next[slot] = offset + bytes;
                Input {
                    slot: slot as u32,
                    offset,
                    format,
                    per_instance: e.InputSlotClass == D3D12_INPUT_CLASSIFICATION_PER_INSTANCE_DATA,
                }
            })
            .collect()
    }
}

/// One input element: vertex buffer slot, byte offset, format.
#[derive(Debug, Clone, Copy)]
pub(crate) struct Input {
    pub(crate) slot: u32,
    pub(crate) offset: u32,
    pub(crate) format: u32,
    pub(crate) per_instance: bool,
}

/// The console's own primitive topology types.
const RECTANGLES: i32 = 19;
const QUADS: i32 = 32;

/// One stage of a host pipeline and where its bindings go.
pub(crate) struct Stage {
    pub(crate) shader: Arc<Shader>,
    /// The root parameter of its user data, and its size in dwords.
    pub(crate) user_data: Option<(u32, u32)>,
    /// Root parameters of its root views: (title root parameter, ours).
    pub(crate) root_cbvs: Vec<(u8, u32)>,
    pub(crate) root_srvs: Vec<(u8, u32)>,
    /// Root UAVs: one-view tables.
    pub(crate) root_uavs: Vec<(u8, u32)>,
    /// The program walks structures by the sites table
    /// (`larp_shader::emit::sites::listed`) and binds no host structure
    /// view: what `crate::rt::walks_bound` is told of at each bind.
    pub(crate) walks_listed: bool,
    /// Its replacement picks structures from the view heap
    /// (`crate::shader_replace::heap_structures`): each bind keeps what the
    /// heap's structure slots show (`crate::rt::heap_structures`).
    pub(crate) heap_structures: bool,
    /// The stage runs its program's quad mask variant (`Shader::quad_translated`).
    pub(crate) quad: bool,
    /// What a bind reads of the stage's program ([`Plan`]).
    pub(crate) plan: Plan,
}

/// What a bind of a stage reads of its program alone, laid out once when
/// the host pipeline is made (`crate::draw`'s `bind` and `table_lists`).
pub(crate) struct Plan {
    /// It reads its view tables through lists (`t<SLOT_TABLES>`).
    pub(crate) lists: bool,
    /// It reads title memory by address (`t<SLOT_MEMORY>`); it traces a
    /// host structure (a structure view's root SRV).
    pub(crate) memory: bool,
    pub(crate) structures: bool,
    /// The root SRV slots whose raw view's early bytes the shader adds
    /// (`USER_VIEW_BIAS`), one bit per slot.
    pub(crate) biased: [u64; 4],
    /// The user-data entry that holds structure view k's title address:
    /// (root parameter, dword).
    pub(crate) structure_user: [Option<(u8, u32)>; larp_shader::emit::sites::RTAS_VIEWS as usize],
    /// The used-resource entries read through tables.
    pub(crate) table_used: Vec<larp_shader::UsedResource>,
    /// The tables whose user-data dword the stage reads or whose entries it
    /// names, by root parameter in order.
    pub(crate) tables: Vec<TablePlan>,
}

/// One table of a [`Plan`].
pub(crate) struct TablePlan {
    pub(crate) slot: u8,
    /// Its used-resource entries.
    pub(crate) used: Vec<larp_shader::UsedResource>,
    /// The kind the stage names entry k as (its first used-resource entry
    /// there), for k up to the highest entry it names.
    pub(crate) named: Vec<Option<larp_shader::ResourceType>>,
    /// The entries it names, a bit each (entry k: bit k % 64 of word
    /// k / 64): what a bind tests a list's owed entries against.
    pub(crate) named_bits: Vec<u64>,
    /// The views it picks by a root constant (`root_indexed_views`).
    pub(crate) indexed: Vec<larp_shader::resource::RootIndexedView>,
    /// The entries the shader moves halves through (`half_views`), in order,
    /// each once; and their dwords as the shader gives them.
    pub(crate) halves: Vec<u32>,
    pub(crate) half_dwords: Vec<u32>,
    /// The entries whose dword the shader takes as a view's slot alone
    /// (`slot_views`), as bits (entry k is bit k % 64 of word k / 64);
    /// `every_slot`: every entry of the table. At the others a buffer
    /// view's bytes may be named by their place.
    pub(crate) slot_bits: Vec<u64>,
    pub(crate) every_slot: bool,
    /// The constant views in the table the shader reads (`constant_reads`):
    /// dword of the view, end of its reads at fixed offsets, reads at
    /// computed ones. Diagnostics builds.
    #[cfg(feature = "diagnostics")]
    pub(crate) constant_reads: Vec<(u32, u32, u32)>,
}

impl Plan {
    fn of(t: &Translated) -> Plan {
        use larp_shader::RootType;
        use larp_shader::emit::{SLOT_MEMORY, SLOT_TABLES, USER_VIEW_BIAS, sites};
        let host = &t.host;
        let mut biased = [0u64; 4];
        for u in host.user_data.iter().filter(|u| u.root == RootType::Other(USER_VIEW_BIAS)) {
            biased[usize::from(u.slot / 64)] |= 1 << (u.slot % 64);
        }
        let mut structure_user = [None; sites::RTAS_VIEWS as usize];
        for (k, user) in structure_user.iter_mut().enumerate() {
            *user = host
                .user_data
                .iter()
                .find(|u| u.root == RootType::Other(sites::USER_RTAS + k as u32))
                .map(|u| (u.slot, u.dword));
        }
        let table_used: Vec<_> = t.used.iter().filter(|u| u.root == RootType::Table).copied().collect();
        let mut slots: Vec<u8> = host
            .user_data
            .iter()
            .filter(|u| u.root == RootType::Table)
            .map(|u| u.slot)
            .chain(table_used.iter().map(|u| u.slot))
            .collect();
        slots.sort_unstable();
        slots.dedup();
        let tables = slots
            .into_iter()
            .map(|slot| {
                let used: Vec<_> = table_used.iter().filter(|u| u.slot == slot).copied().collect();
                let mut named = Vec::new();
                for u in &used {
                    let k = (u.table_offset_dwords / 8) as usize;
                    if named.len() <= k {
                        named.resize(k + 1, None);
                    }
                    named[k].get_or_insert(u.kind);
                }
                let mut named_bits = vec![0u64; named.len().div_ceil(64)];
                for (k, _) in named.iter().enumerate().filter(|(_, kind)| kind.is_some()) {
                    named_bits[k / 64] |= 1 << (k % 64);
                }
                let half_dwords: Vec<u32> = host.half_views.iter().filter(|h| h.0 == slot).map(|h| h.1).collect();
                let mut halves: Vec<u32> = half_dwords.iter().map(|d| d / 8).collect();
                halves.sort_unstable();
                halves.dedup();
                TablePlan {
                    slot,
                    used,
                    named,
                    named_bits,
                    indexed: host.root_indexed_views.iter().filter(|v| v.table_slot == slot).copied().collect(),
                    halves,
                    half_dwords,
                    slot_bits: {
                        let mut bits = Vec::new();
                        for v in host.slot_views.iter().filter(|v| v.0 == slot && v.1 != larp_shader::emit::EVERY_ENTRY) {
                            let at = v.1 as usize / 64;
                            if bits.len() <= at {
                                bits.resize(at + 1, 0u64);
                            }
                            bits[at] |= 1 << (v.1 % 64);
                        }
                        bits
                    },
                    every_slot: host.slot_views.contains(&(slot, larp_shader::emit::EVERY_ENTRY)),
                    #[cfg(feature = "diagnostics")]
                    constant_reads: host
                        .constant_reads
                        .iter()
                        .filter(|r| r.0 == slot)
                        .map(|&(_, dword, end, computed)| (dword, end, computed))
                        .collect(),
                }
            })
            .collect();
        Plan {
            lists: host.root_srvs.contains(&SLOT_TABLES),
            memory: host.root_srvs.contains(&SLOT_MEMORY),
            structures: host.root_srvs.iter().any(|&s| sites::is_rtas_slot(s)),
            biased,
            structure_user,
            table_used,
            tables,
        }
    }

    /// Whether the shader adds the early bytes of root SRV `slot`'s raw view.
    pub(crate) fn biased(&self, slot: u8) -> bool {
        self.biased[usize::from(slot / 64)] & 1 << (slot % 64) != 0
    }
}

impl Stage {
    pub(crate) fn translated(&self) -> &Translated {
        if self.quad { self.shader.quad_translated() } else { self.shader.translated() }
            .expect("host pipelines are made from translated shaders")
    }
}

pub(crate) struct HostPipeline {
    /// A compute pipeline (else graphics).
    pub(crate) compute: bool,
    /// A mesh pipeline (graphics without vertex input).
    pub(crate) mesh: bool,
    pub(crate) pso: ID3D12PipelineState,
    pub(crate) root: ID3D12RootSignature,
    /// Vertex, then pixel stage, or the compute stage.
    pub(crate) stages: Vec<Stage>,
    /// The vertex buffer slots it reads (bit per slot).
    pub(crate) slots: u32,
    pub(crate) inputs: Vec<Input>,
    /// Has the geometry stage that completes the console's rectangles
    /// (`larp_shader::emit::rect_list_gs`): its rectangle draws go out
    /// as the title gives them, three vertices a rectangle.
    pub(crate) rects: bool,
    /// Its shaders, for reports of slow submissions.
    pub(crate) name: String,
    /// Its depth, stencil, cull and blend state in short, for the frame
    /// listing (empty for compute).
    #[cfg_attr(not(feature = "diagnostics"), allow(dead_code))]
    pub(crate) state: String,
    /// The title's sample count and sample mask for it (1 and all enabled for
    /// compute): what the quad sample mask is compared with
    /// (`crate::draw::State::quad_class`).
    pub(crate) samples: u32,
    pub(crate) sample_mask: u32,
    /// A quad mask variant (`super::quad_pipeline`) of a title pipeline with
    /// no pixel stage, which it was given (`super::quad_mask_stage`).
    pub(crate) quad_stage: bool,
    /// What the card's time spent in it goes under (`crate::cardzones::pipeline`): made at its
    /// first mark and kept for the run.
    pub(crate) card_name: std::sync::OnceLock<&'static str>,
}

/// How [`with_rect_fallback`] ended.
#[derive(Debug)]
enum Fallback<T> {
    /// Made, with the rectangle geometry stage if the `bool`.
    Made(T, bool),
    /// Its blob is on disk: not made now (`super::blobs::unless_on_disk`),
    /// and not refused.
    PassedOver,
    /// The host refused it.
    Refused(windows::core::Error),
}

/// A graphics pipeline by `make(with_gs)`: with the rectangle geometry
/// stage if `gs`, once more without it (after `retrying`) if the host
/// refused that. A creation `passed_over` says was passed over, the first
/// or the one without the geometry stage, is neither tried again nor
/// refused.
fn with_rect_fallback<T>(
    gs: bool,
    mut make: impl FnMut(bool) -> windows::core::Result<T>,
    passed_over: impl Fn() -> bool,
    retrying: impl FnOnce(),
) -> Fallback<T> {
    let made = make(gs);
    if made.is_err() && passed_over() {
        return Fallback::PassedOver;
    }
    let (made, gs) = match made {
        Err(_) if gs => {
            retrying();
            (make(false), false)
        }
        made => (made, gs),
    };
    match made {
        Ok(pso) => Fallback::Made(pso, gs),
        Err(_) if passed_over() => Fallback::PassedOver,
        Err(e) => Fallback::Refused(e),
    }
}

/// Logs a pipeline that gets no host pipeline, once per reason.
fn refuse(reason: &'static str, shaders: &[Arc<Shader>]) -> Option<HostPipeline> {
    static SEEN: std::sync::Mutex<Vec<&str>> = std::sync::Mutex::new(Vec::new());
    let mut seen = SEEN.lock().unwrap_or_else(|e| e.into_inner());
    if !seen.contains(&reason) {
        seen.push(reason);
        tracing::warn!(?shaders, "host pipeline: none for this pipeline, {reason}");
    }
    None
}

impl HostPipeline {
    /// A host pipeline for vertex and pixel shaders with the graphics
    /// state `g`, or for one compute shader. With `quad`, the quad mask
    /// variant of the graphics one (`super::quad_pipeline`).
    pub(crate) fn new(shaders: &[Arc<Shader>], g: Option<&GraphicsState>, quad: bool) -> Option<HostPipeline> {
        let _zone = larp_tracy::zone!("host pipeline", "{shaders:?}");
        // For the report when the host device is removed: what this thread
        // has on disk from here on.
        super::blobs::label(format!("{shaders:?}"));
        let find = |stage| shaders.iter().find(|s| s.stage == stage);
        let compute = match shaders {
            [cs] if cs.stage == "compute" => Some(cs),
            _ => None,
        };
        if compute.is_none()
            && shaders
                .iter()
                .any(|s| !matches!(s.stage, "vertex" | "pixel" | "mesh"))
        {
            return refuse(
                "only vertex, mesh, pixel and compute stages are translated",
                shaders,
            );
        }
        let mesh = find("mesh");
        if quad && compute.is_some() {
            return refuse("a quad mask variant of a compute pipeline", shaders);
        }
        // The variant's pixel stage where the pipeline has none.
        let quad_stage = match (quad, find("pixel"), mesh.or(find("vertex"))) {
            (true, None, Some(first)) => Some(super::quad_mask_stage(first)?),
            _ => None,
        };
        // Each stage, and whether it runs its program's quad mask variant.
        let stages = if let Some(cs) = compute {
            vec![(cs, D3D12_SHADER_VISIBILITY_ALL, false)]
        } else {
            let first = match (mesh, find("vertex")) {
                (Some(ms), _) => (ms, D3D12_SHADER_VISIBILITY_MESH, false),
                (None, Some(vs)) => (vs, D3D12_SHADER_VISIBILITY_VERTEX, false),
                (None, None) => return refuse("no vertex or mesh shader", shaders),
            };
            let mut stages = vec![first];
            stages.extend(find("pixel").map(|ps| (ps, D3D12_SHADER_VISIBILITY_PIXEL, quad)));
            stages.extend(quad_stage.as_ref().map(|ps| (ps, D3D12_SHADER_VISIBILITY_PIXEL, false)));
            stages
        };
        if mesh.is_some() && !host()?.mesh_shaders() {
            return refuse("the host GPU has no mesh shaders (or no shader model 6.6)", shaders);
        }
        fn translation(s: &Shader, quad: bool) -> Option<&Translated> {
            if quad { s.quad_translated() } else { s.translated() }
        }
        for &(s, _, quad) in &stages {
            translation(s, quad)?;
        }
        let host = host()?;

        // The root signature the translated shaders' bindings define.
        let mut param_keys: Vec<RootParamKey> = Vec::new();
        let mut sampler_keys: Vec<StaticSamplerKey> = Vec::new();
        let mut stage_samplers: Vec<&[larp_shader::emit::StaticSampler]> =
            Vec::with_capacity(stages.len());
        let mut bound = Vec::new();
        for &(shader, visibility, quad) in &stages {
            let translated = translation(shader, quad)?;
            let t = &translated.host;
            let bindings =
                collect_stage_root_keys(t, visibility, &mut param_keys, &mut sampler_keys);
            stage_samplers.push(&t.static_samplers);
            bound.push(Stage {
                shader: shader.clone(),
                user_data: bindings.user_data,
                root_cbvs: bindings.root_cbvs,
                root_srvs: bindings.root_srvs,
                root_uavs: bindings.root_uavs,
                walks_listed: !t
                    .root_srvs
                    .iter()
                    .any(|&s| larp_shader::emit::sites::is_rtas_slot(s))
                    && u64::from_str_radix(&shader.hash, 16)
                        .is_ok_and(larp_shader::emit::sites::listed),
                heap_structures: crate::shader_replace::heap_structures(&shader.hash),
                quad,
                plan: Plan::of(translated),
            });
        }
        let cached_root = match cached_root_signature(
            &host.device,
            &host.root_signatures,
            RootSignatureKey {
                compute: compute.is_some(),
                params: param_keys,
                samplers: sampler_keys,
            },
            &stage_samplers,
        ) {
            Ok(root) => root,
            Err(e) => {
                tracing::warn!(error = %e, ?shaders, "host root signature: refused");
                return None;
            }
        };
        let root = cached_root.root.clone();
        let root_blob = &cached_root.blob;
        // Borrows each stage's `OnceLock`-cached DXIL bytes directly from `Translated`
        // (a stage's DXIL runs to hundreds of kilobytes).
        let code = |i: usize| code_slice(stages.get(i).and_then(|&(s, _, quad)| translation(s, quad)));
        if compute.is_some() {
            let cs = code(0);
            let desc = D3D12_COMPUTE_PIPELINE_STATE_DESC {
                // SAFETY: a borrowed pointer the description never releases.
                pRootSignature: unsafe { std::mem::transmute_copy(&root) },
                CS: shader_bytecode(cs),
                ..Default::default()
            };
            let name = super::blobs::name("compute", root_blob, &[cs], "");
            // Before the host compiles it: a crash in the driver's compiler
            // leaves this line without the "made" line after it.
            tracing::trace!(?shaders, "host pipeline: creating");
            let made = super::blobs::pipeline(
                &name,
                "compute",
                // SAFETY: the description points at live data; the cached
                // blob outlives the call.
                |cached| unsafe {
                    host.device.CreateComputePipelineState(&*with_cached(&desc, cached, |d, c| d.CachedPSO = c))
                },
            );
            let pso = match made {
                Ok(pso) => pso,
                Err(e) => {
                    tracing::warn!(error = %e, ?shaders, "host pipeline: refused");
                    host.log_messages();
                    return None;
                }
            };
            tracing::trace!(?shaders, "host pipeline: made");
            crate::host::name(&pso, || format!("{shaders:?}"));
            return Some(HostPipeline {
                compute: true,
                mesh: false,
                pso,
                root,
                stages: bound,
                name: format!("{shaders:?}"),
                slots: 0,
                inputs: Vec::new(),
                rects: false,
                state: String::new(),
                samples: 1,
                sample_mask: u32::MAX,
                quad_stage: false,
                card_name: std::sync::OnceLock::new(),
            });
        }
        let Some(g) = g else {
            return refuse("graphics state not kept (plain description)", shaders);
        };
        let depth_bounds = if g.depth_bounds {
            if host.depth_bounds() {
                true
            } else {
                static SEEN: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
                if SEEN.fetch_add(1, std::sync::atomic::Ordering::Relaxed) < 4 {
                    tracing::warn!(
                        "depth bounds test: a pipeline enables it and the host GPU does not support it, its draws pass \
                         at every depth"
                    );
                }
                false
            }
        } else {
            false
        };
        // The variant's sample mask: all enabled, the quad mask in its place.
        let sample_mask = if quad { u32::MAX } else { g.sample_mask };
        let state = if quad { format!("{} quad mask", g.describe()) } else { g.describe() };
        if mesh.is_some() {
            let ms = code(0);
            let ps = code(1);
            // "triangles": the stream names its topology (`mesh_pipeline`).
            let name = super::blobs::name("mesh triangles", root_blob, &[ms, ps], &state);
            // Before the host compiles it: a crash in the driver's compiler
            // leaves this line without the "made" line after it.
            tracing::trace!(?shaders, "host pipeline: creating");
            let pso = match mesh_pipeline(
                &host.device,
                &root,
                shader_bytecode(ms),
                shader_bytecode(ps),
                g,
                sample_mask,
                depth_bounds,
                &name,
            ) {
                Ok(pso) => pso,
                // Its blob is on disk: not made now (`super::blobs::unless_on_disk`).
                Err(_) if super::blobs::passed_over() => return None,
                Err(e) => {
                    tracing::warn!(error = %e, ?shaders, "host mesh pipeline: refused");
                    host.log_messages();
                    return None;
                }
            };
            tracing::trace!(?shaders, "host mesh pipeline: made");
            crate::host::name(&pso, || format!("{shaders:?}"));
            return Some(HostPipeline {
                compute: false,
                mesh: true,
                pso,
                root,
                stages: bound,
                name: format!("{shaders:?}"),
                slots: 0,
                inputs: Vec::new(),
                rects: false,
                state: String::new(),
                samples: g.samples.Count.max(1),
                sample_mask: g.sample_mask,
                quad_stage: quad_stage.is_some(),
                card_name: std::sync::OnceLock::new(),
            });
        }

        // A pipeline the title makes for rectangles gets a geometry stage
        // that completes each one from the three vertices the vertex
        // shader made. Without it (refused here or by the host) the draws
        // fall back on what `draw` does for rectangles.
        let mut rect_gs = None;
        if g.topology.0 == RECTANGLES {
            let ps = stages.get(1).and_then(|&(s, _, quad)| translation(s, quad));
            let vs = &stages[0].0.translated()?.host.dxil;
            match larp_shader::emit::rect_list_gs(vs, ps.map(|t| &t.host.dxil[..])) {
                Ok(gs) => rect_gs = Some(gs),
                Err(e) => tracing::warn!(error = %e, ?shaders, "rectangle geometry stage: not made, the draws fall back"),
            }
        }
        let vs = code(0);
        let ps = code(1);
        let mut desc = D3D12_GRAPHICS_PIPELINE_STATE_DESC {
            // SAFETY: a borrowed pointer the description never releases.
            pRootSignature: unsafe { std::mem::transmute_copy(&root) },
            VS: shader_bytecode(vs),
            PS: shader_bytecode(ps),
            GS: rect_gs
                .as_deref()
                .map_or_else(D3D12_SHADER_BYTECODE::default, shader_bytecode),
            BlendState: host_blend(&g.blend, &g.targets),
            SampleMask: sample_mask,
            RasterizerState: g.rasterizer,
            DepthStencilState: g.depth,
            InputLayout: D3D12_INPUT_LAYOUT_DESC {
                pInputElementDescs: g.inputs.as_ptr(),
                NumElements: g.inputs.len() as u32,
            },
            IBStripCutValue: g.strip_cut,
            // The console's rectangle and quad types draw as triangles on
            // the host (see `draw`).
            PrimitiveTopologyType: match g.topology.0 {
                RECTANGLES | QUADS => D3D12_PRIMITIVE_TOPOLOGY_TYPE_TRIANGLE,
                _ => g.topology,
            },
            NumRenderTargets: g.targets.NumRenderTargets,
            RTVFormats: g.targets.RTFormats,
            DSVFormat: g.depth_format,
            SampleDesc: g.samples,
            ..Default::default()
        };
        // A pipeline with the geometry stage has a name of its own on
        // disk; the others keep theirs.
        // Cache: NONE — `vs`/`ps` are the borrowed `code(0)`/`code(1)` DXIL slices placed
        // unmodified into `desc.VS`/`desc.PS`, keeping PR #376 blob keys bit-for-bit identical.
        let name = |gs: Option<&[u8]>| match gs {
            Some(gs) => {
                super::blobs::name("graphics rectangles", root_blob, &[vs, ps, gs], &state)
            }
            None => super::blobs::name("graphics", root_blob, &[vs, ps], &state),
        };
        let make = |desc: &D3D12_GRAPHICS_PIPELINE_STATE_DESC, name: &str| {
            if depth_bounds {
                return graphics_depth_bounds_pipeline(&host.device, &root, desc, g.depth1(), name);
            }
            super::blobs::pipeline(
                name,
                "graphics",
                // SAFETY: the description points at live data; the cached
                // blob outlives the call.
                |cached| unsafe {
                    host.device.CreateGraphicsPipelineState(&*with_cached(desc, cached, |d, c| d.CachedPSO = c))
                },
            )
        };
        // Before the host compiles it: a crash in the driver's compiler
        // leaves this line without the "made" line after it.
        tracing::trace!(?shaders, "host pipeline: creating");
        let made = with_rect_fallback(
            rect_gs.is_some(),
            |with_gs| {
                if !with_gs {
                    desc.GS = D3D12_SHADER_BYTECODE::default();
                }
                make(&desc, &name(rect_gs.as_deref().filter(|_| with_gs)))
            },
            super::blobs::passed_over,
            || {
                tracing::warn!(?shaders, "host pipeline: refused with the rectangle geometry stage, made again without it");
                host.log_messages();
            },
        );
        let pso = match made {
            Fallback::Made(pso, with_gs) => {
                if !with_gs {
                    rect_gs = None;
                }
                pso
            }
            // Its blob is on disk: not made now (`super::blobs::unless_on_disk`).
            Fallback::PassedOver => return None,
            Fallback::Refused(e) => {
                tracing::warn!(error = %e, ?shaders, "host pipeline: refused");
                host.log_messages();
                return None;
            }
        };
        tracing::trace!(?shaders, "host pipeline: made");
        crate::host::name(&pso, || format!("{shaders:?}"));
        tracing::trace!(
            ?shaders,
            depth = ?g.depth,
            depth_bounds,
            dsv = g.depth_format.0,
            targets = ?&g.targets.RTFormats[..g.targets.NumRenderTargets.min(8) as usize],
            blend = ?g.blend.RenderTarget[0],
            cull = g.rasterizer.CullMode.0,
            "host pipeline: graphics state"
        );
        Some(HostPipeline {
            compute: false,
            mesh: false,
            pso,
            root,
            stages: bound,
            name: format!("{shaders:?}"),
            slots: g.slots(),
            inputs: g.elements(),
            rects: rect_gs.is_some(),
            samples: g.samples.Count.max(1),
            sample_mask: g.sample_mask,
            quad_stage: quad_stage.is_some(),
            card_name: std::sync::OnceLock::new(),
            state: {
                let (d, r, b) = (&g.depth, &g.rasterizer, &g.blend.RenderTarget[0]);
                let face = |f: &D3D12_DEPTH_STENCILOP_DESC| {
                    format!(
                        "fail {} depth-fail {} pass {} func {}",
                        f.StencilFailOp.0, f.StencilDepthFailOp.0, f.StencilPassOp.0, f.StencilFunc.0
                    )
                };
                let bounds = if depth_bounds { " bounds true" } else { "" };
                format!(
                    "depth {} write {} func {}{bounds}; stencil {} read {:#x} write {:#x} front [{}] back [{}]; cull {} front-ccw {}; blend {} src {} dst {} op {} mask {:#x}",
                    d.DepthEnable.as_bool(),
                    d.DepthWriteMask.0,
                    d.DepthFunc.0,
                    d.StencilEnable.as_bool(),
                    d.StencilReadMask,
                    d.StencilWriteMask,
                    face(&d.FrontFace),
                    face(&d.BackFace),
                    r.CullMode.0,
                    r.FrontCounterClockwise.as_bool(),
                    b.BlendEnable.as_bool(),
                    b.SrcBlend.0,
                    b.DestBlend.0,
                    b.BlendOp.0,
                    b.RenderTargetWriteMask
                )
            },
        })
    }
}

/// The host's cached pipeline in `cached` (none: an empty one), as a
/// description or a stream gives it at creation (`pipeline::blobs`).
fn cached_pso(cached: Option<&[u8]>) -> D3D12_CACHED_PIPELINE_STATE {
    cached.map_or(D3D12_CACHED_PIPELINE_STATE::default(), |bytes| D3D12_CACHED_PIPELINE_STATE {
        pCachedBlob: bytes.as_ptr().cast(),
        CachedBlobSizeInBytes: bytes.len(),
    })
}

/// A copy of `desc` with `cached` set in it by `set` (`pipeline::blobs`).
/// Bit for bit, and never dropped: the description's root signature is a
/// borrowed pointer that neither copy releases.
fn with_cached<D>(
    desc: &D,
    cached: Option<&[u8]>,
    set: impl FnOnce(&mut D, D3D12_CACHED_PIPELINE_STATE),
) -> std::mem::ManuallyDrop<D> {
    // SAFETY: a plain description; the copy is never dropped (above).
    let mut copy = std::mem::ManuallyDrop::new(unsafe { std::ptr::read(desc) });
    set(&mut copy, cached_pso(cached));
    copy
}

/// A stream subobject: its type, then its description, pointer-aligned.
#[repr(C, align(8))]
struct Sub<T>(D3D12_PIPELINE_STATE_SUBOBJECT_TYPE, T);

fn stream_pipeline<S>(
    device: &ID3D12Device,
    stream: &mut S,
    name: &str,
    kind: &str,
) -> windows::core::Result<ID3D12PipelineState> {
    use windows::core::Interface;
    /// The stream with a cached pipeline after its subobjects
    /// (`pipeline::blobs`).
    #[repr(C)]
    struct Cached<S> {
        stream: std::mem::ManuallyDrop<S>,
        cached: Sub<D3D12_CACHED_PIPELINE_STATE>,
    }
    let desc = D3D12_PIPELINE_STATE_STREAM_DESC {
        SizeInBytes: size_of::<S>(),
        pPipelineStateSubobjectStream: std::ptr::from_mut(stream).cast(),
    };
    let cast;
    let device = match device2(device) {
        Some(device) => device,
        None => {
            cast = device.cast::<ID3D12Device2>()?;
            &cast
        }
    };
    super::blobs::pipeline(
        name,
        kind,
        |cached| match cached {
            // SAFETY: the stream holds whole subobjects pointing at live data.
            None => unsafe { device.CreatePipelineState(&desc) },
            Some(_) => {
                let mut with = Cached {
                    // SAFETY: subobjects of plain data and borrowed
                    // pointers, copied bit for bit and never dropped.
                    stream: std::mem::ManuallyDrop::new(unsafe { std::ptr::read(&*stream) }),
                    cached: Sub(D3D12_PIPELINE_STATE_SUBOBJECT_TYPE_CACHED_PSO, cached_pso(cached)),
                };
                let desc = D3D12_PIPELINE_STATE_STREAM_DESC {
                    SizeInBytes: size_of::<Cached<S>>(),
                    pPipelineStateSubobjectStream: std::ptr::from_mut(&mut with).cast(),
                };
                // SAFETY: as above; the cached blob outlives the call.
                unsafe { device.CreatePipelineState(&desc) }
            }
        },
    )
}

/// The host device's `ID3D12Device2`, asked of it once rather than at each
/// stream pipeline (mesh pipelines and those with the depth bounds test).
/// Shared between threads: D3D12 devices are free-threaded (as `make`'s
/// `Pending` relies on), and the binding marks the interface `Send + Sync`.
struct Device2(ID3D12Device2);

/// The `ID3D12Device2` of `device` if it is the device the first stream
/// pipeline was made on and has one; `None` for any other (a test's second
/// device), whose caller asks it afresh. The kept interface holds a
/// reference on that device, so its address is never reused by another.
fn device2(device: &ID3D12Device) -> Option<&'static ID3D12Device2> {
    use windows::core::Interface;
    static DEVICE2: OnceLock<(usize, Option<Device2>)> = OnceLock::new();
    let raw = device.as_raw() as usize;
    let (saved, device2) = DEVICE2.get_or_init(|| (raw, device.cast::<ID3D12Device2>().ok().map(Device2)));
    if *saved == raw { device2.as_ref().map(|d| &d.0) } else { None }
}

/// A graphics pipeline enabling the depth bounds test: `D3D12_GRAPHICS_PIPELINE_STATE_DESC`
/// has no field for `DepthBoundsTestEnable`, so it is created and loaded as a
/// pipeline-state stream with `DEPTH_STENCIL1`.
fn graphics_depth_bounds_pipeline(
    device: &ID3D12Device,
    root: &ID3D12RootSignature,
    d: &D3D12_GRAPHICS_PIPELINE_STATE_DESC,
    depth: D3D12_DEPTH_STENCIL_DESC1,
    name: &str,
) -> windows::core::Result<ID3D12PipelineState> {
    use windows::core::Interface;
    #[repr(C)]
    struct Stream {
        root: Sub<*mut std::ffi::c_void>,
        vs: Sub<D3D12_SHADER_BYTECODE>,
        ps: Sub<D3D12_SHADER_BYTECODE>,
        blend: Sub<D3D12_BLEND_DESC>,
        mask: Sub<u32>,
        raster: Sub<D3D12_RASTERIZER_DESC>,
        depth: Sub<D3D12_DEPTH_STENCIL_DESC1>,
        input: Sub<D3D12_INPUT_LAYOUT_DESC>,
        strip_cut: Sub<D3D12_INDEX_BUFFER_STRIP_CUT_VALUE>,
        topology: Sub<D3D12_PRIMITIVE_TOPOLOGY_TYPE>,
        targets: Sub<D3D12_RT_FORMAT_ARRAY>,
        dsv: Sub<DXGI_FORMAT>,
        samples: Sub<DXGI_SAMPLE_DESC>,
    }
    #[repr(C)]
    struct StreamGs {
        base: Stream,
        gs: Sub<D3D12_SHADER_BYTECODE>,
    }
    let targets = D3D12_RT_FORMAT_ARRAY {
        RTFormats: d.RTVFormats,
        NumRenderTargets: d.NumRenderTargets,
    };
    let base = Stream {
        root: Sub(D3D12_PIPELINE_STATE_SUBOBJECT_TYPE_ROOT_SIGNATURE, root.as_raw()),
        vs: Sub(D3D12_PIPELINE_STATE_SUBOBJECT_TYPE_VS, d.VS),
        ps: Sub(D3D12_PIPELINE_STATE_SUBOBJECT_TYPE_PS, d.PS),
        blend: Sub(D3D12_PIPELINE_STATE_SUBOBJECT_TYPE_BLEND, d.BlendState),
        mask: Sub(D3D12_PIPELINE_STATE_SUBOBJECT_TYPE_SAMPLE_MASK, d.SampleMask),
        raster: Sub(D3D12_PIPELINE_STATE_SUBOBJECT_TYPE_RASTERIZER, d.RasterizerState),
        depth: Sub(D3D12_PIPELINE_STATE_SUBOBJECT_TYPE_DEPTH_STENCIL1, depth),
        input: Sub(D3D12_PIPELINE_STATE_SUBOBJECT_TYPE_INPUT_LAYOUT, d.InputLayout),
        strip_cut: Sub(D3D12_PIPELINE_STATE_SUBOBJECT_TYPE_IB_STRIP_CUT_VALUE, d.IBStripCutValue),
        topology: Sub(D3D12_PIPELINE_STATE_SUBOBJECT_TYPE_PRIMITIVE_TOPOLOGY, d.PrimitiveTopologyType),
        targets: Sub(D3D12_PIPELINE_STATE_SUBOBJECT_TYPE_RENDER_TARGET_FORMATS, targets),
        dsv: Sub(D3D12_PIPELINE_STATE_SUBOBJECT_TYPE_DEPTH_STENCIL_FORMAT, d.DSVFormat),
        samples: Sub(D3D12_PIPELINE_STATE_SUBOBJECT_TYPE_SAMPLE_DESC, d.SampleDesc),
    };
    if d.GS.pShaderBytecode.is_null() {
        let mut stream = base;
        stream_pipeline(device, &mut stream, name, "graphics")
    } else {
        let mut stream = StreamGs {
            base,
            gs: Sub(D3D12_PIPELINE_STATE_SUBOBJECT_TYPE_GS, d.GS),
        };
        stream_pipeline(device, &mut stream, name, "graphics")
    }
}

/// A mesh pipeline from the title's graphics state: the pipeline-state
/// stream form (no input layout).
///
/// The stream names a triangle topology, which D3D12 does not need for a
/// mesh shader but the debug layer wants to agree with the shader (1323).
/// The translation makes triangle mesh shaders only (`mesh_prologue`
/// refuses others).
fn mesh_pipeline(
    device: &ID3D12Device,
    root: &ID3D12RootSignature,
    ms: D3D12_SHADER_BYTECODE,
    ps: D3D12_SHADER_BYTECODE,
    g: &GraphicsState,
    sample_mask: u32,
    depth_bounds: bool,
    name: &str,
) -> windows::core::Result<ID3D12PipelineState> {
    use windows::core::Interface;
    #[repr(C)]
    struct Stream<D> {
        root: Sub<*mut std::ffi::c_void>,
        ms: Sub<D3D12_SHADER_BYTECODE>,
        ps: Sub<D3D12_SHADER_BYTECODE>,
        blend: Sub<D3D12_BLEND_DESC>,
        mask: Sub<u32>,
        raster: Sub<D3D12_RASTERIZER_DESC>,
        depth: Sub<D>,
        targets: Sub<D3D12_RT_FORMAT_ARRAY>,
        dsv: Sub<DXGI_FORMAT>,
        samples: Sub<DXGI_SAMPLE_DESC>,
        topology: Sub<D3D12_PRIMITIVE_TOPOLOGY_TYPE>,
    }
    let build = |depth: Sub<_>| {
        let mut stream = Stream {
            root: Sub(D3D12_PIPELINE_STATE_SUBOBJECT_TYPE_ROOT_SIGNATURE, root.as_raw()),
            ms: Sub(D3D12_PIPELINE_STATE_SUBOBJECT_TYPE_MS, ms),
            ps: Sub(D3D12_PIPELINE_STATE_SUBOBJECT_TYPE_PS, ps),
            blend: Sub(D3D12_PIPELINE_STATE_SUBOBJECT_TYPE_BLEND, host_blend(&g.blend, &g.targets)),
            mask: Sub(D3D12_PIPELINE_STATE_SUBOBJECT_TYPE_SAMPLE_MASK, sample_mask),
            raster: Sub(D3D12_PIPELINE_STATE_SUBOBJECT_TYPE_RASTERIZER, g.rasterizer),
            depth,
            targets: Sub(D3D12_PIPELINE_STATE_SUBOBJECT_TYPE_RENDER_TARGET_FORMATS, g.targets),
            dsv: Sub(D3D12_PIPELINE_STATE_SUBOBJECT_TYPE_DEPTH_STENCIL_FORMAT, g.depth_format),
            samples: Sub(D3D12_PIPELINE_STATE_SUBOBJECT_TYPE_SAMPLE_DESC, g.samples),
            topology: Sub(
                D3D12_PIPELINE_STATE_SUBOBJECT_TYPE_PRIMITIVE_TOPOLOGY,
                D3D12_PRIMITIVE_TOPOLOGY_TYPE_TRIANGLE,
            ),
        };
        stream_pipeline(device, &mut stream, name, "mesh")
    };
    if depth_bounds {
        let mut stream = Stream {
            root: Sub(D3D12_PIPELINE_STATE_SUBOBJECT_TYPE_ROOT_SIGNATURE, root.as_raw()),
            ms: Sub(D3D12_PIPELINE_STATE_SUBOBJECT_TYPE_MS, ms),
            ps: Sub(D3D12_PIPELINE_STATE_SUBOBJECT_TYPE_PS, ps),
            blend: Sub(D3D12_PIPELINE_STATE_SUBOBJECT_TYPE_BLEND, host_blend(&g.blend, &g.targets)),
            mask: Sub(D3D12_PIPELINE_STATE_SUBOBJECT_TYPE_SAMPLE_MASK, sample_mask),
            raster: Sub(D3D12_PIPELINE_STATE_SUBOBJECT_TYPE_RASTERIZER, g.rasterizer),
            depth: Sub(D3D12_PIPELINE_STATE_SUBOBJECT_TYPE_DEPTH_STENCIL1, g.depth1()),
            targets: Sub(D3D12_PIPELINE_STATE_SUBOBJECT_TYPE_RENDER_TARGET_FORMATS, g.targets),
            dsv: Sub(D3D12_PIPELINE_STATE_SUBOBJECT_TYPE_DEPTH_STENCIL_FORMAT, g.depth_format),
            samples: Sub(D3D12_PIPELINE_STATE_SUBOBJECT_TYPE_SAMPLE_DESC, g.samples),
            topology: Sub(
                D3D12_PIPELINE_STATE_SUBOBJECT_TYPE_PRIMITIVE_TOPOLOGY,
                D3D12_PRIMITIVE_TOPOLOGY_TYPE_TRIANGLE,
            ),
        };
        stream_pipeline(device, &mut stream, name, "mesh")
    } else {
        build(Sub(D3D12_PIPELINE_STATE_SUBOBJECT_TYPE_DEPTH_STENCIL, g.depth))
    }
}

/// The bytes of a stage's shader code, borrowed from its translation (none
/// for an absent stage): what [`HostPipeline::new`]'s `code` points the
/// description at.
fn code_slice(t: Option<&Translated>) -> &[u8] {
    t.map_or(&[], |t| &t.host.dxil[..])
}

/// Builds a `D3D12_SHADER_BYTECODE` descriptor borrowing a DXIL slice.
fn shader_bytecode(bytes: &[u8]) -> D3D12_SHADER_BYTECODE {
    if bytes.is_empty() {
        D3D12_SHADER_BYTECODE::default()
    } else {
        D3D12_SHADER_BYTECODE {
            pShaderBytecode: bytes.as_ptr().cast(),
            BytecodeLength: bytes.len(),
        }
    }
}

struct StageRootBindings {
    user_data: Option<(u32, u32)>,
    root_cbvs: Vec<(u8, u32)>,
    root_srvs: Vec<(u8, u32)>,
    root_uavs: Vec<(u8, u32)>,
}

fn collect_stage_root_keys(
    t: &larp_shader::emit::HostShader,
    visibility: D3D12_SHADER_VISIBILITY,
    param_keys: &mut Vec<RootParamKey>,
    sampler_keys: &mut Vec<StaticSamplerKey>,
) -> StageRootBindings {
    let mut user_data = None;
    let dwords = t.user_data_dwords();
    if dwords > 0 {
        user_data = Some((param_keys.len() as u32, dwords));
        param_keys.push(RootParamKey::Constants {
            shader_register: 0,
            register_space: USER_DATA_SPACE,
            num_32bit_values: dwords,
            visibility: visibility.0,
        });
    }
    let mut root_cbvs = Vec::new();
    let mut root_srvs = Vec::new();
    let mut root_uavs = Vec::new();
    for (slots, kind, out) in [
        (&t.root_cbvs, D3D12_ROOT_PARAMETER_TYPE_CBV, &mut root_cbvs),
        (&t.root_srvs, D3D12_ROOT_PARAMETER_TYPE_SRV, &mut root_srvs),
        (&t.root_uavs, D3D12_ROOT_PARAMETER_TYPE_UAV, &mut root_uavs),
    ] {
        for &slot in slots {
            let uav = kind == D3D12_ROOT_PARAMETER_TYPE_UAV;
            // A one-view table: the title's root UAVs, a view of
            // the buffer's host copy whose size bounds the shader's
            // writes, and our table lists (`SLOT_TABLES`), which the
            // view of the scratch chunk bounds. Everything else is a
            // root descriptor: the title's root SRVs and constant
            // views, at their bytes in the host copy
            // (`crate::draw`), and ours (the tables of strides and
            // of raw view shifts, the directory of title memory by
            // address and its fault notes, ray tracing's).
            let tabled = if uav {
                !(slot == larp_shader::emit::SLOT_FAULTS
                    || slot == larp_shader::emit::sites::SLOT_RT_COUNTS
                    || crate::rt::is_positions_slot(slot))
            } else {
                kind == D3D12_ROOT_PARAMETER_TYPE_SRV && slot == larp_shader::emit::SLOT_TABLES
            };
            out.push((slot, param_keys.len() as u32));
            if tabled {
                param_keys.push(RootParamKey::Table {
                    uav,
                    base_register: u32::from(slot),
                    register_space: ROOT_CBV_SPACE,
                    visibility: visibility.0,
                });
            } else {
                param_keys.push(RootParamKey::Descriptor {
                    kind: kind.0,
                    shader_register: u32::from(slot),
                    register_space: ROOT_CBV_SPACE,
                    visibility: visibility.0,
                });
            }
        }
    }
    for (n, s) in t.static_samplers.iter().enumerate() {
        sampler_keys.push(StaticSamplerKey {
            filter: s.filter as i32,
            address: [s.address[0] as i32, s.address[1] as i32, s.address[2] as i32],
            mip_lod_bias_bits: s.mip_lod_bias.to_bits(),
            max_anisotropy: s.max_anisotropy,
            comparison: s.comparison as i32,
            border: s.border as i32,
            min_lod_bits: s.min_lod.to_bits(),
            max_lod_bits: s.max_lod.to_bits(),
            shader_register: n as u32,
            register_space: SAMPLER_SPACE,
            visibility: visibility.0,
        });
    }
    StageRootBindings {
        user_data,
        root_cbvs,
        root_srvs,
        root_uavs,
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
enum RootParamKey {
    Constants {
        shader_register: u32,
        register_space: u32,
        num_32bit_values: u32,
        visibility: i32,
    },
    Table {
        uav: bool,
        base_register: u32,
        register_space: u32,
        visibility: i32,
    },
    Descriptor {
        kind: i32,
        shader_register: u32,
        register_space: u32,
        visibility: i32,
    },
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
struct StaticSamplerKey {
    filter: i32,
    address: [i32; 3],
    mip_lod_bias_bits: u32,
    max_anisotropy: u32,
    comparison: i32,
    border: i32,
    min_lod_bits: u32,
    max_lod_bits: u32,
    shader_register: u32,
    register_space: u32,
    visibility: i32,
}

#[derive(Debug, Clone, PartialEq, Eq, Hash)]
struct RootSignatureKey {
    compute: bool,
    params: Vec<RootParamKey>,
    samplers: Vec<StaticSamplerKey>,
}

impl RootSignatureKey {
    fn resident_bytes(&self) -> usize {
        size_of::<Self>()
            + self.params.capacity() * size_of::<RootParamKey>()
            + self.samplers.capacity() * size_of::<StaticSamplerKey>()
    }
}

/// Maximum number of root signatures retained per [`RootSignatureCache`].
/// Real titles bind far fewer unique root signature layouts than pipelines, so
/// 1024 entries covers steady-state play while bounding resident COM objects and
/// key memory under unbounded shader-variant churn.
const MAX_ROOT_SIGNATURE_ENTRIES: usize = 1024;

/// Lock-free telemetry snapshot for [`RootSignatureCache`].
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub(crate) struct RootSignatureCacheMetrics {
    /// Lookups satisfied from a cached entry without invoking the builder
    /// (resident hits plus coalesced cold-miss waiters reusing the leader's
    /// newly inserted entry).
    pub(crate) hits: u64,
    /// Cold misses that invoked the root signature builder.
    pub(crate) misses: u64,
    /// Resident entries evicted to enforce the cache entry cap.
    pub(crate) evictions: u64,
    /// Number of entries currently resident in the cache.
    pub(crate) resident_entries: usize,
    /// Struct and heap bytes of keys currently resident in the cache.
    pub(crate) resident_key_bytes: usize,
}

#[derive(Default)]
struct CacheMetrics {
    hits: std::sync::atomic::AtomicU64,
    misses: std::sync::atomic::AtomicU64,
    evictions: std::sync::atomic::AtomicU64,
    resident_entries: std::sync::atomic::AtomicUsize,
    resident_key_bytes: std::sync::atomic::AtomicUsize,
}

impl CacheMetrics {
    fn snapshot(&self) -> RootSignatureCacheMetrics {
        use std::sync::atomic::Ordering::Relaxed;
        RootSignatureCacheMetrics {
            hits: self.hits.load(Relaxed),
            misses: self.misses.load(Relaxed),
            evictions: self.evictions.load(Relaxed),
            resident_entries: self.resident_entries.load(Relaxed),
            resident_key_bytes: self.resident_key_bytes.load(Relaxed),
        }
    }
}

struct RootSignatureEntries<V> {
    map: HashMap<Arc<RootSignatureKey>, Arc<V>>,
    order: VecDeque<Arc<RootSignatureKey>>,
    key_bytes: usize,
}

impl<V> Default for RootSignatureEntries<V> {
    fn default() -> Self {
        Self {
            map: HashMap::new(),
            order: VecDeque::new(),
            key_bytes: 0,
        }
    }
}

pub(crate) struct CachedRootSignature {
    root: ID3D12RootSignature,
    blob: Arc<[u8]>,
    /// Whether any static sampler received a run-specific place
    /// (`super::samplers::take_run_own`), so cache hits and coalesced
    /// waiters still suppress warm-manifest persistence.
    run_own: bool,
}

// SAFETY: D3D12 root signatures are immutable and free-threaded; the
// serialized blob bytes are immutable behind `Arc`.
unsafe impl Send for CachedRootSignature {}
// SAFETY: as above.
unsafe impl Sync for CachedRootSignature {}

struct InFlight {
    done: Mutex<bool>,
    ready: Condvar,
}

impl InFlight {
    fn new() -> Self {
        Self {
            done: Mutex::new(false),
            ready: Condvar::new(),
        }
    }

    fn wait(&self) {
        let done = self.done.lock().unwrap_or_else(|e| e.into_inner());
        let _done = self
            .ready
            .wait_while(done, |finished| !*finished)
            .unwrap_or_else(|e| e.into_inner());
    }
}

struct InFlightGuard<'a, V> {
    cache: &'a RootSignatureCache<V>,
    key: &'a RootSignatureKey,
    flight: Arc<InFlight>,
}

impl<V> Drop for InFlightGuard<'_, V> {
    fn drop(&mut self) {
        {
            let mut inflight = self.cache.inflight.lock().unwrap_or_else(|e| e.into_inner());
            if inflight
                .get(self.key)
                .is_some_and(|cur| Arc::ptr_eq(cur, &self.flight))
            {
                inflight.remove(self.key);
            }
        }
        {
            let mut done = self.flight.done.lock().unwrap_or_else(|e| e.into_inner());
            *done = true;
        }
        self.flight.ready.notify_all();
    }
}

/// Per-`Host` cache of host D3D12 root signatures and their serialized blobs.
/// Storing this on `Host` ties all cached `ID3D12RootSignature` COM lifetimes
/// to `Host` / `ID3D12Device`, while [`MAX_ROOT_SIGNATURE_ENTRIES`] bounds
/// resident entries via deterministic FIFO eviction.
pub(crate) struct RootSignatureCache<V = CachedRootSignature> {
    entries: RwLock<RootSignatureEntries<V>>,
    inflight: Mutex<HashMap<Arc<RootSignatureKey>, Arc<InFlight>>>,
    metrics: CacheMetrics,
    max_entries: usize,
}

impl<V> Default for RootSignatureCache<V> {
    fn default() -> Self {
        Self::with_max_entries(MAX_ROOT_SIGNATURE_ENTRIES)
    }
}

impl<V> RootSignatureCache<V> {
    pub(crate) fn with_max_entries(max_entries: usize) -> Self {
        Self {
            entries: RwLock::new(RootSignatureEntries::default()),
            inflight: Mutex::new(HashMap::new()),
            metrics: CacheMetrics::default(),
            max_entries: max_entries.max(1),
        }
    }

    /// Returns a lock-free atomic snapshot of cache activity and residency.
    pub(crate) fn metrics(&self) -> RootSignatureCacheMetrics {
        self.metrics.snapshot()
    }

    fn insert_bounded(
        &self,
        key: Arc<RootSignatureKey>,
        created: Arc<V>,
    ) -> (Arc<V>, Vec<Arc<V>>, Option<u64>) {
        use std::sync::atomic::Ordering::Relaxed;

        let mut evicted = Vec::new();
        let mut evicted_count = 0u64;
        let mut write = self.entries.write().unwrap_or_else(|e| e.into_inner());

        if let Some(existing) = write.map.get(key.as_ref()) {
            return (Arc::clone(existing), evicted, None);
        }

        while write.map.len() >= self.max_entries {
            let Some(oldest) = write.order.pop_front() else {
                break;
            };
            if let Some(removed) = write.map.remove(oldest.as_ref()) {
                write.key_bytes = write.key_bytes.saturating_sub(oldest.resident_bytes());
                evicted.push(removed);
                evicted_count += 1;
            }
        }

        let added_bytes = key.resident_bytes();
        write.order.push_back(Arc::clone(&key));
        write.map.insert(key, Arc::clone(&created));
        write.key_bytes += added_bytes;

        let prev_evictions = if evicted_count > 0 {
            Some(self.metrics.evictions.fetch_add(evicted_count, Relaxed))
        } else {
            None
        };
        self.metrics
            .resident_entries
            .store(write.map.len(), Relaxed);
        self.metrics
            .resident_key_bytes
            .store(write.key_bytes, Relaxed);

        (created, evicted, prev_evictions)
    }

    fn get_or_insert_with<E>(
        &self,
        key: RootSignatureKey,
        build: impl FnOnce(&RootSignatureKey) -> Result<V, E>,
    ) -> Result<Arc<V>, E> {
        use std::sync::atomic::Ordering::Relaxed;

        if let Some(hit) = self
            .entries
            .read()
            .unwrap_or_else(|e| e.into_inner())
            .map
            .get(&key)
        {
            self.metrics.hits.fetch_add(1, Relaxed);
            return Ok(Arc::clone(hit));
        }

        let key = Arc::new(key);
        loop {
            let flight = {
                let mut inflight = self.inflight.lock().unwrap_or_else(|e| e.into_inner());
                if let Some(existing) = inflight.get(key.as_ref()) {
                    Err(Arc::clone(existing))
                } else if let Some(hit) = self
                    .entries
                    .read()
                    .unwrap_or_else(|e| e.into_inner())
                    .map
                    .get(key.as_ref())
                {
                    self.metrics.hits.fetch_add(1, Relaxed);
                    return Ok(Arc::clone(hit));
                } else {
                    let flight = Arc::new(InFlight::new());
                    inflight.insert(Arc::clone(&key), Arc::clone(&flight));
                    Ok(flight)
                }
            };

            match flight {
                Err(existing) => {
                    existing.wait();
                    if let Some(hit) = self
                        .entries
                        .read()
                        .unwrap_or_else(|e| e.into_inner())
                        .map
                        .get(key.as_ref())
                    {
                        self.metrics.hits.fetch_add(1, Relaxed);
                        return Ok(Arc::clone(hit));
                    }
                }
                Ok(flight) => {
                    let guard = InFlightGuard {
                        cache: self,
                        key: key.as_ref(),
                        flight,
                    };
                    self.metrics.misses.fetch_add(1, Relaxed);
                    let created = Arc::new(build(key.as_ref())?);
                    let (entry, evicted, prev_evictions) =
                        self.insert_bounded(Arc::clone(&key), created);
                    drop(guard);
                    // Drop evicted entries outside both `entries` and `inflight` locks so
                    // resident `ID3D12RootSignature` COM references release immediately.
                    drop(evicted);
                    if prev_evictions == Some(0) {
                        tracing::debug!(
                            cap = self.max_entries,
                            "host root signature cache: reached entry cap, evicting oldest entries"
                        );
                    }
                    return Ok(entry);
                }
            }
        }
    }
}

/// Logs the host root signature cache metrics lock-free (`the end`,
/// `the diagnostics report`).
pub(crate) fn report_root_signatures(at: &str) {
    let Some(host) = crate::host::host_if_initialized() else {
        return;
    };
    let m = host.root_signatures.metrics();
    tracing::debug!(
        at,
        hits = m.hits,
        misses = m.misses,
        evictions = m.evictions,
        resident_entries = m.resident_entries,
        resident_key_bytes = m.resident_key_bytes,
        cap = MAX_ROOT_SIGNATURE_ENTRIES,
        "host root signatures: cache hits, cold misses, FIFO evictions, resident entries, and key bytes"
    );
}

/// Materializes `D3D12_ROOT_PARAMETER1`, flat `D3D12_DESCRIPTOR_RANGE1`, and
/// `D3D12_STATIC_SAMPLER_DESC` arrays for `key` on the stack frame and invokes `f`.
fn with_root_signature_descs<R>(
    key: &RootSignatureKey,
    f: impl FnOnce(&[D3D12_ROOT_PARAMETER1], &[D3D12_STATIC_SAMPLER_DESC]) -> R,
) -> R {
    let table_count = key
        .params
        .iter()
        .filter(|p| matches!(p, RootParamKey::Table { .. }))
        .count();
    let mut ranges: Vec<D3D12_DESCRIPTOR_RANGE1> = Vec::with_capacity(table_count);
    for p in &key.params {
        if let RootParamKey::Table {
            uav,
            base_register,
            register_space,
            ..
        } = *p
        {
            ranges.push(D3D12_DESCRIPTOR_RANGE1 {
                RangeType: if uav {
                    D3D12_DESCRIPTOR_RANGE_TYPE_UAV
                } else {
                    D3D12_DESCRIPTOR_RANGE_TYPE_SRV
                },
                NumDescriptors: 1,
                BaseShaderRegister: base_register,
                RegisterSpace: register_space,
                Flags: D3D12_DESCRIPTOR_RANGE_FLAG_DESCRIPTORS_VOLATILE
                    | D3D12_DESCRIPTOR_RANGE_FLAG_DATA_VOLATILE,
                OffsetInDescriptorsFromTableStart: 0,
            });
        }
    }
    let mut range_idx = 0usize;
    let params: Vec<D3D12_ROOT_PARAMETER1> = key
        .params
        .iter()
        .map(|p| match *p {
            RootParamKey::Constants {
                shader_register,
                register_space,
                num_32bit_values,
                visibility,
            } => D3D12_ROOT_PARAMETER1 {
                ParameterType: D3D12_ROOT_PARAMETER_TYPE_32BIT_CONSTANTS,
                Anonymous: D3D12_ROOT_PARAMETER1_0 {
                    Constants: D3D12_ROOT_CONSTANTS {
                        ShaderRegister: shader_register,
                        RegisterSpace: register_space,
                        Num32BitValues: num_32bit_values,
                    },
                },
                ShaderVisibility: D3D12_SHADER_VISIBILITY(visibility),
            },
            RootParamKey::Table { visibility, .. } => {
                let range: *const D3D12_DESCRIPTOR_RANGE1 = &ranges[range_idx];
                range_idx += 1;
                D3D12_ROOT_PARAMETER1 {
                    ParameterType: D3D12_ROOT_PARAMETER_TYPE_DESCRIPTOR_TABLE,
                    Anonymous: D3D12_ROOT_PARAMETER1_0 {
                        DescriptorTable: D3D12_ROOT_DESCRIPTOR_TABLE1 {
                            NumDescriptorRanges: 1,
                            pDescriptorRanges: range,
                        },
                    },
                    ShaderVisibility: D3D12_SHADER_VISIBILITY(visibility),
                }
            }
            RootParamKey::Descriptor {
                kind,
                shader_register,
                register_space,
                visibility,
            } => D3D12_ROOT_PARAMETER1 {
                ParameterType: D3D12_ROOT_PARAMETER_TYPE(kind),
                Anonymous: D3D12_ROOT_PARAMETER1_0 {
                    Descriptor: D3D12_ROOT_DESCRIPTOR1 {
                        ShaderRegister: shader_register,
                        RegisterSpace: register_space,
                        Flags: D3D12_ROOT_DESCRIPTOR_FLAG_DATA_VOLATILE,
                    },
                },
                ShaderVisibility: D3D12_SHADER_VISIBILITY(visibility),
            },
        })
        .collect();
    let samplers: Vec<D3D12_STATIC_SAMPLER_DESC> = key
        .samplers
        .iter()
        .map(|s| D3D12_STATIC_SAMPLER_DESC {
            Filter: D3D12_FILTER(s.filter),
            AddressU: D3D12_TEXTURE_ADDRESS_MODE(s.address[0]),
            AddressV: D3D12_TEXTURE_ADDRESS_MODE(s.address[1]),
            AddressW: D3D12_TEXTURE_ADDRESS_MODE(s.address[2]),
            MipLODBias: f32::from_bits(s.mip_lod_bias_bits),
            MaxAnisotropy: s.max_anisotropy,
            ComparisonFunc: D3D12_COMPARISON_FUNC(s.comparison),
            BorderColor: D3D12_STATIC_BORDER_COLOR(s.border),
            MinLOD: f32::from_bits(s.min_lod_bits),
            MaxLOD: f32::from_bits(s.max_lod_bits),
            ShaderRegister: s.shader_register,
            RegisterSpace: s.register_space,
            ShaderVisibility: D3D12_SHADER_VISIBILITY(s.visibility),
        })
        .collect();
    let out = f(&params, &samplers);
    // Keep `ranges` alive until `f` finishes reading pointers inside `params`.
    drop(params);
    drop(ranges);
    out
}

fn get_or_insert_with_run_own<V, E>(
    cache: &RootSignatureCache<V>,
    key: RootSignatureKey,
    is_run_own: impl FnOnce(&V) -> bool,
    build: impl FnOnce(&RootSignatureKey) -> Result<V, E>,
) -> Result<Arc<V>, E> {
    let entry = cache.get_or_insert_with(key, build)?;
    if is_run_own(&entry) {
        super::samplers::mark_run_own();
    }
    Ok(entry)
}

/// Returns a cached `(ID3D12RootSignature, serialized blob)` from `cache` for `key`,
/// creating and inserting it on a miss outside the cache write lock.
fn cached_root_signature(
    device: &ID3D12Device,
    cache: &RootSignatureCache,
    key: RootSignatureKey,
    stage_samplers: &[&[larp_shader::emit::StaticSampler]],
) -> windows::core::Result<Arc<CachedRootSignature>> {
    get_or_insert_with_run_own(
        cache,
        key,
        |entry| entry.run_own,
        |key| {
            // Preserve any prior `RUN_OWN` state on this thread while capturing
            // whether *this* key's static samplers got a run-specific place.
            let prev_run_own = super::samplers::take_run_own();
            // Where the driver keeps the static samplers (`super::samplers`);
            // must run before `CreateRootSignature` and appends to the blob key.
            let mut places = Vec::new();
            for samplers in stage_samplers {
                places.extend(super::samplers::places(device, samplers));
            }
            let run_own = super::samplers::take_run_own();
            if prev_run_own || run_own {
                super::samplers::mark_run_own();
            }
            let (root, blob) = with_root_signature_descs(key, |params, samplers| {
                root_signature(device, params, samplers, key.compute, &places)
            })?;
            Ok(CachedRootSignature {
                root,
                blob,
                run_own,
            })
        },
    )
}

fn root_signature_flags(compute: bool, directly_indexed: bool) -> D3D12_ROOT_SIGNATURE_FLAGS {
    let input = if compute {
        D3D12_ROOT_SIGNATURE_FLAG_NONE
    } else {
        D3D12_ROOT_SIGNATURE_FLAG_ALLOW_INPUT_ASSEMBLER_INPUT_LAYOUT
    };
    if directly_indexed {
        input
            | D3D12_ROOT_SIGNATURE_FLAG_CBV_SRV_UAV_HEAP_DIRECTLY_INDEXED
            | D3D12_ROOT_SIGNATURE_FLAG_SAMPLER_HEAP_DIRECTLY_INDEXED
    } else {
        input
    }
}

fn serialize_root_signature_blob(
    params: &[D3D12_ROOT_PARAMETER1],
    samplers: &[D3D12_STATIC_SAMPLER_DESC],
    flags: D3D12_ROOT_SIGNATURE_FLAGS,
) -> windows::core::Result<ID3DBlob> {
    let desc = D3D12_VERSIONED_ROOT_SIGNATURE_DESC {
        Version: windows::Win32::Graphics::Direct3D12::D3D_ROOT_SIGNATURE_VERSION_1_1,
        Anonymous: D3D12_VERSIONED_ROOT_SIGNATURE_DESC_0 {
            Desc_1_1: D3D12_ROOT_SIGNATURE_DESC1 {
                NumParameters: params.len() as u32,
                pParameters: params.as_ptr(),
                NumStaticSamplers: samplers.len() as u32,
                pStaticSamplers: samplers.as_ptr(),
                Flags: flags,
            },
        },
    };
    // SAFETY: the description points at live arrays; the blob is read in
    // full before it is released.
    unsafe {
        let mut blob: Option<ID3DBlob> = None;
        let mut error: Option<ID3DBlob> = None;
        if let Err(e) = D3D12SerializeVersionedRootSignature(&desc, &mut blob, Some(&mut error)) {
            if let Some(error) = error {
                let text = std::slice::from_raw_parts(
                    error.GetBufferPointer().cast::<u8>(),
                    error.GetBufferSize(),
                );
                tracing::warn!(
                    "host root signature: not serialized: {}",
                    String::from_utf8_lossy(text)
                );
            }
            return Err(e);
        }
        blob.ok_or_else(windows::core::Error::empty)
    }
}

#[cfg(test)]
fn serialize_root_signature_with_flags(
    params: &[D3D12_ROOT_PARAMETER1],
    samplers: &[D3D12_STATIC_SAMPLER_DESC],
    flags: D3D12_ROOT_SIGNATURE_FLAGS,
) -> windows::core::Result<Arc<[u8]>> {
    let blob = serialize_root_signature_blob(params, samplers, flags)?;
    // SAFETY: `blob` stays alive across the slice copy.
    let bytes = unsafe {
        std::slice::from_raw_parts(blob.GetBufferPointer().cast::<u8>(), blob.GetBufferSize())
    };
    Ok(Arc::from(bytes))
}

fn named_root_blob(serialized: &[u8], places: &[u8]) -> Arc<[u8]> {
    if places.is_empty() {
        Arc::from(serialized)
    } else {
        // Only names the cached blobs from here on.
        let mut named = Vec::with_capacity(serialized.len() + places.len());
        named.extend_from_slice(serialized);
        named.extend_from_slice(places);
        Arc::from(named)
    }
}

fn root_signature(
    device: &ID3D12Device,
    params: &[D3D12_ROOT_PARAMETER1],
    samplers: &[D3D12_STATIC_SAMPLER_DESC],
    compute: bool,
    places: &[u8],
) -> windows::core::Result<(ID3D12RootSignature, Arc<[u8]>)> {
    let serialized = serialize_root_signature_blob(
        params,
        samplers,
        root_signature_flags(compute, true),
    )?;
    // SAFETY: `serialized` stays alive across `CreateRootSignature` and slice copy.
    let bytes = unsafe {
        std::slice::from_raw_parts(
            serialized.GetBufferPointer().cast::<u8>(),
            serialized.GetBufferSize(),
        )
    };
    // SAFETY: `bytes` holds valid serialized root signature bytes.
    let root = unsafe { device.CreateRootSignature(0, bytes)? };
    let blob = named_root_blob(bytes, places);
    Ok((root, blob))
}

#[cfg(test)]
mod root_signature_cache_tests {
    use super::*;

    fn test_host_shader(
        stage: larp_shader::HwStage,
        user_data_dwords_count: u32,
        root_cbvs: Vec<u8>,
        root_srvs: Vec<u8>,
        root_uavs: Vec<u8>,
        static_samplers: Vec<larp_shader::emit::StaticSampler>,
    ) -> larp_shader::emit::HostShader {
        let user_data = if user_data_dwords_count == 0 {
            Vec::new()
        } else {
            vec![larp_shader::emit::UserData {
                index: user_data_dwords_count - 1,
                slot: 0,
                root: larp_shader::RootType::Constants,
                dword: 0,
            }]
        };
        larp_shader::emit::HostShader {
            stage,
            dxil: Vec::new(),
            user_data,
            samplers: Vec::new(),
            static_samplers,
            root_cbvs,
            root_srvs,
            root_uavs,
            root_indexed_views: Vec::new(),
            half_views: Vec::new(),
            half_accesses: 0,
            lds_meetings: [0; 2],
            constant_reads: Vec::new(),
            slot_views: Vec::new(),
        }
    }

    fn with_legacy_root_signature_descs<R>(
        stages: &[(&larp_shader::emit::HostShader, D3D12_SHADER_VISIBILITY)],
        f: impl FnOnce(&[D3D12_ROOT_PARAMETER1], &[D3D12_STATIC_SAMPLER_DESC]) -> R,
    ) -> R {
        let mut params: Vec<D3D12_ROOT_PARAMETER1> = Vec::new();
        let mut ranges: Vec<Box<D3D12_DESCRIPTOR_RANGE1>> = Vec::new();
        let mut samplers = Vec::new();
        for &(t, visibility) in stages {
            let dwords = t.user_data_dwords();
            if dwords > 0 {
                params.push(D3D12_ROOT_PARAMETER1 {
                    ParameterType: D3D12_ROOT_PARAMETER_TYPE_32BIT_CONSTANTS,
                    Anonymous: D3D12_ROOT_PARAMETER1_0 {
                        Constants: D3D12_ROOT_CONSTANTS {
                            ShaderRegister: 0,
                            RegisterSpace: USER_DATA_SPACE,
                            Num32BitValues: dwords,
                        },
                    },
                    ShaderVisibility: visibility,
                });
            }
            for (slots, kind) in [
                (&t.root_cbvs, D3D12_ROOT_PARAMETER_TYPE_CBV),
                (&t.root_srvs, D3D12_ROOT_PARAMETER_TYPE_SRV),
                (&t.root_uavs, D3D12_ROOT_PARAMETER_TYPE_UAV),
            ] {
                for &slot in slots {
                    let uav = kind == D3D12_ROOT_PARAMETER_TYPE_UAV;
                    let tabled = if uav {
                        !(slot == larp_shader::emit::SLOT_FAULTS
                            || slot == larp_shader::emit::sites::SLOT_RT_COUNTS
                            || crate::rt::is_positions_slot(slot))
                    } else {
                        kind == D3D12_ROOT_PARAMETER_TYPE_SRV
                            && slot == larp_shader::emit::SLOT_TABLES
                    };
                    if tabled {
                        ranges.push(Box::new(D3D12_DESCRIPTOR_RANGE1 {
                            RangeType: if uav {
                                D3D12_DESCRIPTOR_RANGE_TYPE_UAV
                            } else {
                                D3D12_DESCRIPTOR_RANGE_TYPE_SRV
                            },
                            NumDescriptors: 1,
                            BaseShaderRegister: u32::from(slot),
                            RegisterSpace: ROOT_CBV_SPACE,
                            Flags: D3D12_DESCRIPTOR_RANGE_FLAG_DESCRIPTORS_VOLATILE
                                | D3D12_DESCRIPTOR_RANGE_FLAG_DATA_VOLATILE,
                            OffsetInDescriptorsFromTableStart: 0,
                        }));
                        let range: *const D3D12_DESCRIPTOR_RANGE1 = &**ranges.last().unwrap();
                        params.push(D3D12_ROOT_PARAMETER1 {
                            ParameterType: D3D12_ROOT_PARAMETER_TYPE_DESCRIPTOR_TABLE,
                            Anonymous: D3D12_ROOT_PARAMETER1_0 {
                                DescriptorTable: D3D12_ROOT_DESCRIPTOR_TABLE1 {
                                    NumDescriptorRanges: 1,
                                    pDescriptorRanges: range,
                                },
                            },
                            ShaderVisibility: visibility,
                        });
                        continue;
                    }
                    params.push(D3D12_ROOT_PARAMETER1 {
                        ParameterType: kind,
                        Anonymous: D3D12_ROOT_PARAMETER1_0 {
                            Descriptor: D3D12_ROOT_DESCRIPTOR1 {
                                ShaderRegister: u32::from(slot),
                                RegisterSpace: ROOT_CBV_SPACE,
                                Flags: D3D12_ROOT_DESCRIPTOR_FLAG_DATA_VOLATILE,
                            },
                        },
                        ShaderVisibility: visibility,
                    });
                }
            }
            for (n, s) in t.static_samplers.iter().enumerate() {
                samplers.push(D3D12_STATIC_SAMPLER_DESC {
                    Filter: D3D12_FILTER(s.filter as i32),
                    AddressU: D3D12_TEXTURE_ADDRESS_MODE(s.address[0] as i32),
                    AddressV: D3D12_TEXTURE_ADDRESS_MODE(s.address[1] as i32),
                    AddressW: D3D12_TEXTURE_ADDRESS_MODE(s.address[2] as i32),
                    MipLODBias: s.mip_lod_bias,
                    MaxAnisotropy: s.max_anisotropy,
                    ComparisonFunc: D3D12_COMPARISON_FUNC(s.comparison as i32),
                    BorderColor: D3D12_STATIC_BORDER_COLOR(s.border as i32),
                    MinLOD: s.min_lod,
                    MaxLOD: s.max_lod,
                    ShaderRegister: n as u32,
                    RegisterSpace: SAMPLER_SPACE,
                    ShaderVisibility: visibility,
                });
            }
        }
        let out = f(&params, &samplers);
        drop(params);
        drop(ranges);
        out
    }

    fn assert_root_signature_descs_eq(
        a_params: &[D3D12_ROOT_PARAMETER1],
        a_samplers: &[D3D12_STATIC_SAMPLER_DESC],
        b_params: &[D3D12_ROOT_PARAMETER1],
        b_samplers: &[D3D12_STATIC_SAMPLER_DESC],
    ) {
        assert_eq!(a_params.len(), b_params.len());
        for (a, b) in a_params.iter().zip(b_params.iter()) {
            assert_eq!(a.ParameterType.0, b.ParameterType.0);
            assert_eq!(a.ShaderVisibility.0, b.ShaderVisibility.0);
            // SAFETY: active union variant is determined by `ParameterType`.
            unsafe {
                if a.ParameterType == D3D12_ROOT_PARAMETER_TYPE_32BIT_CONSTANTS {
                    let (ac, bc) = (a.Anonymous.Constants, b.Anonymous.Constants);
                    assert_eq!(ac.ShaderRegister, bc.ShaderRegister);
                    assert_eq!(ac.RegisterSpace, bc.RegisterSpace);
                    assert_eq!(ac.Num32BitValues, bc.Num32BitValues);
                } else if a.ParameterType == D3D12_ROOT_PARAMETER_TYPE_DESCRIPTOR_TABLE {
                    let (at, bt) = (a.Anonymous.DescriptorTable, b.Anonymous.DescriptorTable);
                    assert_eq!(at.NumDescriptorRanges, bt.NumDescriptorRanges);
                    assert_eq!(at.NumDescriptorRanges, 1);
                    let (ar, br) = (&*at.pDescriptorRanges, &*bt.pDescriptorRanges);
                    assert_eq!(ar.RangeType.0, br.RangeType.0);
                    assert_eq!(ar.NumDescriptors, br.NumDescriptors);
                    assert_eq!(ar.BaseShaderRegister, br.BaseShaderRegister);
                    assert_eq!(ar.RegisterSpace, br.RegisterSpace);
                    assert_eq!(ar.Flags.0, br.Flags.0);
                    assert_eq!(
                        ar.OffsetInDescriptorsFromTableStart,
                        br.OffsetInDescriptorsFromTableStart
                    );
                } else {
                    let (ad, bd) = (a.Anonymous.Descriptor, b.Anonymous.Descriptor);
                    assert_eq!(ad.ShaderRegister, bd.ShaderRegister);
                    assert_eq!(ad.RegisterSpace, bd.RegisterSpace);
                    assert_eq!(ad.Flags.0, bd.Flags.0);
                }
            }
        }
        assert_eq!(a_samplers.len(), b_samplers.len());
        for (a, b) in a_samplers.iter().zip(b_samplers.iter()) {
            assert_eq!(a.Filter.0, b.Filter.0);
            assert_eq!(a.AddressU.0, b.AddressU.0);
            assert_eq!(a.AddressV.0, b.AddressV.0);
            assert_eq!(a.AddressW.0, b.AddressW.0);
            assert_eq!(a.MipLODBias.to_bits(), b.MipLODBias.to_bits());
            assert_eq!(a.MaxAnisotropy, b.MaxAnisotropy);
            assert_eq!(a.ComparisonFunc.0, b.ComparisonFunc.0);
            assert_eq!(a.BorderColor.0, b.BorderColor.0);
            assert_eq!(a.MinLOD.to_bits(), b.MinLOD.to_bits());
            assert_eq!(a.MaxLOD.to_bits(), b.MaxLOD.to_bits());
            assert_eq!(a.ShaderRegister, b.ShaderRegister);
            assert_eq!(a.RegisterSpace, b.RegisterSpace);
            assert_eq!(a.ShaderVisibility.0, b.ShaderVisibility.0);
        }
    }

    #[test]
    fn root_signature_key_distinguishes_compute_params_samplers_and_float_bits() {
        let base_sampler = StaticSamplerKey {
            filter: 0,
            address: [1, 1, 1],
            mip_lod_bias_bits: 0.0f32.to_bits(),
            max_anisotropy: 1,
            comparison: 0,
            border: 0,
            min_lod_bits: 0.0f32.to_bits(),
            max_lod_bits: 100.0f32.to_bits(),
            shader_register: 0,
            register_space: SAMPLER_SPACE,
            visibility: D3D12_SHADER_VISIBILITY_PIXEL.0,
        };
        let a = RootSignatureKey {
            compute: false,
            params: vec![RootParamKey::Constants {
                shader_register: 0,
                register_space: USER_DATA_SPACE,
                num_32bit_values: 8,
                visibility: D3D12_SHADER_VISIBILITY_VERTEX.0,
            }],
            samplers: vec![base_sampler],
        };
        let mut same = a.clone();
        assert_eq!(a, same);

        same.compute = true;
        assert_ne!(a, same);
        same.compute = false;
        same.params.push(RootParamKey::Table {
            uav: true,
            base_register: 0,
            register_space: ROOT_CBV_SPACE,
            visibility: D3D12_SHADER_VISIBILITY_PIXEL.0,
        });
        assert_ne!(a, same);
        same.params.pop();
        same.samplers[0].min_lod_bits = (-0.0f32).to_bits();
        assert_ne!(a, same);
    }

    struct TrackedEntry {
        drops: Arc<std::sync::atomic::AtomicUsize>,
    }

    impl Drop for TrackedEntry {
        fn drop(&mut self) {
            self.drops.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
        }
    }

    fn test_key_with_layout(
        constants: u32,
        extra_tables: usize,
        samplers: usize,
    ) -> RootSignatureKey {
        let mut params = Vec::with_capacity(1 + extra_tables);
        params.push(RootParamKey::Constants {
            shader_register: 0,
            register_space: USER_DATA_SPACE,
            num_32bit_values: constants,
            visibility: D3D12_SHADER_VISIBILITY_ALL.0,
        });
        for i in 0..extra_tables {
            params.push(RootParamKey::Table {
                uav: i % 2 == 1,
                base_register: i as u32,
                register_space: ROOT_CBV_SPACE,
                visibility: D3D12_SHADER_VISIBILITY_PIXEL.0,
            });
        }
        let samplers = (0..samplers)
            .map(|n| StaticSamplerKey {
                filter: 0,
                address: [1, 1, 1],
                mip_lod_bias_bits: 0.0f32.to_bits(),
                max_anisotropy: 1,
                comparison: 0,
                border: 0,
                min_lod_bits: 0.0f32.to_bits(),
                max_lod_bits: 100.0f32.to_bits(),
                shader_register: n as u32,
                register_space: SAMPLER_SPACE,
                visibility: D3D12_SHADER_VISIBILITY_PIXEL.0,
            })
            .collect();
        RootSignatureKey {
            compute: constants % 2 == 0,
            params,
            samplers,
        }
    }

    #[test]
    fn root_signature_cache_releases_entries_on_drop_and_isolates_instances() {
        use std::sync::atomic::{AtomicUsize, Ordering};

        let key = RootSignatureKey {
            compute: false,
            params: vec![RootParamKey::Constants {
                shader_register: 0,
                register_space: USER_DATA_SPACE,
                num_32bit_values: 4,
                visibility: D3D12_SHADER_VISIBILITY_VERTEX.0,
            }],
            samplers: Vec::new(),
        };
        let key_bytes = key.resident_bytes();

        let drops_a = Arc::new(AtomicUsize::new(0));
        let builds_a = AtomicUsize::new(0);
        let cache_a = RootSignatureCache::<TrackedEntry>::default();
        let hit_1 = cache_a
            .get_or_insert_with(key.clone(), |_| {
                builds_a.fetch_add(1, Ordering::SeqCst);
                Ok::<_, std::convert::Infallible>(TrackedEntry {
                    drops: Arc::clone(&drops_a),
                })
            })
            .unwrap();
        let hit_2 = cache_a
            .get_or_insert_with(key.clone(), |_| {
                builds_a.fetch_add(1, Ordering::SeqCst);
                Ok::<_, std::convert::Infallible>(TrackedEntry {
                    drops: Arc::clone(&drops_a),
                })
            })
            .unwrap();
        assert_eq!(builds_a.load(Ordering::SeqCst), 1);
        assert!(Arc::ptr_eq(&hit_1, &hit_2));
        assert_eq!(
            cache_a.metrics(),
            RootSignatureCacheMetrics {
                hits: 1,
                misses: 1,
                evictions: 0,
                resident_entries: 1,
                resident_key_bytes: key_bytes,
            }
        );
        let weak_a = Arc::downgrade(&hit_1);
        drop(hit_1);
        drop(hit_2);
        assert_eq!(drops_a.load(Ordering::SeqCst), 0);
        assert!(weak_a.upgrade().is_some());

        // A new cache (as on a recreated `Host`) misses for the identical key.
        let drops_b = Arc::new(AtomicUsize::new(0));
        let builds_b = AtomicUsize::new(0);
        let cache_b = RootSignatureCache::<TrackedEntry>::default();
        let entry_b = cache_b
            .get_or_insert_with(key, |_| {
                builds_b.fetch_add(1, Ordering::SeqCst);
                Ok::<_, std::convert::Infallible>(TrackedEntry {
                    drops: Arc::clone(&drops_b),
                })
            })
            .unwrap();
        assert_eq!(builds_b.load(Ordering::SeqCst), 1);
        assert_eq!(
            cache_b.metrics(),
            RootSignatureCacheMetrics {
                hits: 0,
                misses: 1,
                evictions: 0,
                resident_entries: 1,
                resident_key_bytes: key_bytes,
            }
        );

        // Dropping `cache_a` releases all cached entries immediately.
        drop(cache_a);
        assert_eq!(drops_a.load(Ordering::SeqCst), 1);
        assert!(weak_a.upgrade().is_none());

        // Dropping `cache_b` releases its table reference while `entry_b` stays valid until dropped.
        drop(cache_b);
        assert_eq!(drops_b.load(Ordering::SeqCst), 0);
        drop(entry_b);
        assert_eq!(drops_b.load(Ordering::SeqCst), 1);
    }

    #[test]
    fn root_signature_golden_serialization_matches_legacy_builder() {
        let sampler_linear = larp_shader::emit::StaticSampler {
            filter: D3D12_FILTER_MIN_MAG_MIP_LINEAR.0 as u32,
            address: [1, 2, D3D12_TEXTURE_ADDRESS_MODE_CLAMP.0 as u32],
            mip_lod_bias: -0.5,
            max_anisotropy: 1,
            comparison: D3D12_COMPARISON_FUNC_LESS.0 as u32,
            border: 1,
            min_lod: 0.25,
            max_lod: 7.5,
        };
        let sampler_aniso = larp_shader::emit::StaticSampler {
            filter: 0x55,
            address: [4, 5, 1],
            mip_lod_bias: 1.25,
            max_anisotropy: 8,
            comparison: D3D12_COMPARISON_FUNC_NEVER.0 as u32,
            border: 2,
            min_lod: 0.0,
            max_lod: 15.0,
        };
        let sampler_point = larp_shader::emit::StaticSampler {
            filter: D3D12_FILTER_MIN_MAG_MIP_POINT.0 as u32,
            address: [D3D12_TEXTURE_ADDRESS_MODE_CLAMP.0 as u32; 3],
            mip_lod_bias: 0.0,
            max_anisotropy: 1,
            comparison: D3D12_COMPARISON_FUNC_EQUAL.0 as u32,
            border: 0,
            min_lod: 0.0,
            max_lod: 0.0,
        };

        let vs = test_host_shader(
            larp_shader::HwStage::Vs,
            8,
            vec![0, 2],
            vec![1, larp_shader::emit::SLOT_TABLES],
            vec![0],
            vec![sampler_linear],
        );
        let ps = test_host_shader(
            larp_shader::HwStage::Ps,
            4,
            vec![3],
            vec![4],
            vec![
                1,
                larp_shader::emit::SLOT_FAULTS,
                larp_shader::emit::sites::SLOT_RT_COUNTS,
                crate::rt::SLOT_POOL,
            ],
            vec![sampler_aniso, sampler_point],
        );
        let cs = test_host_shader(
            larp_shader::HwStage::Cs,
            12,
            vec![0],
            vec![0, larp_shader::emit::SLOT_TABLES],
            vec![0, larp_shader::emit::SLOT_FAULTS],
            vec![sampler_linear],
        );

        let minimal_vs = test_host_shader(
            larp_shader::HwStage::Vs,
            0,
            vec![0],
            Vec::new(),
            Vec::new(),
            Vec::new(),
        );

        let graphics_stages = [
            (&vs, D3D12_SHADER_VISIBILITY_VERTEX),
            (&ps, D3D12_SHADER_VISIBILITY_PIXEL),
        ];
        let compute_stages = [(&cs, D3D12_SHADER_VISIBILITY_ALL)];
        let minimal_stages = [(&minimal_vs, D3D12_SHADER_VISIBILITY_VERTEX)];

        // Test executables lack Agility SDK (`D3D12SDKVersion`), so System32 `d3d12.dll`
        // may reject the `*_HEAP_DIRECTLY_INDEXED` root signature flags (`0xc00`).
        // Probe an empty root signature once so we exercise `0xc00` when supported and
        // otherwise validate full descriptor/sampler serialization with baseline flags.
        let directly_indexed = serialize_root_signature_with_flags(
            &[],
            &[],
            D3D12_ROOT_SIGNATURE_FLAG_CBV_SRV_UAV_HEAP_DIRECTLY_INDEXED
                | D3D12_ROOT_SIGNATURE_FLAG_SAMPLER_HEAP_DIRECTLY_INDEXED,
        )
        .is_ok();

        for (stages, compute) in [
            (graphics_stages.as_slice(), false),
            (compute_stages.as_slice(), true),
            (minimal_stages.as_slice(), false),
        ] {
            let mut param_keys = Vec::new();
            let mut sampler_keys = Vec::new();
            let mut stage_bindings = Vec::new();
            for &(shader, visibility) in stages {
                stage_bindings.push(collect_stage_root_keys(
                    shader,
                    visibility,
                    &mut param_keys,
                    &mut sampler_keys,
                ));
            }
            if !compute && stages.len() == 2 {
                assert_eq!(stage_bindings[0].user_data, Some((0, 8)));
                assert_eq!(stage_bindings[0].root_cbvs, vec![(0, 1), (2, 2)]);
                assert_eq!(
                    stage_bindings[0].root_srvs,
                    vec![(1, 3), (larp_shader::emit::SLOT_TABLES, 4)]
                );
                assert_eq!(stage_bindings[0].root_uavs, vec![(0, 5)]);
            }
            let key = RootSignatureKey {
                compute,
                params: param_keys,
                samplers: sampler_keys,
            };
            let prod_flags = root_signature_flags(key.compute, true);
            assert!(prod_flags.contains(D3D12_ROOT_SIGNATURE_FLAG_CBV_SRV_UAV_HEAP_DIRECTLY_INDEXED));
            assert!(prod_flags.contains(D3D12_ROOT_SIGNATURE_FLAG_SAMPLER_HEAP_DIRECTLY_INDEXED));
            assert_eq!(
                prod_flags.contains(D3D12_ROOT_SIGNATURE_FLAG_ALLOW_INPUT_ASSEMBLER_INPUT_LAYOUT),
                !key.compute
            );
            let flags = root_signature_flags(key.compute, directly_indexed);
            let (legacy_blob, cached_blob) = with_legacy_root_signature_descs(
                stages,
                |legacy_params, legacy_samplers| {
                    with_root_signature_descs(&key, |cached_params, cached_samplers| {
                        assert_root_signature_descs_eq(
                            legacy_params,
                            legacy_samplers,
                            cached_params,
                            cached_samplers,
                        );
                        let legacy = serialize_root_signature_with_flags(
                            legacy_params,
                            legacy_samplers,
                            flags,
                        )
                        .expect("legacy root signature should serialize");
                        let cached = serialize_root_signature_with_flags(
                            cached_params,
                            cached_samplers,
                            flags,
                        )
                        .expect("cached root signature should serialize");
                        (legacy, cached)
                    })
                },
            );
            assert!(!legacy_blob.is_empty());
            assert_eq!(&*legacy_blob, &*cached_blob);
        }
    }

    #[test]
    fn borrowed_code_names_blobs_as_copied_code_did() {
        let vs: Vec<u8> = (0..4096u32).map(|i| (i * 31 % 251) as u8).collect();
        let ps: Vec<u8> = (0..777u32).map(|i| (i * 7 % 13) as u8).collect();
        // The copies the names were made of before: a stage's bytes out of
        // its description, none for an absent stage.
        let copied = |code: Option<&[u8]>| -> Vec<u8> {
            let desc = code.map_or(D3D12_SHADER_BYTECODE::default(), shader_bytecode);
            if desc.pShaderBytecode.is_null() {
                return Vec::new();
            }
            // SAFETY: points at `code`, alive here.
            unsafe {
                std::slice::from_raw_parts(desc.pShaderBytecode.cast::<u8>(), desc.BytecodeLength)
            }
            .to_vec()
        };
        let root = [9u8, 8, 7];
        let gs = [5u8; 33];
        for (kind, code, state) in [
            ("compute", vec![Some(&vs[..])], ""),
            ("graphics", vec![Some(&vs[..]), Some(&ps[..])], "state"),
            ("graphics", vec![Some(&vs[..]), None], "state"),
            ("mesh triangles", vec![Some(&ps[..]), Some(&vs[..])], "mesh state"),
        ] {
            let borrowed: Vec<&[u8]> = code.iter().map(|c| c.unwrap_or(&[])).collect();
            let copies: Vec<Vec<u8>> = code.iter().map(|&c| copied(c)).collect();
            let copies: Vec<&[u8]> = copies.iter().map(|c| &c[..]).collect();
            assert_eq!(
                super::super::blobs::name(kind, &root, &borrowed, state),
                super::super::blobs::name(kind, &root, &copies, state),
                "{kind}"
            );
            let mut with_gs = borrowed.clone();
            with_gs.push(&gs);
            let mut copies_gs = copies.clone();
            copies_gs.push(&gs);
            assert_eq!(
                super::super::blobs::name(kind, &root, &with_gs, state),
                super::super::blobs::name(kind, &root, &copies_gs, state),
            );
        }
        assert!(code_slice(None).is_empty());
    }

    #[test]
    fn shader_bytecode_handles_empty_and_non_empty_slices() {
        let empty = shader_bytecode(&[]);
        assert!(empty.pShaderBytecode.is_null());
        assert_eq!(empty.BytecodeLength, 0);

        let buf = [1u8, 2, 3, 4];
        let valid = shader_bytecode(&buf);
        assert_eq!(valid.pShaderBytecode, buf.as_ptr().cast());
        assert_eq!(valid.BytecodeLength, buf.len());
    }

    #[test]
    fn named_root_blob_appends_sampler_places_without_changing_empty_case() {
        let serialized = [0xAAu8, 0xBB, 0xCC, 0xDD];
        assert_eq!(&*named_root_blob(&serialized, &[]), &serialized);
        let places = b"sampler places\x01\x00\x00\x00";
        let combined = named_root_blob(&serialized, places);
        assert_eq!(&combined[..serialized.len()], &serialized);
        assert_eq!(&combined[serialized.len()..], places);
    }

    #[test]
    fn root_signature_cache_coalesces_eight_concurrent_cold_misses() {
        use std::sync::Barrier;
        use std::sync::atomic::{AtomicUsize, Ordering};
        use std::time::Duration;

        const WORKERS: usize = 8;
        let cache = RootSignatureCache::<usize>::default();
        let start = Barrier::new(WORKERS);
        let calls = AtomicUsize::new(0);
        let key = RootSignatureKey {
            compute: true,
            params: vec![RootParamKey::Constants {
                shader_register: 0,
                register_space: USER_DATA_SPACE,
                num_32bit_values: 8,
                visibility: D3D12_SHADER_VISIBILITY_ALL.0,
            }],
            samplers: Vec::new(),
        };

        let expected_key_bytes = key.resident_bytes();
        let results: Vec<Arc<usize>> = std::thread::scope(|scope| {
            let handles: Vec<_> = (0..WORKERS)
                .map(|_| {
                    let cache = &cache;
                    let start = &start;
                    let calls = &calls;
                    let key = key.clone();
                    scope.spawn(move || {
                        start.wait();
                        cache
                            .get_or_insert_with(key, |_| {
                                calls.fetch_add(1, Ordering::SeqCst);
                                std::thread::sleep(Duration::from_millis(40));
                                Ok::<_, std::convert::Infallible>(777)
                            })
                            .unwrap()
                    })
                })
                .collect();
            handles.into_iter().map(|h| h.join().unwrap()).collect()
        });

        assert_eq!(calls.load(Ordering::SeqCst), 1);
        for hit in &results[1..] {
            assert!(Arc::ptr_eq(&results[0], hit));
        }
        assert_eq!(*results[0], 777);
        assert!(cache.inflight.lock().unwrap().is_empty());
        assert_eq!(
            cache.metrics(),
            RootSignatureCacheMetrics {
                hits: (WORKERS - 1) as u64,
                misses: 1,
                evictions: 0,
                resident_entries: 1,
                resident_key_bytes: expected_key_bytes,
            }
        );
    }

    #[test]
    fn root_signature_cache_allows_different_keys_in_parallel() {
        use std::time::Duration;

        let cache = RootSignatureCache::<u32>::default();
        let entered = (Mutex::new(0usize), Condvar::new());
        let key_a = RootSignatureKey {
            compute: false,
            params: vec![RootParamKey::Constants {
                shader_register: 0,
                register_space: USER_DATA_SPACE,
                num_32bit_values: 4,
                visibility: D3D12_SHADER_VISIBILITY_VERTEX.0,
            }],
            samplers: Vec::new(),
        };
        let key_b = RootSignatureKey {
            compute: true,
            params: vec![RootParamKey::Constants {
                shader_register: 0,
                register_space: USER_DATA_SPACE,
                num_32bit_values: 8,
                visibility: D3D12_SHADER_VISIBILITY_ALL.0,
            }],
            samplers: Vec::new(),
        };

        let expected_key_bytes = key_a.resident_bytes() + key_b.resident_bytes();
        std::thread::scope(|scope| {
            for (key, val) in [(key_a, 1u32), (key_b, 2u32)] {
                let cache = &cache;
                let entered = &entered;
                scope.spawn(move || {
                    let got = cache
                        .get_or_insert_with(key, |_| {
                            let (count, ready) = entered;
                            let mut guard = count.lock().unwrap();
                            *guard += 1;
                            ready.notify_all();
                            let (_guard, timeout) = ready
                                .wait_timeout_while(guard, Duration::from_secs(3), |n| *n < 2)
                                .unwrap();
                            assert!(
                                !timeout.timed_out(),
                                "distinct root signature keys were serialized"
                            );
                            Ok::<_, std::convert::Infallible>(val)
                        })
                        .unwrap();
                    assert_eq!(*got, val);
                });
            }
        });
        assert!(cache.inflight.lock().unwrap().is_empty());
        assert_eq!(
            cache.metrics(),
            RootSignatureCacheMetrics {
                hits: 0,
                misses: 2,
                evictions: 0,
                resident_entries: 2,
                resident_key_bytes: expected_key_bytes,
            }
        );
    }

    #[test]
    fn root_signature_cache_cleans_up_on_error_and_panic_without_wedging_waiters() {
        use std::sync::atomic::{AtomicUsize, Ordering};
        use std::time::{Duration, Instant};

        let cache = RootSignatureCache::<u32>::default();

        // Error cleanup while another thread is waiting on the same key.
        let err_key = RootSignatureKey {
            compute: false,
            params: vec![RootParamKey::Constants {
                shader_register: 0,
                register_space: USER_DATA_SPACE,
                num_32bit_values: 2,
                visibility: D3D12_SHADER_VISIBILITY_PIXEL.0,
            }],
            samplers: Vec::new(),
        };
        let err_started = (Mutex::new(false), Condvar::new());
        let err_calls = AtomicUsize::new(0);
        std::thread::scope(|scope| {
            let t1 = scope.spawn(|| {
                cache.get_or_insert_with(err_key.clone(), |_| {
                    let (started, ready) = &err_started;
                    *started.lock().unwrap() = true;
                    ready.notify_all();
                    let deadline = Instant::now() + Duration::from_secs(2);
                    while cache
                        .inflight
                        .lock()
                        .unwrap()
                        .get(&err_key)
                        .is_some_and(|f| Arc::strong_count(f) < 3)
                        && Instant::now() < deadline
                    {
                        std::thread::sleep(Duration::from_millis(1));
                    }
                    std::thread::sleep(Duration::from_millis(2));
                    if err_calls.fetch_add(1, Ordering::SeqCst) == 0 {
                        Err("simulated root signature build failure")
                    } else {
                        Ok(42)
                    }
                })
            });
            let t2 = scope.spawn(|| {
                let (started, ready) = &err_started;
                let guard = started.lock().unwrap();
                let _guard = ready.wait_while(guard, |s| !*s).unwrap();
                cache.get_or_insert_with(err_key.clone(), |_| {
                    err_calls.fetch_add(1, Ordering::SeqCst);
                    Ok::<_, &'static str>(42)
                })
            });
            assert!(t1.join().unwrap().is_err());
            assert_eq!(*t2.join().unwrap().unwrap(), 42);
        });
        assert!(cache.inflight.lock().unwrap().is_empty());
        let err_key_bytes = err_key.resident_bytes();
        assert_eq!(
            cache.metrics(),
            RootSignatureCacheMetrics {
                hits: 0,
                misses: 2,
                evictions: 0,
                resident_entries: 1,
                resident_key_bytes: err_key_bytes,
            }
        );

        // Panic cleanup while another thread is waiting on the same key.
        let panic_key = RootSignatureKey {
            compute: true,
            params: vec![RootParamKey::Constants {
                shader_register: 0,
                register_space: USER_DATA_SPACE,
                num_32bit_values: 6,
                visibility: D3D12_SHADER_VISIBILITY_ALL.0,
            }],
            samplers: Vec::new(),
        };
        let panic_key_bytes = panic_key.resident_bytes();
        let panic_started = (Mutex::new(false), Condvar::new());
        std::thread::scope(|scope| {
            let t1 = scope.spawn(|| {
                std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                    let _ = cache.get_or_insert_with(
                        panic_key.clone(),
                        |_| -> Result<u32, std::convert::Infallible> {
                            let (started, ready) = &panic_started;
                            *started.lock().unwrap() = true;
                            ready.notify_all();
                            let deadline = Instant::now() + Duration::from_secs(2);
                            while cache
                                .inflight
                                .lock()
                                .unwrap()
                                .get(&panic_key)
                                .is_some_and(|f| Arc::strong_count(f) < 3)
                                && Instant::now() < deadline
                            {
                                std::thread::sleep(Duration::from_millis(1));
                            }
                            std::thread::sleep(Duration::from_millis(2));
                            panic!("simulated panic in builder");
                        },
                    );
                }))
            });
            let t2 = scope.spawn(|| {
                let (started, ready) = &panic_started;
                let guard = started.lock().unwrap();
                let _guard = ready.wait_while(guard, |s| !*s).unwrap();
                cache
                    .get_or_insert_with(panic_key.clone(), |_| {
                        Ok::<_, std::convert::Infallible>(99)
                    })
                    .unwrap()
            });
            assert!(t1.join().unwrap().is_err());
            assert_eq!(*t2.join().unwrap(), 99);
        });
        assert!(cache.inflight.lock().unwrap().is_empty());
        let cached = cache
            .get_or_insert_with(panic_key, |_| -> Result<u32, std::convert::Infallible> {
                panic!("should hit cached entry after waiter retry succeeded")
            })
            .unwrap();
        assert_eq!(*cached, 99);
        assert_eq!(
            cache.metrics(),
            RootSignatureCacheMetrics {
                hits: 1,
                misses: 4,
                evictions: 0,
                resident_entries: 2,
                resident_key_bytes: err_key_bytes + panic_key_bytes,
            }
        );
    }

    #[test]
    fn root_signature_cache_propagates_run_own_on_hits_and_coalesced_waits() {
        use std::sync::Barrier;
        use std::time::Duration;

        #[derive(Clone, Copy)]
        struct Entry {
            run_own: bool,
        }

        let _ = super::super::samplers::take_run_own();

        let cache = RootSignatureCache::<Entry>::default();
        let run_own_key = RootSignatureKey {
            compute: false,
            params: Vec::new(),
            samplers: Vec::new(),
        };
        let reusable_key = RootSignatureKey {
            compute: true,
            params: Vec::new(),
            samplers: Vec::new(),
        };

        const WORKERS: usize = 8;
        let start = Barrier::new(WORKERS);
        let flags: Vec<bool> = std::thread::scope(|scope| {
            let handles: Vec<_> = (0..WORKERS)
                .map(|_| {
                    let cache = &cache;
                    let start = &start;
                    let key = run_own_key.clone();
                    scope.spawn(move || {
                        let _ = super::super::samplers::take_run_own();
                        start.wait();
                        let _entry = get_or_insert_with_run_own(
                            cache,
                            key,
                            |e| e.run_own,
                            |_| {
                                std::thread::sleep(Duration::from_millis(25));
                                super::super::samplers::mark_run_own();
                                Ok::<_, std::convert::Infallible>(Entry {
                                    run_own: super::super::samplers::take_run_own(),
                                })
                            },
                        )
                        .unwrap();
                        super::super::samplers::take_run_own()
                    })
                })
                .collect();
            handles.into_iter().map(|h| h.join().unwrap()).collect()
        });
        assert!(
            flags.into_iter().all(|f| f),
            "all 8 threads (leader + coalesced waiters) must observe run_own=true"
        );

        // Warm hit on the same thread also sets `RUN_OWN`.
        let _ = super::super::samplers::take_run_own();
        let _ = get_or_insert_with_run_own(
            &cache,
            run_own_key,
            |e| e.run_own,
            |_| -> Result<Entry, std::convert::Infallible> { unreachable!("expected warm hit") },
        )
        .unwrap();
        assert!(super::super::samplers::take_run_own());

        // Reusable layout leaves `RUN_OWN` false across miss and warm hit.
        let _ = get_or_insert_with_run_own(
            &cache,
            reusable_key.clone(),
            |e| e.run_own,
            |_| Ok::<_, std::convert::Infallible>(Entry { run_own: false }),
        )
        .unwrap();
        assert!(!super::super::samplers::take_run_own());
        let _ = get_or_insert_with_run_own(
            &cache,
            reusable_key,
            |e| e.run_own,
            |_| -> Result<Entry, std::convert::Infallible> { unreachable!("expected warm hit") },
        )
        .unwrap();
        assert!(!super::super::samplers::take_run_own());
    }

    #[test]
    fn root_signature_cache_evicts_oldest_entries_at_default_cap_and_tracks_metrics() {
        use std::sync::Weak;
        use std::sync::atomic::{AtomicUsize, Ordering};

        const OVERFLOW: usize = 64;
        const TOTAL: usize = MAX_ROOT_SIGNATURE_ENTRIES + OVERFLOW;

        let cache = RootSignatureCache::<TrackedEntry>::default();
        let keys: Vec<RootSignatureKey> = (0..TOTAL)
            .map(|i| test_key_with_layout(i as u32, (i % 4) + 1, i % 3))
            .collect();
        let key_bytes: Vec<usize> = keys.iter().map(RootSignatureKey::resident_bytes).collect();
        let drops: Vec<Arc<AtomicUsize>> =
            (0..TOTAL).map(|_| Arc::new(AtomicUsize::new(0))).collect();
        let mut weaks: Vec<Weak<TrackedEntry>> = Vec::with_capacity(TOTAL);

        for i in 0..TOTAL {
            let entry = cache
                .get_or_insert_with(keys[i].clone(), |_| {
                    Ok::<_, std::convert::Infallible>(TrackedEntry {
                        drops: Arc::clone(&drops[i]),
                    })
                })
                .unwrap();
            weaks.push(Arc::downgrade(&entry));
            // Drop caller ref immediately (mirroring `HostPipeline::new`) so cache
            // eviction drops the entry right away.
            drop(entry);

            if i + 1 == MAX_ROOT_SIGNATURE_ENTRIES {
                let expected_bytes: usize = key_bytes[..MAX_ROOT_SIGNATURE_ENTRIES].iter().sum();
                assert_eq!(
                    cache.metrics(),
                    RootSignatureCacheMetrics {
                        hits: 0,
                        misses: MAX_ROOT_SIGNATURE_ENTRIES as u64,
                        evictions: 0,
                        resident_entries: MAX_ROOT_SIGNATURE_ENTRIES,
                        resident_key_bytes: expected_bytes,
                    }
                );
            }
        }

        let surviving_bytes: usize = key_bytes[OVERFLOW..].iter().sum();
        assert_eq!(
            cache.metrics(),
            RootSignatureCacheMetrics {
                hits: 0,
                misses: TOTAL as u64,
                evictions: OVERFLOW as u64,
                resident_entries: MAX_ROOT_SIGNATURE_ENTRIES,
                resident_key_bytes: surviving_bytes,
            }
        );
        for i in 0..OVERFLOW {
            assert_eq!(drops[i].load(Ordering::SeqCst), 1, "entry {i} must drop on eviction");
            assert!(weaks[i].upgrade().is_none(), "evicted entry {i} must be gone");
        }
        for i in OVERFLOW..TOTAL {
            assert_eq!(drops[i].load(Ordering::SeqCst), 0, "surviving entry {i} must remain");
            assert!(weaks[i].upgrade().is_some(), "surviving entry {i} must stay resident");
        }

        // Hitting surviving entries keeps FIFO order unchanged and adds zero evictions.
        let hit_indices = [OVERFLOW, OVERFLOW + 1, TOTAL - 1];
        for &idx in &hit_indices {
            let hit = cache
                .get_or_insert_with(
                    keys[idx].clone(),
                    |_| -> Result<TrackedEntry, std::convert::Infallible> {
                        panic!("expected surviving entry {idx} to hit")
                    },
                )
                .unwrap();
            assert!(weaks[idx].upgrade().is_some_and(|cur| Arc::ptr_eq(&cur, &hit)));
        }
        assert_eq!(
            cache.metrics(),
            RootSignatureCacheMetrics {
                hits: hit_indices.len() as u64,
                misses: TOTAL as u64,
                evictions: OVERFLOW as u64,
                resident_entries: MAX_ROOT_SIGNATURE_ENTRIES,
                resident_key_bytes: surviving_bytes,
            }
        );

        // Re-inserting an evicted key misses and evicts the next oldest entry (`OVERFLOW`).
        let reinserted_drops = Arc::new(AtomicUsize::new(0));
        let reinserted_key = keys[0].clone();
        let reinserted_bytes = reinserted_key.resident_bytes();
        let reinserted = cache
            .get_or_insert_with(reinserted_key, |_| {
                Ok::<_, std::convert::Infallible>(TrackedEntry {
                    drops: Arc::clone(&reinserted_drops),
                })
            })
            .unwrap();
        let reinserted_weak = Arc::downgrade(&reinserted);
        drop(reinserted);

        assert_eq!(drops[OVERFLOW].load(Ordering::SeqCst), 1);
        assert!(weaks[OVERFLOW].upgrade().is_none());
        assert_eq!(reinserted_drops.load(Ordering::SeqCst), 0);
        assert_eq!(
            cache.metrics(),
            RootSignatureCacheMetrics {
                hits: hit_indices.len() as u64,
                misses: (TOTAL + 1) as u64,
                evictions: (OVERFLOW + 1) as u64,
                resident_entries: MAX_ROOT_SIGNATURE_ENTRIES,
                resident_key_bytes: surviving_bytes - key_bytes[OVERFLOW] + reinserted_bytes,
            }
        );
        assert!(cache.inflight.lock().unwrap().is_empty());

        drop(cache);
        for (i, d) in drops.iter().enumerate() {
            assert_eq!(d.load(Ordering::SeqCst), 1, "entry {i} leaked on cache drop");
        }
        assert_eq!(reinserted_drops.load(Ordering::SeqCst), 1);
        assert!(reinserted_weak.upgrade().is_none());
    }

    #[test]
    fn root_signature_cache_eviction_under_concurrent_coalescing_keeps_inflight_clean() {
        use std::sync::Barrier;
        use std::sync::atomic::{AtomicUsize, Ordering};
        use std::time::Duration;

        const CAP: usize = 3;
        const WORKERS: usize = 8;
        const STEPS: usize = 18;

        let cache = RootSignatureCache::<TrackedEntry>::with_max_entries(CAP);
        let start = Barrier::new(WORKERS);
        let builds = AtomicUsize::new(0);
        let drops = Arc::new(AtomicUsize::new(0));

        let returned: Vec<Arc<TrackedEntry>> = std::thread::scope(|scope| {
            let handles: Vec<_> = (0..WORKERS)
                .map(|worker| {
                    let cache = &cache;
                    let start = &start;
                    let builds = &builds;
                    let drops = &drops;
                    scope.spawn(move || {
                        start.wait();
                        let mut kept = Vec::with_capacity(STEPS);
                        for step in 0..STEPS {
                            // Mix shared keys (to force coalescing) and per-worker keys (to force
                            // continuous FIFO eviction past `CAP`).
                            let id = if step % 2 == 0 {
                                (step / 2) as u32
                            } else {
                                100 + (worker * STEPS + step) as u32
                            };
                            let key = test_key_with_layout(id, (id as usize % 3) + 1, id as usize % 2);
                            let entry = cache
                                .get_or_insert_with(key, |_| {
                                    builds.fetch_add(1, Ordering::SeqCst);
                                    std::thread::sleep(Duration::from_millis(1));
                                    Ok::<_, std::convert::Infallible>(TrackedEntry {
                                        drops: Arc::clone(drops),
                                    })
                                })
                                .unwrap();
                            kept.push(entry);
                        }
                        kept
                    })
                })
                .collect();
            handles.into_iter().flat_map(|h| h.join().unwrap()).collect()
        });

        let metrics = cache.metrics();
        let total_builds = builds.load(Ordering::SeqCst);
        assert!(cache.inflight.lock().unwrap().is_empty());
        assert_eq!(metrics.resident_entries, CAP);
        assert!(metrics.resident_key_bytes > 0);
        assert!(metrics.evictions > 0);
        assert!(metrics.hits > 0);
        assert_eq!(metrics.misses, total_builds as u64);
        assert_eq!(metrics.hits + metrics.misses, (WORKERS * STEPS) as u64);
        assert_eq!(metrics.evictions + metrics.resident_entries as u64, metrics.misses);

        drop(returned);
        drop(cache);
        assert_eq!(drops.load(Ordering::SeqCst), total_builds);
    }

    #[test]
    #[ignore = "requires a D3D12 hardware adapter and WARP"]
    fn root_signatures_and_device2_are_kept_per_device() {
        use windows::Win32::Graphics::Direct3D::D3D_FEATURE_LEVEL_11_0;
        use windows::Win32::Graphics::Dxgi::{CreateDXGIFactory1, IDXGIAdapter, IDXGIFactory4};
        use windows::core::Interface;
        let device = |adapter: Option<&windows::core::IUnknown>| {
            let mut device: Option<ID3D12Device> = None;
            // SAFETY: a plain device creation.
            unsafe { D3D12CreateDevice(adapter, D3D_FEATURE_LEVEL_11_0, &mut device) }
                .expect("device");
            device.expect("device")
        };
        let hardware = device(None);
        // SAFETY: plain DXGI calls.
        let warp: IDXGIAdapter = unsafe {
            CreateDXGIFactory1::<IDXGIFactory4>()
                .expect("factory")
                .EnumWarpAdapter()
        }
        .expect("WARP");
        let warp = device(Some(&warp.cast().expect("IUnknown")));
        // vkd3d-proton (larp under Wine) hands back the hardware device for
        // the WARP adapter, so there is no second device to compare with.
        let two_devices = hardware.as_raw() != warp.as_raw();
        if !two_devices {
            eprintln!("WARP gave the hardware device itself; the cross-device checks are skipped");
        }

        let key_with = |constants: u32| RootSignatureKey {
            compute: false,
            params: vec![RootParamKey::Constants {
                shader_register: 0,
                register_space: USER_DATA_SPACE,
                num_32bit_values: constants,
                visibility: D3D12_SHADER_VISIBILITY_ALL.0,
            }],
            samplers: Vec::new(),
        };
        let (four, eight) = (key_with(4), key_with(8));
        let invalid = key_with(u32::MAX);
        let hw_cache = RootSignatureCache::default();

        let a = cached_root_signature(&hardware, &hw_cache, four.clone(), &[]).expect("made");
        let b = cached_root_signature(&hardware, &hw_cache, four.clone(), &[]).expect("kept");
        assert_eq!(
            a.root.as_raw(),
            b.root.as_raw(),
            "one root signature per device and key"
        );
        assert_ne!(
            a.root.as_raw(),
            cached_root_signature(&hardware, &hw_cache, eight, &[])
                .expect("made")
                .root
                .as_raw()
        );
        if two_devices {
            let warp_cache = RootSignatureCache::default();
            let w = cached_root_signature(&warp, &warp_cache, four.clone(), &[])
                .expect("made on WARP");
            assert_ne!(
                a.root.as_raw(),
                w.root.as_raw(),
                "another device makes its own"
            );
            assert_eq!(
                w.root.as_raw(),
                cached_root_signature(&warp, &warp_cache, four, &[])
                    .expect("kept")
                    .root
                    .as_raw()
            );
        }
        assert!(cached_root_signature(&hardware, &hw_cache, invalid.clone(), &[]).is_err());
        assert!(
            cached_root_signature(&hardware, &hw_cache, invalid, &[]).is_err(),
            "a failure is not kept"
        );
        let hw_metrics = hw_cache.metrics();
        assert_eq!(hw_metrics.hits, 1);
        assert_eq!(hw_metrics.misses, 4);
        assert_eq!(hw_metrics.evictions, 0);
        assert_eq!(hw_metrics.resident_entries, 2);
        assert!(hw_metrics.resident_key_bytes > 0);

        // Bounded eviction releases the evicted `CachedRootSignature` (and its
        // resident `ID3D12RootSignature` COM reference) while keeping telemetry accurate.
        let bounded = RootSignatureCache::with_max_entries(2);
        let rs_four = cached_root_signature(&hardware, &bounded, key_with(4), &[]).expect("four");
        let weak_four = Arc::downgrade(&rs_four);
        drop(rs_four);
        assert!(weak_four.upgrade().is_some());

        let _rs_eight = cached_root_signature(&hardware, &bounded, key_with(8), &[]).expect("eight");
        assert!(weak_four.upgrade().is_some());

        let _rs_twelve =
            cached_root_signature(&hardware, &bounded, key_with(12), &[]).expect("twelve");
        assert!(
            weak_four.upgrade().is_none(),
            "eviction must release the resident CachedRootSignature and its COM reference"
        );
        let bounded_metrics = bounded.metrics();
        assert_eq!(bounded_metrics.hits, 0);
        assert_eq!(bounded_metrics.misses, 3);
        assert_eq!(bounded_metrics.evictions, 1);
        assert_eq!(bounded_metrics.resident_entries, 2);
        assert!(bounded_metrics.resident_key_bytes > 0);

        let _rebuilt_four =
            cached_root_signature(&hardware, &bounded, key_with(4), &[]).expect("rebuilt four");
        let bounded_after = bounded.metrics();
        assert_eq!(bounded_after.misses, 4);
        assert_eq!(bounded_after.evictions, 2);
        assert_eq!(bounded_after.resident_entries, 2);
        assert!(bounded.inflight.lock().unwrap().is_empty());

        let first = device2(&hardware).expect("ID3D12Device2");
        assert!(std::ptr::eq(first, device2(&hardware).expect("kept")));
        if two_devices {
            assert!(device2(&warp).is_none(), "another device asks afresh");
        }
    }
}

#[cfg(test)]
mod quad_mask_tests {
    use super::*;

    /// A state that takes the quad mask: depth test on, depth format 20
    /// (`DXGI_FORMAT_D32_FLOAT_S8X24_UINT`), triangles, one sample.
    fn eligible() -> GraphicsState {
        let mut g = GraphicsState::default();
        g.depth.DepthEnable = true.into();
        g.depth_format = DXGI_FORMAT(20);
        g.topology = D3D12_PRIMITIVE_TOPOLOGY_TYPE(3);
        g.samples.Count = 1;
        g
    }

    #[test]
    fn takes_quad_mask_accepts_depth_tested_single_sample_triangles() {
        assert!(eligible().takes_quad_mask());
    }

    #[test]
    fn takes_quad_mask_rejects_each_other_case() {
        let mut g = eligible();
        g.depth.DepthEnable = false.into();
        assert!(!g.takes_quad_mask(), "depth test off");

        let mut g = eligible();
        g.depth_format = DXGI_FORMAT(40); // D32_FLOAT
        assert!(!g.takes_quad_mask(), "other depth format");
        g.depth_format = DXGI_FORMAT(0);
        assert!(!g.takes_quad_mask(), "no depth format");

        for topology in [0, 1, 2, 4] {
            let mut g = eligible();
            g.topology = D3D12_PRIMITIVE_TOPOLOGY_TYPE(topology);
            assert!(!g.takes_quad_mask(), "topology type {topology}");
        }

        for count in [2, 4, 8] {
            let mut g = eligible();
            g.samples.Count = count;
            assert!(!g.takes_quad_mask(), "{count} samples");
        }
    }

    #[test]
    fn the_default_state_does_not_take_the_quad_mask() {
        // Topology undefined and no depth format: not prewarmed.
        assert!(!GraphicsState::default().takes_quad_mask());
    }
}
