//! High-throughput `wgpu` route renderer.
//!
//! The renderer owns:
//! * eight instanced mesh pipelines (opaque / alpha-cutout / alpha-blend /
//!   additive × single/double-sided) and four depth-writing rail variants,
//!   sharing one WGSL shader;
//! * two camera-relative line pipelines (depth-tested grid and always-visible
//!   full-route alignment / selection overlay);
//! * an offscreen `Rgba8UnormSrgb` + `Depth32Float` target, suitable both for
//!   `egui` display and headless readback;
//! * a deduplicated texture registry keyed by `(canonical path, colour key)`
//!   with 1x1 white and checkerboard fallbacks;
//! * progressive GPU asset upload and per-frame CPU view-frustum + draw-distance
//!   instance culling.
//!
//! Every frame computes each visible instance's camera-relative matrix in
//! `f64` first, reflects with `S = diag(1,1,-1)` (`M_rh = S * T(-camera) * M_lh * S`),
//! and only then casts to `Mat4` for the instance buffer. No global `f32` world
//! position is ever stored on the GPU.

use std::collections::{HashMap, HashSet};
use std::sync::mpsc;
use std::time::Instant;

use bve_formats::TextureImage;
use eframe::wgpu;
use eframe::wgpu::util::DeviceExt;
use glam::{DMat4, DVec3, DVec4, Mat4, Vec4};

use crate::asset::{AssetKey, AssetLibrary, CpuSubMesh, LoadedAsset, TextureKey, TextureRef};
use crate::camera::CameraPose;
use crate::culling::{is_aabb_visible, CullSettings, Frustum};
use crate::geom::Aabb;
use crate::meshdata::{FaceMode, GpuVertex, PipelineClass, PipelineKey};
use crate::picking::aabb_wireframe;
use crate::procedural::{
    procedural_bounds, procedural_mesh, ProceduralMeshKind, ProceduralVisibility,
    RAIL_RIBBON_LENGTH,
};
use crate::scene::{EntityId, EntityKind, RouteScene, VisibilitySettings};

/// Offscreen color target format used for both `egui` display and readback.
pub const OFFSCREEN_COLOR_FORMAT: wgpu::TextureFormat = wgpu::TextureFormat::Rgba8UnormSrgb;
/// Depth format used for the main scene pass.
pub const DEPTH_FORMAT: wgpu::TextureFormat = wgpu::TextureFormat::Depth32Float;
/// Default draw distance in metres.
pub const DEFAULT_DRAW_DISTANCE_M: f64 = 3000.0;
/// Minimum draw distance exposed by the UI (metres).
pub const MIN_DRAW_DISTANCE_M: f64 = 500.0;
/// Maximum draw distance exposed by the UI (metres).
pub const MAX_DRAW_DISTANCE_M: f64 = 15_000.0;

const FRAME_HISTORY_CAP: usize = 12_000;
const GRID_EXTENT_M: f64 = 200.0;
const GRID_STEP_M: f64 = 10.0;

// ---------------------------------------------------------------------------
// Uniform / vertex data
// ---------------------------------------------------------------------------

#[repr(C)]
#[derive(Clone, Copy, Debug, Default, bytemuck::Pod, bytemuck::Zeroable)]
struct GlobalsUniform {
    view_proj: [[f32; 4]; 4],
    sun_dir: [f32; 4],
    sun_color: [f32; 4],
    ambient: [f32; 4],
    sky_right: [f32; 4],
    sky_up: [f32; 4],
    sky_forward: [f32; 4],
    fog: [f32; 4],
    params: [f32; 4],
    extra: [f32; 4],
}

#[repr(C)]
#[derive(Clone, Copy, Debug, Default, bytemuck::Pod, bytemuck::Zeroable)]
struct MaterialUniform {
    diffuse: [f32; 4],
    emissive: [f32; 4],
    params: [f32; 4],
    extra: [f32; 4],
}

#[repr(C)]
#[derive(Clone, Copy, Debug, Default, bytemuck::Pod, bytemuck::Zeroable)]
struct InstanceRaw {
    model: [[f32; 4]; 4],
    tint: [f32; 4],
    uv_bias: [f32; 4],
    curve: [f32; 2],
}

impl InstanceRaw {
    const SIZE: u64 = std::mem::size_of::<Self>() as u64;

    fn from_world(world: DMat4, camera_lh: DVec3, tint: [f32; 4]) -> Self {
        let relative = camera_relative_rh(world, camera_lh);
        Self {
            model: relative.to_cols_array_2d(),
            tint,
            uv_bias: [0.; 4],
            curve: [0.; 2],
        }
    }

    fn distance_squared(&self) -> f32 {
        let t = self.model[3];
        t[0] * t[0] + t[1] * t[1] + t[2] * t[2]
    }
}

#[repr(C)]
#[derive(Clone, Copy, Debug, Default, bytemuck::Pod, bytemuck::Zeroable)]
struct LineVertex {
    position: [f32; 3],
    color: [f32; 4],
}

const MESH_VERTEX_ATTRIBUTES: [wgpu::VertexAttribute; 3] = wgpu::vertex_attr_array![
    5 => Float32x3,
    6 => Float32x3,
    7 => Float32x2
];
const INSTANCE_ATTRIBUTES: [wgpu::VertexAttribute; 8] = wgpu::vertex_attr_array![
    0 => Float32x4,
    1 => Float32x4,
    2 => Float32x4,
    3 => Float32x4,
    4 => Float32x4,
    8 => Float32x4,
    9 => Float32,
    10 => Float32
];
const LINE_ATTRIBUTES: [wgpu::VertexAttribute; 2] = wgpu::vertex_attr_array![
    0 => Float32x3,
    1 => Float32x4
];

const MESH_VERTEX_LAYOUT: wgpu::VertexBufferLayout<'static> = wgpu::VertexBufferLayout {
    array_stride: std::mem::size_of::<GpuVertex>() as u64,
    step_mode: wgpu::VertexStepMode::Vertex,
    attributes: &MESH_VERTEX_ATTRIBUTES,
};

const INSTANCE_LAYOUT: wgpu::VertexBufferLayout<'static> = wgpu::VertexBufferLayout {
    array_stride: InstanceRaw::SIZE,
    step_mode: wgpu::VertexStepMode::Instance,
    attributes: &INSTANCE_ATTRIBUTES,
};

const LINE_LAYOUT: wgpu::VertexBufferLayout<'static> = wgpu::VertexBufferLayout {
    array_stride: std::mem::size_of::<LineVertex>() as u64,
    step_mode: wgpu::VertexStepMode::Vertex,
    attributes: &LINE_ATTRIBUTES,
};

// ---------------------------------------------------------------------------
// Public configuration / stats
// ---------------------------------------------------------------------------

/// Renderer-side settings for one frame.
#[derive(Clone, Debug, PartialEq)]
pub struct RenderSettings {
    /// Layer/grid/overlay visibility.
    pub visibility: VisibilitySettings,
    /// Draw distance in metres (UI exposes 500..=15,000; default 3,000).
    pub draw_distance_m: f64,
    /// Clear color in linear-ish RGBA (rendered to an sRGB target).
    pub clear_color: [f32; 4],
    /// Gamma-space light multiplier.
    pub exposure: f32,
    /// Ignore directional, ambient and emissive terms.
    pub fullbright: bool,
    /// Draw the selected cylinder or the daylight gradient.
    pub sky: bool,
    /// Use the daylight gradient even when a route sky is available.
    pub gradient_only: bool,
    /// Cyan Track 0 overlay.
    pub alignment: bool,
    /// Mute route scenery behind the separately drawn local asset.
    pub local_edit: bool,
    /// GPU-only preview for edited primary-rail blocks.
    pub smooth_straight: bool,
}

impl Default for RenderSettings {
    fn default() -> Self {
        Self {
            visibility: VisibilitySettings::default(),
            draw_distance_m: DEFAULT_DRAW_DISTANCE_M,
            clear_color: [0.035, 0.055, 0.090, 1.0],
            exposure: 1.,
            fullbright: false,
            sky: true,
            gradient_only: false,
            alignment: true,
            smooth_straight: false,
            local_edit: false,
        }
    }
}

/// Per-frame culling and draw statistics shown in the toolbar/status panel.
#[derive(Clone, Debug, Default)]
pub struct FrameStats {
    /// Width of the rendered target in pixels.
    pub width: u32,
    /// Height of the rendered target in pixels.
    pub height: u32,
    /// All asset placements in the scene (loaded or not).
    pub total_placements: usize,
    /// Asset placements submitted after culling.
    pub visible_placements: usize,
    /// Procedural instances submitted after culling.
    pub visible_procedural: usize,
    /// Procedural rail ribbons submitted (fallback or overlay).
    pub rail_fallbacks: usize,
    /// Total instance records across all draw batches (submesh ranges ×
    /// placements + procedural instances).
    pub visible_instances: usize,
    /// Instanced/line draw calls submitted.
    pub draw_calls: usize,
    /// Triangles submitted to the GPU (index count / 3 × instance count).
    pub triangles_submitted: usize,
    /// Placements skipped because their layer is hidden.
    pub layer_hidden: usize,
    /// Items rejected by the view frustum.
    pub frustum_culled: usize,
    /// Items rejected by the draw distance.
    pub distance_culled: usize,
    /// Items with empty bounds or empty/missing geometry.
    pub empty_culled: usize,
    /// Placements waiting for asset upload or streaming.
    pub pending_upload: usize,
    /// Submitted draws using a missing or not-yet-uploaded texture.
    pub checker_draws: usize,
    /// Number of GPU meshes currently uploaded.
    pub gpu_meshes: usize,
    /// Number of uploaded/dedup textures (including white/checker fallbacks).
    pub gpu_textures: usize,
    /// CPU time spent culling and batching, milliseconds.
    pub cull_ms: f64,
    /// CPU time spent writing uniforms/instance/line buffers, milliseconds.
    pub upload_ms: f64,
    /// CPU time spent recording and submitting the frame, milliseconds.
    pub render_ms: f64,
    /// Total CPU frame time, milliseconds.
    pub total_ms: f64,
}

/// Progressive-upload counters.
#[derive(Clone, Debug, Default)]
pub struct UploadStats {
    /// Assets uploaded in this call.
    pub assets_uploaded: usize,
    /// Textures decoded and uploaded in this call.
    pub textures_uploaded: usize,
    /// Textures that failed to decode/upload in this call.
    pub textures_failed: usize,
    /// Wall-clock time spent, milliseconds.
    pub elapsed_ms: f64,
}

/// Frame input passed to [`RouteRenderer::render`].
pub struct FrameInput<'a> {
    /// Scene being displayed.
    pub scene: &'a RouteScene,
    /// Currently loaded assets (used for bounds and readiness).
    pub library: &'a AssetLibrary,
    /// Camera pose from the camera module.
    pub pose: &'a CameraPose,
    /// Renderer settings.
    pub settings: &'a RenderSettings,
    /// Selected entity, highlighted with a wireframe AABB.
    pub selected_entity: Option<EntityId>,
}

/// Offscreen color+depth target. Recreated only on viewport resize.
pub struct OffscreenTarget {
    color_texture: wgpu::Texture,
    color_view: wgpu::TextureView,
    pub(crate) depth_view: wgpu::TextureView,
    width: u32,
    height: u32,
    generation: u64,
}

impl OffscreenTarget {
    /// Target width in pixels.
    #[must_use]
    pub fn width(&self) -> u32 {
        self.width
    }

    /// Target height in pixels.
    #[must_use]
    pub fn height(&self) -> u32 {
        self.height
    }

    /// Color texture (used for readback / egui registration).
    #[must_use]
    pub fn color_texture(&self) -> &wgpu::Texture {
        &self.color_texture
    }

    /// Linear sampling of an sRGB view is for render passes only.
    #[must_use]
    pub fn color_view(&self) -> &wgpu::TextureView {
        &self.color_view
    }

    /// Monotonic generation increased whenever the target is recreated.
    #[must_use]
    pub fn generation(&self) -> u64 {
        self.generation
    }
}

// ---------------------------------------------------------------------------
// Internal GPU resources
// ---------------------------------------------------------------------------

struct GpuMesh {
    vertex_buffer: wgpu::Buffer,
    index_buffer: wgpu::Buffer,
    ranges: Vec<GpuRange>,
    full_index_count: u32,
    /// Procedural meshes can be drawn with any requested face mode/pipeline
    /// using the full index buffer; asset meshes use their material ranges.
    procedural: bool,
    material_bind_group: wgpu::BindGroup,
    texture: TextureRef,
}

#[derive(Clone, Copy, Debug)]
struct GpuRange {
    start: u32,
    count: u32,
    pipeline: PipelineKey,
}

struct GpuPart {
    bounds: Aabb,
    uv_shift: [f64; 2],
    local: DMat4,
    submeshes: Vec<usize>,
}

struct GpuAsset {
    animated: bool,
    bounds: Aabb,
    parts: Vec<GpuPart>,
}

struct GpuTexture {
    bind_group: wgpu::BindGroup,
}

struct DynamicBuffer {
    buffer: wgpu::Buffer,
    capacity: usize,
    usage: wgpu::BufferUsages,
    label: &'static str,
}

impl DynamicBuffer {
    fn new(
        device: &wgpu::Device,
        label: &'static str,
        initial_bytes: usize,
        usage: wgpu::BufferUsages,
    ) -> Self {
        let capacity = initial_bytes.max(256).next_power_of_two();
        let buffer = device.create_buffer(&wgpu::BufferDescriptor {
            label: Some(label),
            size: capacity as u64,
            usage,
            mapped_at_creation: false,
        });
        Self {
            buffer,
            capacity,
            usage,
            label,
        }
    }

    fn write(&mut self, device: &wgpu::Device, queue: &wgpu::Queue, bytes: &[u8]) {
        if bytes.is_empty() {
            return;
        }
        if bytes.len() > self.capacity {
            let capacity = bytes.len().next_power_of_two();
            self.buffer = device.create_buffer(&wgpu::BufferDescriptor {
                label: Some(self.label),
                size: capacity as u64,
                usage: self.usage,
                mapped_at_creation: false,
            });
            self.capacity = capacity;
        }
        queue.write_buffer(&self.buffer, 0, bytes);
    }

    fn slice_all(&self) -> wgpu::BufferSlice<'_> {
        self.buffer.slice(..)
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
enum DrawLayer {
    Ground,
    Filler,
    Structure,
    Rail(u32),
    Object,
    Procedural,
    Alpha,
    Additive,
}

impl DrawLayer {
    fn blended(self, pipeline: PipelineKey) -> Self {
        match pipeline.class {
            PipelineClass::Opaque | PipelineClass::Cutout => self,
            PipelineClass::AlphaBlend => Self::Alpha,
            PipelineClass::Additive => Self::Additive,
        }
    }
}

// GPU mesh indices are dense, unlike rail IDs. Reuse allocations for visible
// batches without scanning a whole route's meshes or sorting every instance.
// One mesh usually needs just one batch. Rail layers, mixed winding and
// translucent ghost copies can give the same mesh several distinct batches.
struct Batch {
    layer: DrawLayer,
    pipeline: PipelineKey,
    instances: Vec<InstanceRaw>,
}

// Keep comparisons in contiguous memory instead of chasing mesh and
// instance pointers on every comparison in a large route.
struct ActiveBatch {
    mesh: usize,
    index: usize,
    layer: DrawLayer,
    pipeline: PipelineKey,
    farthest: f32,
}

#[derive(Default)]
struct Batches {
    by_mesh: Vec<Vec<Batch>>,
    active: Vec<ActiveBatch>,
}

impl Batches {
    fn begin(&mut self, mesh_count: usize) {
        for active in self.active.drain(..) {
            self.by_mesh[active.mesh][active.index].instances.clear();
        }
        self.by_mesh.resize_with(mesh_count, Vec::new);
    }
    fn push(
        &mut self,
        layer: DrawLayer,
        mesh: usize,
        pipeline: PipelineKey,
        instance: InstanceRaw,
    ) {
        let slots = &mut self.by_mesh[mesh];
        let index = slots
            .iter()
            .position(|b| b.layer == layer && b.pipeline == pipeline)
            // A changed sparse rail ID may never return. The instances of
            // every unclaimed slot were cleared in begin(), so its capacity
            // can serve a different key without disrupting this frame.
            .or_else(|| slots.iter().position(|b| b.instances.is_empty()))
            .unwrap_or_else(|| {
                slots.push(Batch {
                    layer,
                    pipeline,
                    instances: Vec::new(),
                });
                slots.len() - 1
            });
        let batch = &mut slots[index];
        if batch.instances.is_empty() {
            batch.layer = layer;
            batch.pipeline = pipeline;
            self.active.push(ActiveBatch {
                mesh,
                index,
                layer,
                pipeline,
                farthest: 0.,
            });
        }
        batch.instances.push(instance);
    }
    fn ordered(&mut self) -> impl Iterator<Item = (DrawLayer, usize, PipelineKey, &[InstanceRaw])> {
        for active in &mut self.active {
            if active.layer == DrawLayer::Alpha {
                let batch = &mut self.by_mesh[active.mesh][active.index];
                batch.instances.sort_by(|left, right| {
                    right.distance_squared().total_cmp(&left.distance_squared())
                });
                active.farthest = batch.instances[0].distance_squared();
            }
        }
        // Preserve the original layer and mesh order for coplanar surfaces.
        // Only alpha groups have a distance key. Their ties use the same order.
        self.active.sort_unstable_by(|left, right| {
            left.layer
                .cmp(&right.layer)
                .then_with(|| right.farthest.total_cmp(&left.farthest))
                .then_with(|| left.mesh.cmp(&right.mesh))
                .then_with(|| left.pipeline.cmp(&right.pipeline))
        });
        let slots = &self.by_mesh;
        self.active.iter().map(move |b| {
            (
                b.layer,
                b.mesh,
                b.pipeline,
                slots[b.mesh][b.index].instances.as_slice(),
            )
        })
    }
}

#[derive(Default)]
struct FrameScratch {
    batches: Batches,
    flat: Vec<InstanceRaw>,
    draws: Vec<DrawRecord>,
    depth: Vec<LineVertex>,
    always: Vec<LineVertex>,
}

#[derive(PartialEq)]
struct DrawRecord {
    rail: bool,
    mesh_id: usize,
    pipeline: PipelineKey,
    index_start: u32,
    index_count: u32,
    instance_start: u32,
    instance_count: u32,
}

// ---------------------------------------------------------------------------
// Renderer
// ---------------------------------------------------------------------------

#[derive(Clone, PartialEq)]
pub(crate) struct Extra {
    pub key: Option<AssetKey>,
    pub world: DMat4,
    pub uv: [f64; 2],
    pub tint: [f32; 4],
}
// The offscreen color target survives egui repaints. Scene edits and uploads
// invalidate it explicitly, while transient overlays are compared by value.
struct PausedView {
    pose: CameraPose,
    settings: RenderSettings,
    selection: Option<EntityId>,
    generation: u64,
    extras: Vec<Extra>,
    hidden: HashSet<usize>,
    overlays: Vec<([DVec3; 2], [f32; 4])>,
}

/// GPU route renderer and per-frame preview geometry.
pub struct RouteRenderer {
    pub(crate) original_curves: crate::bend::OriginalCurves,
    pub(crate) extras: Vec<Extra>,
    pub(crate) hidden: std::collections::HashSet<usize>,
    device: wgpu::Device,
    queue: wgpu::Queue,
    shader: wgpu::ShaderModule,
    globals_layout: wgpu::BindGroupLayout,
    material_layout: wgpu::BindGroupLayout,
    texture_layout: wgpu::BindGroupLayout,
    mesh_pipelines: HashMap<(PipelineKey, bool), wgpu::RenderPipeline>,
    sky_pipeline: wgpu::RenderPipeline,
    line_depth_pipeline: wgpu::RenderPipeline,
    line_always_pipeline: wgpu::RenderPipeline,
    globals_buffer: wgpu::Buffer,
    globals_bind_group: wgpu::BindGroup,
    sampler: wgpu::Sampler,
    white_bind_group: wgpu::BindGroup,
    checker_bind_group: wgpu::BindGroup,
    textures: HashMap<TextureKey, GpuTexture>,
    failed_textures: HashMap<TextureKey, String>,
    gpu_meshes: Vec<GpuMesh>,
    paused: Option<PausedView>,
    previous_draws: Vec<DrawRecord>,
    scratch: FrameScratch,
    bundle: Option<(wgpu::RenderBundle, usize)>,
    shared_parts: HashMap<(std::path::PathBuf, usize), Vec<usize>>,
    gpu_assets: HashMap<AssetKey, GpuAsset>,
    procedural_mesh_ids: HashMap<ProceduralMeshKind, usize>,
    pending_assets: Vec<AssetKey>,
    uploaded_assets: HashSet<AssetKey>,
    uploaded_texture_keys: HashSet<TextureKey>,
    target: Option<OffscreenTarget>,
    pub(crate) jitter: [f32; 2],
    target_generation: u64,
    instance_buffer: DynamicBuffer,
    line_always_buffer: DynamicBuffer,
    line_depth_buffer: DynamicBuffer,
    last_stats: FrameStats,
}

impl RouteRenderer {
    /// Creates pipelines, layouts, default textures and procedural meshes.
    #[must_use]
    pub fn new(device: &wgpu::Device, queue: &wgpu::Queue) -> Self {
        let shader = device.create_shader_module(wgpu::ShaderModuleDescriptor {
            label: Some("bve-editor-shaders"),
            source: wgpu::ShaderSource::Wgsl(include_str!("shaders.wgsl").into()),
        });

        let globals_layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("bve-globals-layout"),
            entries: &[wgpu::BindGroupLayoutEntry {
                binding: 0,
                visibility: wgpu::ShaderStages::VERTEX_FRAGMENT,
                ty: wgpu::BindingType::Buffer {
                    ty: wgpu::BufferBindingType::Uniform,
                    has_dynamic_offset: false,
                    min_binding_size: None,
                },
                count: None,
            }],
        });
        let material_layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("bve-material-layout"),
            entries: &[wgpu::BindGroupLayoutEntry {
                binding: 0,
                visibility: wgpu::ShaderStages::FRAGMENT,
                ty: wgpu::BindingType::Buffer {
                    ty: wgpu::BufferBindingType::Uniform,
                    has_dynamic_offset: false,
                    min_binding_size: None,
                },
                count: None,
            }],
        });
        let texture_layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("bve-texture-layout"),
            entries: &[
                wgpu::BindGroupLayoutEntry {
                    binding: 0,
                    visibility: wgpu::ShaderStages::FRAGMENT,
                    ty: wgpu::BindingType::Texture {
                        sample_type: wgpu::TextureSampleType::Float { filterable: true },
                        view_dimension: wgpu::TextureViewDimension::D2,
                        multisampled: false,
                    },
                    count: None,
                },
                wgpu::BindGroupLayoutEntry {
                    binding: 1,
                    visibility: wgpu::ShaderStages::FRAGMENT,
                    ty: wgpu::BindingType::Sampler(wgpu::SamplerBindingType::Filtering),
                    count: None,
                },
            ],
        });

        let mesh_pipeline_layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
            label: Some("bve-mesh-pipeline-layout"),
            bind_group_layouts: &[
                Some(&globals_layout),
                Some(&material_layout),
                Some(&texture_layout),
            ],
            immediate_size: 0,
        });
        let line_pipeline_layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
            label: Some("bve-line-pipeline-layout"),
            bind_group_layouts: &[Some(&globals_layout)],
            immediate_size: 0,
        });

        let mut mesh_pipelines = HashMap::new();
        for class in [
            PipelineClass::Opaque,
            PipelineClass::Cutout,
            PipelineClass::AlphaBlend,
            PipelineClass::Additive,
        ] {
            for face in [FaceMode::Single, FaceMode::Double] {
                let key = PipelineKey::new(class, face);
                for rail in [false, true] {
                    if rail && key.is_translucent() {
                        continue;
                    }
                    let pipeline =
                        create_mesh_pipeline(device, &shader, &mesh_pipeline_layout, key, rail);
                    mesh_pipelines.insert((key, rail), pipeline);
                }
            }
        }
        let sky_layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
            label: Some("bve-sky-layout"),
            bind_group_layouts: &[Some(&globals_layout), None, Some(&texture_layout)],
            immediate_size: 0,
        });
        let sky_pipeline = create_sky_pipeline(device, &shader, &sky_layout);
        let line_depth_pipeline = create_line_pipeline(
            device,
            &shader,
            &line_pipeline_layout,
            "bve-line-depth",
            wgpu::CompareFunction::GreaterEqual,
        );
        let line_always_pipeline = create_line_pipeline(
            device,
            &shader,
            &line_pipeline_layout,
            "bve-line-always",
            wgpu::CompareFunction::Always,
        );

        let globals_buffer = device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("bve-globals"),
            size: std::mem::size_of::<GlobalsUniform>() as u64,
            usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });
        let globals_bind_group = device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("bve-globals-bind-group"),
            layout: &globals_layout,
            entries: &[wgpu::BindGroupEntry {
                binding: 0,
                resource: globals_buffer.as_entire_binding(),
            }],
        });
        let sampler = device.create_sampler(&wgpu::SamplerDescriptor {
            label: Some("bve-texture-sampler"),
            address_mode_u: wgpu::AddressMode::Repeat,
            address_mode_v: wgpu::AddressMode::Repeat,
            address_mode_w: wgpu::AddressMode::Repeat,
            mag_filter: wgpu::FilterMode::Linear,
            min_filter: wgpu::FilterMode::Linear,
            mipmap_filter: wgpu::MipmapFilterMode::Nearest,
            lod_min_clamp: 0.0,
            lod_max_clamp: 32.0,
            compare: None,
            ..wgpu::SamplerDescriptor::default()
        });

        let white_rgba = vec![255_u8; 4];
        let white_bind_group = create_texture_bind_group(
            device,
            queue,
            &texture_layout,
            &sampler,
            "bve-white",
            1,
            1,
            &white_rgba,
        );
        let checker_rgba = build_checkerboard(32, 32, 4);
        let checker_bind_group = create_texture_bind_group(
            device,
            queue,
            &texture_layout,
            &sampler,
            "bve-checker",
            32,
            32,
            &checker_rgba,
        );

        let instance_buffer = DynamicBuffer::new(
            device,
            "bve-instances",
            1024 * std::mem::size_of::<InstanceRaw>(),
            wgpu::BufferUsages::VERTEX | wgpu::BufferUsages::COPY_DST,
        );
        let line_always_buffer = DynamicBuffer::new(
            device,
            "bve-line-always-vertices",
            4096,
            wgpu::BufferUsages::VERTEX | wgpu::BufferUsages::COPY_DST,
        );
        let line_depth_buffer = DynamicBuffer::new(
            device,
            "bve-line-depth-vertices",
            4096,
            wgpu::BufferUsages::VERTEX | wgpu::BufferUsages::COPY_DST,
        );

        let mut renderer = Self {
            device: device.clone(),
            queue: queue.clone(),
            shader,
            globals_layout,
            material_layout,
            texture_layout,
            mesh_pipelines,
            sky_pipeline,
            line_depth_pipeline,
            line_always_pipeline,
            globals_buffer,
            globals_bind_group,
            sampler,
            white_bind_group,
            checker_bind_group,
            textures: HashMap::new(),
            failed_textures: HashMap::new(),
            gpu_meshes: Vec::new(),
            gpu_assets: HashMap::new(),
            paused: None,
            previous_draws: Vec::new(),
            scratch: FrameScratch::default(),
            bundle: None,
            shared_parts: HashMap::new(),
            original_curves: Default::default(),
            extras: vec![],
            hidden: Default::default(),
            procedural_mesh_ids: HashMap::new(),
            pending_assets: Vec::new(),
            uploaded_assets: HashSet::new(),
            uploaded_texture_keys: HashSet::new(),
            target: None,
            jitter: [0.; 2],
            target_generation: 0,
            instance_buffer,
            line_always_buffer,
            line_depth_buffer,
            last_stats: FrameStats::default(),
        };
        renderer.create_procedural_meshes();
        renderer
    }

    fn create_procedural_meshes(&mut self) {
        for kind in [ProceduralMeshKind::UnitBox, ProceduralMeshKind::RailRibbon] {
            let data = procedural_mesh(kind);
            let material = MaterialUniform {
                diffuse: [1.0, 1.0, 1.0, 1.0],
                emissive: [0.0, 0.0, 0.0, 0.0],
                params: [0.0, 0.0, 0.0, 0.0],
                extra: [0.0, 0.0, 0.0, 0.0],
            };
            let material_bind_group =
                create_material_bind_group(&self.device, &self.material_layout, &material);
            let vertex_buffer = self
                .device
                .create_buffer_init(&wgpu::util::BufferInitDescriptor {
                    label: Some("bve-procedural-vertices"),
                    contents: bytemuck::cast_slice(&data.gpu_vertices),
                    usage: wgpu::BufferUsages::VERTEX,
                });
            let index_buffer = self
                .device
                .create_buffer_init(&wgpu::util::BufferInitDescriptor {
                    label: Some("bve-procedural-indices"),
                    contents: bytemuck::cast_slice(&data.gpu_indices),
                    usage: wgpu::BufferUsages::INDEX,
                });
            let id = self.gpu_meshes.len();
            self.gpu_meshes.push(GpuMesh {
                vertex_buffer,
                index_buffer,
                ranges: Vec::new(),
                full_index_count: data.gpu_indices.len() as u32,
                procedural: true,
                material_bind_group,
                texture: TextureRef::White,
            });
            self.procedural_mesh_ids.insert(kind, id);
        }
    }

    /// Number of procedural meshes reserved at the start of the mesh table.
    fn procedural_mesh_count(&self) -> usize {
        self.procedural_mesh_ids.len()
    }

    pub(crate) fn upload_edit(&mut self, asset: &LoadedAsset, previous: Option<&LoadedAsset>) {
        if previous.is_some_and(|old| self.update_edit_vertices(old, asset)) {
            return;
        }
        self.retire(std::slice::from_ref(&asset.key));
        self.upload_asset(asset, true);
        self.uploaded_assets.insert(asset.key.clone());
    }

    // Local previews have one part with private geometry. Check the entire
    // layout before writing any buffers so a fallback leaves no partial edits.
    fn update_edit_vertices(&mut self, previous: &LoadedAsset, asset: &LoadedAsset) -> bool {
        if previous.key != asset.key
            || asset.key.unmodified_geometry()
            || !asset.textures.is_empty()
        {
            return false;
        }
        let Some(gpu) = self.gpu_assets.get_mut(&asset.key) else {
            return false;
        };
        let ([old], [new], [part]) = (
            previous.parts.as_slice(),
            asset.parts.as_slice(),
            gpu.parts.as_mut_slice(),
        ) else {
            return false;
        };
        if old.submeshes.len() != new.submeshes.len() || part.submeshes.len() != new.submeshes.len()
        {
            return false;
        }
        let batches = old
            .submeshes
            .iter()
            .zip(&new.submeshes)
            .zip(&part.submeshes);
        for ((a, b), &id) in batches.clone() {
            let buffer = &self.gpu_meshes[id].vertex_buffer;
            if !buffer.usage().contains(wgpu::BufferUsages::COPY_DST)
                || buffer.size() != std::mem::size_of_val(b.gpu_vertices.as_slice()) as u64
                || a.gpu_vertices.len() != b.gpu_vertices.len()
                || a.single_index_count != b.single_index_count
                || a.double_index_count != b.double_index_count
                || a.material.class != b.material.class
                || a.material.diffuse != b.material.diffuse
                || a.material.emissive != b.material.emissive
                || a.texture != b.texture
                || a.gpu_indices != b.gpu_indices
            {
                return false;
            }
        }
        for ((a, b), &id) in batches {
            let bytes: &[u8] = bytemuck::cast_slice(&b.gpu_vertices);
            if bytes != bytemuck::cast_slice::<_, u8>(&a.gpu_vertices) {
                self.queue
                    .write_buffer(&self.gpu_meshes[id].vertex_buffer, 0, bytes);
            }
        }
        part.local = new.local;
        part.uv_shift = new.uv_shift;
        part.bounds = new.bounds;
        gpu.bounds = asset.local_bounds();
        self.invalidate_view();
        true
    }

    /// Retire transient span variants when a rail drag changes the gap.
    /// Material textures stay shared. Procedural meshes occupy a fixed prefix.
    pub(crate) fn retire(&mut self, keys: &[AssetKey]) {
        self.invalidate_view();
        self.bundle = None;
        let mut removed = Vec::new();
        self.pending_assets.retain(|key| !keys.contains(key));
        for key in keys {
            self.uploaded_assets.remove(key);
            if let Some(asset) = self.gpu_assets.remove(key) {
                removed.extend(asset.parts.into_iter().flat_map(|p| p.submeshes));
            }
        }
        if removed.is_empty() {
            return;
        }
        self.scratch.batches = Batches::default();
        let mut remap = vec![0; self.gpu_meshes.len()];
        for i in removed {
            remap[i] = usize::MAX;
        }
        // The same source may still be referenced by other assemblies.
        for asset in self.gpu_assets.values() {
            for &i in asset.parts.iter().flat_map(|part| &part.submeshes) {
                remap[i] = 0;
            }
        }
        let mut dest = 0;
        let mut slots = remap.iter_mut();
        self.gpu_meshes.retain(|_| {
            let Some(slot) = slots.next() else {
                return true;
            };
            if *slot == usize::MAX {
                return false;
            }
            *slot = dest;
            dest += 1;
            true
        });
        self.shared_parts.retain(|_, ids| {
            for i in ids {
                *i = remap[*i];
                if *i == usize::MAX {
                    return false;
                }
            }
            true
        });
        for asset in self.gpu_assets.values_mut() {
            for i in asset.parts.iter_mut().flat_map(|p| &mut p.submeshes) {
                *i = remap[*i];
            }
        }
    }

    /// Clears streamed assets/textures when a new route is opened. Pipelines,
    /// defaults and procedural meshes are retained.
    pub fn reset_assets(&mut self) {
        let keep = self.procedural_mesh_count();
        self.gpu_meshes.truncate(keep);
        self.invalidate_view();
        self.bundle = None;
        self.shared_parts.clear();
        self.previous_draws.clear();
        self.scratch = FrameScratch::default();
        self.gpu_assets.clear();
        self.uploaded_assets.clear();
        self.pending_assets.clear();
        self.uploaded_texture_keys.clear();
        self.textures.clear();
        self.failed_textures.clear();
        self.instance_buffer = DynamicBuffer::new(
            &self.device,
            "bve-instances",
            1024 * std::mem::size_of::<InstanceRaw>(),
            wgpu::BufferUsages::VERTEX | wgpu::BufferUsages::COPY_DST,
        );
    }

    /// Ensures the offscreen target exists with the requested size. Returns
    /// `true` when a new target (and therefore a new egui texture) was created.
    pub fn ensure_target(&mut self, width: u32, height: u32) -> bool {
        let width = width.max(1);
        let height = height.max(1);
        if let Some(target) = &self.target {
            if target.width == width && target.height == height {
                return false;
            }
        }
        self.target_generation = self.target_generation.saturating_add(1);
        let color_texture = self.device.create_texture(&wgpu::TextureDescriptor {
            label: Some("bve-offscreen-color"),
            size: wgpu::Extent3d {
                width,
                height,
                depth_or_array_layers: 1,
            },
            mip_level_count: 1,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format: OFFSCREEN_COLOR_FORMAT,
            usage: wgpu::TextureUsages::RENDER_ATTACHMENT
                | wgpu::TextureUsages::COPY_SRC
                | wgpu::TextureUsages::TEXTURE_BINDING,
            view_formats: &[wgpu::TextureFormat::Rgba8Unorm],
        });
        let color_view = color_texture.create_view(&wgpu::TextureViewDescriptor::default());
        let depth_texture = self.device.create_texture(&wgpu::TextureDescriptor {
            label: Some("bve-offscreen-depth"),
            size: wgpu::Extent3d {
                width,
                height,
                depth_or_array_layers: 1,
            },
            mip_level_count: 1,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format: DEPTH_FORMAT,
            usage: wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::TEXTURE_BINDING,
            view_formats: &[],
        });
        let depth_view = depth_texture.create_view(&wgpu::TextureViewDescriptor::default());
        self.target = Some(OffscreenTarget {
            color_texture,
            color_view,
            depth_view,
            width,
            height,
            generation: self.target_generation,
        });
        true
    }

    /// Current offscreen target, if [`Self::ensure_target`] has been called.
    #[must_use]
    pub fn target(&self) -> Option<&OffscreenTarget> {
        self.target.as_ref()
    }

    /// Current target generation (increments on each resize).
    #[must_use]
    pub fn target_generation(&self) -> u64 {
        self.target_generation
    }

    /// Uploads pending streamed assets within `budget_ms` (at least one asset
    /// per call when work exists). Call once per UI frame.
    pub fn upload_pending(&mut self, library: &AssetLibrary, budget_ms: f64) -> UploadStats {
        let started = Instant::now();
        let mut stats = UploadStats::default();
        // Keep the upload backlog between frames. Rebuilding and sorting it
        // every frame can consume the entire upload budget before any GPU work.
        if self.pending_assets.is_empty() || !budget_ms.is_finite() {
            if self.uploaded_assets.len() == library.loaded_count() {
                return stats;
            }
            self.pending_assets = library
                .assets
                .keys()
                .filter(|key| !self.uploaded_assets.contains(*key))
                .cloned()
                .collect();
            self.pending_assets.sort_unstable_by(|a, b| b.cmp(a));
        }
        while stats.assets_uploaded == 0 || started.elapsed().as_secs_f64() * 1000.0 < budget_ms {
            let Some(key) = self.pending_assets.pop() else {
                break;
            };
            let Some(asset) = library.get(&key) else {
                continue;
            };
            let (textures_uploaded, textures_failed) = self.upload_asset(asset, false);
            stats.textures_uploaded += textures_uploaded;
            stats.textures_failed += textures_failed;
            self.uploaded_assets.insert(key);
            stats.assets_uploaded += 1;
        }
        stats.elapsed_ms = started.elapsed().as_secs_f64() * 1000.0;
        stats
    }

    /// Uploads every currently loaded asset (used by headless checks/tests).
    pub fn upload_all(&mut self, library: &AssetLibrary) -> UploadStats {
        self.upload_pending(library, f64::INFINITY)
    }

    fn upload_asset(&mut self, asset: &LoadedAsset, editable: bool) -> (usize, usize) {
        let mut uploaded_textures = 0_usize;
        let mut failed_textures = 0_usize;
        for decoded in &asset.textures {
            if self.uploaded_texture_keys.contains(&decoded.key)
                || self.failed_textures.contains_key(&decoded.key)
            {
                continue;
            }
            match &decoded.image {
                Ok(image) => {
                    if self.upload_texture(&decoded.key, image) {
                        uploaded_textures += 1;
                    } else {
                        self.failed_textures.insert(
                            decoded.key.clone(),
                            "invalid texture dimensions/data".to_owned(),
                        );
                        failed_textures += 1;
                    }
                }
                Err(error) => {
                    self.failed_textures
                        .insert(decoded.key.clone(), error.clone());
                    failed_textures += 1;
                }
            }
        }

        self.invalidate_view();
        self.bundle = None;
        let mut parts = Vec::with_capacity(asset.parts.len());
        for part in &asset.parts {
            // Only immutable sources share buffers. Rail ordering can split
            // one material into more batches than an ordinary object.
            let source = asset.key.unmodified_geometry().then(|| {
                (
                    crate::asset::normalize_fs_path(&part.source_path),
                    part.submeshes.len(),
                )
            });
            let submeshes =
                if let Some(ids) = source.as_ref().and_then(|k| self.shared_parts.get(k)) {
                    ids.clone()
                } else {
                    let mut submeshes = Vec::new();
                    for submesh in &part.submeshes {
                        if !submesh.is_drawable() {
                            continue;
                        }
                        if let Some(mesh_id) = self.upload_submesh(submesh, editable) {
                            submeshes.push(mesh_id);
                        }
                    }
                    if let Some(source) = source {
                        self.shared_parts.insert(source, submeshes.clone());
                    }
                    submeshes
                };
            parts.push(GpuPart {
                bounds: part.bounds,
                uv_shift: part.uv_shift,
                local: part.local,
                submeshes,
            });
        }
        if parts.iter().any(|part| !part.submeshes.is_empty()) {
            self.gpu_assets.insert(
                asset.key.clone(),
                GpuAsset {
                    parts,
                    animated: asset.stats.animated,
                    bounds: asset.local_bounds(),
                },
            );
        }
        (uploaded_textures, failed_textures)
    }

    fn upload_submesh(&mut self, submesh: &CpuSubMesh, editable: bool) -> Option<usize> {
        if submesh.gpu_vertices.is_empty() || submesh.gpu_indices.is_empty() {
            return None;
        }
        let vertex_buffer = self
            .device
            .create_buffer_init(&wgpu::util::BufferInitDescriptor {
                label: Some("bve-mesh-vertices"),
                contents: bytemuck::cast_slice(&submesh.gpu_vertices),
                usage: if editable {
                    wgpu::BufferUsages::VERTEX | wgpu::BufferUsages::COPY_DST
                } else {
                    wgpu::BufferUsages::VERTEX
                },
            });
        let index_buffer = self
            .device
            .create_buffer_init(&wgpu::util::BufferInitDescriptor {
                label: Some("bve-mesh-indices"),
                contents: bytemuck::cast_slice(&submesh.gpu_indices),
                usage: wgpu::BufferUsages::INDEX,
            });
        let (threshold, additive) = match submesh.material.class {
            PipelineClass::Opaque => (0.0_f32, 0.0_f32),
            PipelineClass::Cutout => (0.5_f32, 0.0_f32),
            PipelineClass::AlphaBlend => (0.0_f32, 0.0_f32),
            PipelineClass::Additive => (0.01_f32, 1.0_f32),
        };
        let material = MaterialUniform {
            diffuse: submesh.material.diffuse,
            emissive: [
                submesh.material.emissive[0],
                submesh.material.emissive[1],
                submesh.material.emissive[2],
                0.0,
            ],
            params: [threshold, additive, 0.0, 0.0],
            extra: [0.0; 4],
        };
        let material_bind_group =
            create_material_bind_group(&self.device, &self.material_layout, &material);
        let mut ranges = Vec::new();
        if submesh.single_index_count > 0 {
            ranges.push(GpuRange {
                start: 0,
                count: submesh.single_index_count,
                pipeline: PipelineKey::new(submesh.material.class, FaceMode::Single),
            });
        }
        if submesh.double_index_count > 0 {
            ranges.push(GpuRange {
                start: submesh.single_index_count,
                count: submesh.double_index_count,
                pipeline: PipelineKey::new(submesh.material.class, FaceMode::Double),
            });
        }
        if ranges.is_empty() {
            return None;
        }
        let id = self.gpu_meshes.len();
        self.gpu_meshes.push(GpuMesh {
            vertex_buffer,
            index_buffer,
            ranges,
            full_index_count: submesh.gpu_indices.len() as u32,
            procedural: false,
            material_bind_group,
            texture: submesh.texture.clone(),
        });
        Some(id)
    }

    fn upload_texture(&mut self, key: &TextureKey, image: &TextureImage) -> bool {
        let limit = self.device.limits().max_texture_dimension_2d;
        let expected = (image.width as usize)
            .saturating_mul(image.height as usize)
            .saturating_mul(4);
        if image.width == 0
            || image.height == 0
            || image.width > limit
            || image.height > limit
            || image.rgba.len() != expected
        {
            return false;
        }
        let bind_group = create_texture_bind_group(
            &self.device,
            &self.queue,
            &self.texture_layout,
            &self.sampler,
            &format!("bve-texture-{}", key.path),
            image.width,
            image.height,
            &image.rgba,
        );
        self.textures.insert(key.clone(), GpuTexture { bind_group });
        self.uploaded_texture_keys.insert(key.clone());
        true
    }

    fn texture_bind_group(&self, texture: &TextureRef) -> &wgpu::BindGroup {
        match texture {
            TextureRef::White => &self.white_bind_group,
            TextureRef::Missing => &self.checker_bind_group,
            TextureRef::Key(key) => self
                .textures
                .get(key)
                .map(|entry| &entry.bind_group)
                .unwrap_or(&self.checker_bind_group),
        }
    }

    pub(crate) fn invalidate_view(&mut self) {
        self.paused = None;
    }

    pub(crate) fn paused_frame(&mut self, input: &FrameInput<'_>) -> Option<FrameStats> {
        if self.paused.as_ref().is_some_and(|v| {
            v.pose == *input.pose
                && v.settings == *input.settings
                && v.selection == input.selected_entity
                && v.generation == self.target_generation
                && v.extras == self.extras
                && v.hidden == self.hidden
                && v.overlays == input.scene.overlays
        }) {
            return None;
        }
        let stats = self.render(input);
        self.paused = Some(PausedView {
            pose: *input.pose,
            settings: input.settings.clone(),
            selection: input.selected_entity,
            generation: self.target_generation,
            extras: self.extras.clone(),
            hidden: self.hidden.clone(),
            overlays: input.scene.overlays.clone(),
        });
        Some(stats)
    }

    /// Renders one frame into the current offscreen target.
    #[must_use]
    pub fn render(&mut self, input: &FrameInput<'_>) -> FrameStats {
        self.invalidate_view();
        let Some(target) = self.target.as_ref() else {
            return FrameStats::default();
        };
        let width = target.width;
        let height = target.height;
        let color_view = target.color_view.clone();
        let depth_view = target.depth_view.clone();
        self.render_views(&color_view, &depth_view, width, height, input)
    }

    fn record_meshes<'a>(
        &'a self,
        pass: &mut impl wgpu::util::RenderEncoder<'a>,
        draws: &[DrawRecord],
    ) -> usize {
        let mut checker_draws = 0;
        let mut last_pipeline = None;
        let mut last_mesh = None;
        let mut last_texture: Option<&wgpu::BindGroup> = None;
        pass.set_bind_group(0, Some(&self.globals_bind_group), &[]);
        pass.set_vertex_buffer(1, self.instance_buffer.slice_all());
        for record in draws {
            let Some(mesh) = self.gpu_meshes.get(record.mesh_id) else {
                continue;
            };
            let Some(index_end) = record.index_start.checked_add(record.index_count) else {
                continue;
            };
            let Some(instance_end) = record.instance_start.checked_add(record.instance_count)
            else {
                continue;
            };
            if last_pipeline != Some((record.pipeline, record.rail)) {
                let Some(pipeline) = self.mesh_pipelines.get(&(record.pipeline, record.rail))
                else {
                    continue;
                };
                pass.set_pipeline(pipeline);
                last_pipeline = Some((record.pipeline, record.rail));
            }
            // All mesh pipelines share one layout. Adjacent single- and
            // double-sided ranges share vertex, index and material bindings.
            let texture = self.texture_bind_group(&mesh.texture);
            checker_draws += usize::from(std::ptr::eq(texture, &self.checker_bind_group));
            if last_mesh != Some(record.mesh_id) {
                pass.set_bind_group(1, Some(&mesh.material_bind_group), &[]);
                pass.set_vertex_buffer(0, mesh.vertex_buffer.slice(..));
                pass.set_index_buffer(mesh.index_buffer.slice(..), wgpu::IndexFormat::Uint32);
                last_mesh = Some(record.mesh_id);
            }
            if last_texture.is_none_or(|t| !std::ptr::eq(t, texture)) {
                pass.set_bind_group(2, Some(texture), &[]);
                last_texture = Some(texture);
            }
            pass.draw_indexed(
                record.index_start..index_end,
                0,
                record.instance_start..instance_end,
            );
        }
        checker_draws
    }

    fn render_views(
        &mut self,
        color_view: &wgpu::TextureView,
        depth_view: &wgpu::TextureView,
        width: u32,
        height: u32,
        input: &FrameInput<'_>,
    ) -> FrameStats {
        let started = Instant::now();
        let mut stats = FrameStats {
            width,
            height,
            total_placements: input.scene.placements.len(),
            ..FrameStats::default()
        };
        let aspect = f64::from(width) / f64::from(height.max(1));
        let frustum = Frustum::from_camera(input.pose, aspect);
        let draw_distance = if input.settings.draw_distance_m.is_finite() {
            input.settings.draw_distance_m.clamp(1.0, 1_000_000.0)
        } else {
            DEFAULT_DRAW_DISTANCE_M
        };
        let cull_settings = CullSettings {
            draw_distance_m: draw_distance,
            frustum_cull: true,
        };
        let cull_started = Instant::now();
        // Preserve layer and rail order even with asynchronous mesh uploads.
        // Within a rail asset, GPU mesh IDs follow builder order.
        let FrameScratch {
            mut batches,
            mut flat,
            mut draws,
            mut depth,
            mut always,
        } = std::mem::take(&mut self.scratch);
        batches.begin(self.gpu_meshes.len());
        flat.clear();
        draws.clear();
        always.clear();
        depth.clear();

        // --- Asset placements -------------------------------------------------
        for placement in &input.scene.placements {
            if self.hidden.contains(&placement.entity) {
                continue;
            }
            let Some(entity) = input.scene.entities.get(placement.entity) else {
                continue;
            };
            if !input.settings.visibility.layers.is_visible(entity.layer) {
                stats.layer_hidden += 1;
                continue;
            }
            // Reject distant blocks before hashing asset paths or transforming submeshes.
            if entity.bounds.distance_squared_to_point(input.pose.position)
                > draw_distance * draw_distance
            {
                stats.distance_culled += 1;
                continue;
            }
            let Some(gpu_asset) = self.gpu_assets.get(&placement.asset) else {
                if input
                    .library
                    .get(&placement.asset)
                    .is_some_and(|a| !a.stats.has_geometry())
                {
                    stats.empty_culled += 1;
                } else {
                    stats.pending_upload += 1;
                }
                continue;
            };
            let aabb = gpu_asset.bounds.transformed(placement.world);
            if !cull_visible(&aabb, input.pose, &frustum, &cull_settings, &mut stats) {
                continue;
            }
            stats.visible_placements += 1;
            let order = match entity.kind {
                EntityKind::Ground => DrawLayer::Ground,
                EntityKind::Dike | EntityKind::Crack => DrawLayer::Filler,
                EntityKind::Wall | EntityKind::Form | EntityKind::Roof => DrawLayer::Structure,
                EntityKind::Rail => DrawLayer::Rail(entity.rail),
                _ => DrawLayer::Object,
            };
            for part in &gpu_asset.parts {
                if part.submeshes.is_empty() {
                    continue;
                }
                if gpu_asset.parts.len() > 1
                    && !is_aabb_visible(
                        &part.bounds.transformed(placement.world),
                        input.pose,
                        &frustum,
                        &cull_settings,
                    )
                {
                    continue;
                }
                let base = placement.world * part.local;
                let tint = if input.settings.local_edit {
                    [0.48, 0.52, 0.58, 1.]
                } else {
                    [1.; 4]
                };
                let mut instance = InstanceRaw::from_world(base, input.pose.position, tint);
                if input.settings.smooth_straight
                    && !gpu_asset.animated
                    && matches!(order, DrawLayer::Rail(0))
                {
                    instance.curve =
                        self.original_curves
                            .preview(input.scene, entity, gpu_asset.bounds);
                }
                instance.uv_bias[0] = part.uv_shift[0] as f32;
                instance.uv_bias[1] = part.uv_shift[1] as f32;
                // Push underlays away by a small relative amount, independent
                // of the texture's opacity or colour key.
                instance.uv_bias[2] = match order {
                    DrawLayer::Ground => 96. * f32::EPSILON,
                    DrawLayer::Filler => 64. * f32::EPSILON,
                    _ => 0.,
                };
                for &mesh_id in &part.submeshes {
                    let Some(mesh) = self.gpu_meshes.get(mesh_id) else {
                        continue;
                    };
                    for range in &mesh.ranges {
                        let layer = if gpu_asset.animated {
                            order
                        } else {
                            order.blended(range.pipeline)
                        };
                        batches.push(layer, mesh_id, range.pipeline, instance);
                    }
                }
            }
        }

        for extra in &self.extras {
            if let Some(key) = &extra.key {
                let Some(gpu) = self.gpu_assets.get(key) else {
                    continue;
                };
                if !cull_visible(
                    &gpu.bounds.transformed(extra.world),
                    input.pose,
                    &frustum,
                    &cull_settings,
                    &mut stats,
                ) {
                    continue;
                }
                for part in &gpu.parts {
                    let mut instance = InstanceRaw::from_world(
                        extra.world * part.local,
                        input.pose.position,
                        extra.tint,
                    );
                    instance.uv_bias[0] = (part.uv_shift[0] + extra.uv[0]) as f32;
                    instance.uv_bias[1] = (part.uv_shift[1] + extra.uv[1]) as f32;
                    for &id in &part.submeshes {
                        for range in &self.gpu_meshes[id].ranges {
                            let mut pipeline = range.pipeline;
                            if extra.tint[3] < 1. {
                                pipeline.class = PipelineClass::AlphaBlend;
                            }
                            batches.push(
                                DrawLayer::Object.blended(pipeline),
                                id,
                                pipeline,
                                instance,
                            );
                        }
                    }
                }
            } else if let Some(&id) = self.procedural_mesh_ids.get(&ProceduralMeshKind::UnitBox) {
                let tint = extra.tint;
                let pipeline = PipelineKey::new(
                    if tint[3] < 1. {
                        PipelineClass::AlphaBlend
                    } else {
                        PipelineClass::Opaque
                    },
                    FaceMode::Double,
                );
                batches.push(
                    DrawLayer::Object.blended(pipeline),
                    id,
                    pipeline,
                    InstanceRaw::from_world(extra.world, input.pose.position, tint),
                );
            }
        }
        // --- Procedural markers and rail fallbacks ---------------------------
        for entity in &input.scene.entities {
            if !input.settings.visibility.layers.is_visible(entity.layer) {
                stats.layer_hidden += entity.procedural.len();
                continue;
            }
            if entity.procedural.is_empty()
                || entity.bounds.distance_squared_to_point(input.pose.position)
                    > draw_distance * draw_distance
            {
                continue;
            }
            for instance in &entity.procedural {
                if instance.visibility == ProceduralVisibility::RailFallback {
                    let custom_gpu_ready = entity
                        .asset
                        .as_ref()
                        .and_then(|asset| asset.key.as_ref())
                        .and_then(|key| self.gpu_assets.get(key))
                        .is_some_and(|asset| {
                            asset.parts.iter().any(|part| !part.submeshes.is_empty())
                        });
                    if custom_gpu_ready && !input.settings.visibility.procedural_rails_overlay {
                        continue;
                    }
                }
                let aabb = procedural_bounds(instance.mesh).transformed(instance.world);
                if !cull_visible(&aabb, input.pose, &frustum, &cull_settings, &mut stats) {
                    continue;
                }
                let Some(&mesh_id) = self.procedural_mesh_ids.get(&instance.mesh) else {
                    continue;
                };
                let raw =
                    InstanceRaw::from_world(instance.world, input.pose.position, instance.tint);
                batches.push(
                    DrawLayer::Procedural.blended(instance.pipeline),
                    mesh_id,
                    instance.pipeline,
                    raw,
                );
                stats.visible_procedural += 1;
                if instance.visibility == ProceduralVisibility::RailFallback {
                    stats.rail_fallbacks += 1;
                }
            }
        }
        stats.cull_ms = cull_started.elapsed().as_secs_f64() * 1000.0;

        // --- Flatten batches, ordering translucent work ----------------------
        let build_started = Instant::now();
        append_batches(&mut batches, &self.gpu_meshes, &mut flat, &mut draws);

        let mut triangles_submitted = 0_usize;
        for record in &draws {
            triangles_submitted = triangles_submitted.saturating_add(
                (record.index_count as usize / 3).saturating_mul(record.instance_count as usize),
            );
        }
        stats.visible_instances = flat.len();
        stats.draw_calls = draws.len();
        stats.triangles_submitted = triangles_submitted;
        stats.gpu_meshes = self.gpu_meshes.len();
        stats.gpu_textures = self.textures.len() + 2;

        // --- Line overlays: full-route alignment, selection, grid -----------

        let alignment_color = [0.15, 0.86, 1.0, 0.94];
        if input.settings.alignment && input.scene.track_polyline.len() >= 2 {
            let mut last: Option<[f32; 3]> = None;
            for &point in &input.scene.track_polyline {
                let relative = camera_relative_point(point, input.pose.position);
                if let Some(previous) = last {
                    always.push(LineVertex {
                        position: previous,
                        color: alignment_color,
                    });
                    always.push(LineVertex {
                        position: relative,
                        color: alignment_color,
                    });
                }
                last = Some(relative);
            }
        }
        if let Some(selected) = input.selected_entity {
            if let Some(entity) = input.scene.entity(selected) {
                let selection_color = [1.0, 0.90, 0.22, 1.0];
                for &point in &aabb_wireframe(entity.bounds) {
                    always.push(LineVertex {
                        position: camera_relative_point(point, input.pose.position),
                        color: selection_color,
                    });
                }
            }
        }
        depth.reserve(input.scene.overlays.len() * 2);
        for &(points, color) in &input.scene.overlays {
            depth.extend(points.map(|p| LineVertex {
                position: camera_relative_point(p, input.pose.position),
                color,
            }));
        }
        if input.settings.visibility.show_grid {
            build_grid_lines(input.pose.position, &mut depth);
        }
        stats.upload_ms = build_started.elapsed().as_secs_f64() * 1000.0;

        // --- Write per-frame GPU buffers -------------------------------------
        let upload_started = Instant::now();
        let env = &input.scene.environment;
        let mut position = bve_core::TrackPos(0.);
        let schedule = &env.backgrounds;
        let mut index = bve_core::BackgroundIndex(0);
        if !schedule.is_empty() || !env.changes.is_empty() {
            let nearest = input.scene.spline.samples().iter().min_by(|a, b| {
                a.world_position
                    .distance_squared(input.pose.position)
                    .total_cmp(&b.world_position.distance_squared(input.pose.position))
            });
            if let Some(sample) = nearest {
                position = sample.track_pos;
                if let Some((_, i)) = schedule
                    .iter()
                    .rev()
                    .find(|(pos, _)| *pos <= sample.track_pos)
                {
                    index = *i;
                }
            }
        }
        let sky = input
            .scene
            .backgrounds
            .get(&index)
            .and_then(|key| self.textures.get(key))
            .filter(|_| !input.settings.gradient_only);
        let repeat = env.repetitions.get(&index).copied().unwrap_or(6);
        let scale = (input.pose.fov_y * 0.5).tan();
        let rgb = |[r, g, b]: [u8; 3]| [r, g, b, 0].map(|v| f32::from(v) / 255.);
        let (ambient, diffuse, sun, fog) = env.at(position);
        let globals = GlobalsUniform {
            view_proj: (Mat4::from_translation(glam::vec3(
                2. * self.jitter[0] / width as f32,
                -2. * self.jitter[1] / height as f32,
                0.,
            )) * render_view_projection(input.pose, aspect))
            .to_cols_array_2d(),
            sun_dir: DVec3::new(sun.x, sun.y, -sun.z)
                .extend(0.)
                .as_vec4()
                .to_array(),
            sun_color: rgb(diffuse),
            ambient: rgb(ambient),
            fog: rgb(fog.color),
            sky_right: (input.pose.right * scale * aspect)
                .extend(0.)
                .as_vec4()
                .to_array(),
            sky_up: (input.pose.up * scale).extend(0.).as_vec4().to_array(),
            sky_forward: input.pose.forward.extend(0.).as_vec4().to_array(),
            params: [
                input.settings.exposure.clamp(0.5, 2.5),
                f32::from(input.settings.fullbright),
                fog.range[0] as f32,
                if input.settings.local_edit {
                    fog.range[0] as f32
                } else {
                    fog.range[1] as f32
                },
            ],
            extra: [
                repeat as f32,
                f32::from(sky.is_some()),
                f32::from(env.preserve_aspect.get(&index).copied().unwrap_or(false)),
                0.,
            ],
        };
        self.queue
            .write_buffer(&self.globals_buffer, 0, bytemuck::bytes_of(&globals));
        self.instance_buffer
            .write(&self.device, &self.queue, bytemuck::cast_slice(&flat));
        self.line_always_buffer
            .write(&self.device, &self.queue, bytemuck::cast_slice(&always));
        self.line_depth_buffer
            .write(&self.device, &self.queue, bytemuck::cast_slice(&depth));
        stats.upload_ms += upload_started.elapsed().as_secs_f64() * 1000.0;

        // --- Record the render pass ------------------------------------------
        let render_started = Instant::now();
        let mut encoder = self
            .device
            .create_command_encoder(&wgpu::CommandEncoderDescriptor {
                label: Some("bve-editor-frame"),
            });
        {
            let color_attachments = [Some(wgpu::RenderPassColorAttachment {
                view: color_view,
                depth_slice: None,
                resolve_target: None,
                ops: wgpu::Operations {
                    load: wgpu::LoadOp::Clear(wgpu::Color {
                        r: f64::from(input.settings.clear_color[0]),
                        g: f64::from(input.settings.clear_color[1]),
                        b: f64::from(input.settings.clear_color[2]),
                        a: f64::from(input.settings.clear_color[3]),
                    }),
                    store: wgpu::StoreOp::Store,
                },
            })];
            let depth_stencil_attachment = Some(wgpu::RenderPassDepthStencilAttachment {
                view: depth_view,
                depth_ops: Some(wgpu::Operations {
                    load: wgpu::LoadOp::Clear(0.0),
                    store: wgpu::StoreOp::Store,
                }),
                stencil_ops: None,
            });
            let pass_descriptor = wgpu::RenderPassDescriptor {
                label: Some("bve-editor-main-pass"),
                color_attachments: &color_attachments,
                depth_stencil_attachment,
                timestamp_writes: None,
                occlusion_query_set: None,
                multiview_mask: None,
            };
            let mut pass = encoder.begin_render_pass(&pass_descriptor);
            if input.settings.sky {
                pass.set_pipeline(&self.sky_pipeline);
                pass.set_bind_group(0, &self.globals_bind_group, &[]);
                pass.set_bind_group(
                    2,
                    sky.map_or(&self.white_bind_group, |tex| &tex.bind_group),
                    &[],
                );
                pass.draw(0..3, 0..1);
                stats.draw_calls += 1;
            }
            // Instance transforms and uniforms change independently of the draw
            // list. Record once after two identical lists. A moving camera
            // with changing visibility stays on the direct drawing path.
            if draws != self.previous_draws || draws.is_empty() {
                self.bundle = None;
                std::mem::swap(&mut self.previous_draws, &mut draws);
                stats.checker_draws = self.record_meshes(&mut pass, &self.previous_draws);
            } else {
                if self.bundle.is_none() {
                    let mut bundle = self.device.create_render_bundle_encoder(
                        &wgpu::RenderBundleEncoderDescriptor {
                            label: Some("bve-visible-geometry"),
                            color_formats: &[Some(OFFSCREEN_COLOR_FORMAT)],
                            depth_stencil: Some(wgpu::RenderBundleDepthStencil {
                                format: DEPTH_FORMAT,
                                depth_read_only: false,
                                stencil_read_only: true,
                            }),
                            sample_count: 1,
                            multiview: None,
                        },
                    );
                    let checkers = self.record_meshes(&mut bundle, &draws);
                    self.bundle = Some((bundle.finish(&Default::default()), checkers));
                }
                if let Some((bundle, checkers)) = &self.bundle {
                    stats.checker_draws = *checkers;
                    pass.execute_bundles([bundle]);
                }
            }
            if !depth.is_empty() {
                pass.set_pipeline(&self.line_depth_pipeline);
                pass.set_bind_group(0, &self.globals_bind_group, &[]);
                pass.set_vertex_buffer(0, self.line_depth_buffer.slice_all());
                pass.draw(0..depth.len() as u32, 0..1);
                stats.draw_calls += 1;
            }
            if !always.is_empty() {
                pass.set_pipeline(&self.line_always_pipeline);
                pass.set_bind_group(0, &self.globals_bind_group, &[]);
                pass.set_vertex_buffer(0, self.line_always_buffer.slice_all());
                pass.draw(0..always.len() as u32, 0..1);
                stats.draw_calls += 1;
            }
        }
        self.queue.submit(Some(encoder.finish()));
        stats.render_ms = render_started.elapsed().as_secs_f64() * 1000.0;
        stats.total_ms = started.elapsed().as_secs_f64() * 1000.0;
        self.scratch = FrameScratch {
            batches,
            flat,
            draws,
            depth,
            always,
        };
        self.last_stats = stats.clone();
        stats
    }

    /// Returns the statistics of the most recent frame.
    #[must_use]
    pub fn last_stats(&self) -> &FrameStats {
        &self.last_stats
    }

    /// Copies the current offscreen color target to CPU RGBA8 bytes (tightly
    /// packed, top-left origin, sRGB-encoded). Used by the headless GPU test
    /// and optional screenshots.
    pub fn read_target_rgba(&self) -> Result<Vec<u8>, String> {
        let Some(target) = self.target.as_ref() else {
            return Err("no offscreen target".to_owned());
        };
        self.read_rgba(target.color_texture())
    }

    pub(crate) fn read_rgba(&self, texture: &wgpu::Texture) -> Result<Vec<u8>, String> {
        let width = texture.width();
        let height = texture.height();
        let unpadded = width as usize * 4;
        let bytes_per_row = unpadded.div_ceil(256) * 256;
        let size = bytes_per_row as u64 * u64::from(height);
        let buffer = self.device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("bve-readback"),
            size,
            usage: wgpu::BufferUsages::COPY_DST | wgpu::BufferUsages::MAP_READ,
            mapped_at_creation: false,
        });
        let mut encoder = self
            .device
            .create_command_encoder(&wgpu::CommandEncoderDescriptor {
                label: Some("bve-readback-encoder"),
            });
        encoder.copy_texture_to_buffer(
            wgpu::TexelCopyTextureInfo {
                texture,
                mip_level: 0,
                origin: wgpu::Origin3d::ZERO,
                aspect: wgpu::TextureAspect::All,
            },
            wgpu::TexelCopyBufferInfo {
                buffer: &buffer,
                layout: wgpu::TexelCopyBufferLayout {
                    offset: 0,
                    bytes_per_row: Some(bytes_per_row as u32),
                    rows_per_image: Some(height),
                },
            },
            wgpu::Extent3d {
                width,
                height,
                depth_or_array_layers: 1,
            },
        );
        self.queue.submit(Some(encoder.finish()));
        let slice = buffer.slice(..);
        let (sender, receiver) = mpsc::channel::<Result<(), wgpu::BufferAsyncError>>();
        slice.map_async(wgpu::MapMode::Read, move |result| {
            let _ = sender.send(result);
        });
        self.device
            .poll(wgpu::PollType::wait_indefinitely())
            .map_err(|error| format!("GPU poll failed: {error:?}"))?;
        let map_result = receiver
            .recv()
            .map_err(|error| format!("readback channel closed: {error}"))?;
        map_result.map_err(|error| format!("buffer map failed: {error}"))?;
        let mapped = slice.get_mapped_range();
        let mut output = Vec::with_capacity(unpadded * height as usize);
        for row in 0..height as usize {
            let start = row * bytes_per_row;
            let Some(end) = start.checked_add(unpadded) else {
                return Err("readback row overflow".to_owned());
            };
            let Some(bytes) = mapped.get(start..end) else {
                return Err("readback row outside mapped range".to_owned());
            };
            output.extend_from_slice(bytes);
        }
        drop(mapped);
        buffer.unmap();
        Ok(output)
    }

    /// Total number of uploaded GPU meshes (assets + procedural).
    #[must_use]
    pub fn gpu_mesh_count(&self) -> usize {
        self.gpu_meshes.len()
    }

    /// Number of uploaded custom textures (excluding white/checker).
    #[must_use]
    pub fn uploaded_texture_count(&self) -> usize {
        self.textures.len()
    }

    /// Number of textures that failed to decode/upload.
    #[must_use]
    pub fn failed_texture_count(&self) -> usize {
        self.failed_textures.len()
    }

    /// Number of assets uploaded so far.
    #[must_use]
    pub fn uploaded_asset_count(&self) -> usize {
        self.uploaded_assets.len()
    }

    /// Returns a texture failure message, for the inspector/diagnostics.
    #[must_use]
    pub fn texture_failure(&self, key: &TextureKey) -> Option<&str> {
        self.failed_textures.get(key).map(String::as_str)
    }

    /// Shader module accessor used only for diagnostics/tests.
    #[must_use]
    pub fn shader(&self) -> &wgpu::ShaderModule {
        &self.shader
    }

    /// Exposes the global bind group layout for callers that want to build
    /// diagnostic pipelines.
    #[must_use]
    pub fn globals_layout(&self) -> &wgpu::BindGroupLayout {
        &self.globals_layout
    }

    /// Exposes the material bind group layout.
    #[must_use]
    pub fn material_layout(&self) -> &wgpu::BindGroupLayout {
        &self.material_layout
    }

    /// Exposes the texture bind group layout.
    #[must_use]
    pub fn texture_layout(&self) -> &wgpu::BindGroupLayout {
        &self.texture_layout
    }
}

// ---------------------------------------------------------------------------
// Pipeline creation
// ---------------------------------------------------------------------------

fn create_mesh_pipeline(
    device: &wgpu::Device,
    shader: &wgpu::ShaderModule,
    layout: &wgpu::PipelineLayout,
    key: PipelineKey,
    rail: bool,
) -> wgpu::RenderPipeline {
    let writes_depth = matches!(key.class, PipelineClass::Opaque | PipelineClass::Cutout);
    let blend = match key.class {
        PipelineClass::Opaque | PipelineClass::Cutout => wgpu::BlendState::REPLACE,
        PipelineClass::AlphaBlend => wgpu::BlendState::ALPHA_BLENDING,
        PipelineClass::Additive => wgpu::BlendState {
            color: wgpu::BlendComponent {
                src_factor: wgpu::BlendFactor::One,
                dst_factor: wgpu::BlendFactor::One,
                operation: wgpu::BlendOperation::Add,
            },
            alpha: wgpu::BlendComponent {
                src_factor: wgpu::BlendFactor::One,
                dst_factor: wgpu::BlendFactor::One,
                operation: wgpu::BlendOperation::Add,
            },
        },
    };
    let label = format!("bve-mesh-{:?}-{:?}", key.class, key.face);
    device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
        label: Some(&label),
        layout: Some(layout),
        vertex: wgpu::VertexState {
            module: shader,
            entry_point: Some("vs_mesh"),
            compilation_options: wgpu::PipelineCompilationOptions::default(),
            buffers: &[MESH_VERTEX_LAYOUT, INSTANCE_LAYOUT],
        },
        primitive: wgpu::PrimitiveState {
            topology: wgpu::PrimitiveTopology::TriangleList,
            strip_index_format: None,
            front_face: wgpu::FrontFace::Ccw,
            cull_mode: match key.face {
                FaceMode::Single => Some(wgpu::Face::Back),
                FaceMode::Double => None,
            },
            unclipped_depth: false,
            polygon_mode: wgpu::PolygonMode::Fill,
            conservative: false,
        },
        depth_stencil: Some(wgpu::DepthStencilState {
            format: DEPTH_FORMAT,
            depth_write_enabled: Some(writes_depth),
            depth_compare: Some(wgpu::CompareFunction::GreaterEqual),
            stencil: wgpu::StencilState::default(),
            bias: wgpu::DepthBiasState::default(),
        }),
        multisample: wgpu::MultisampleState::default(),
        fragment: Some(wgpu::FragmentState {
            module: shader,
            entry_point: Some(if rail { "fs_rail" } else { "fs_mesh" }),
            compilation_options: wgpu::PipelineCompilationOptions::default(),
            targets: &[Some(wgpu::ColorTargetState {
                format: OFFSCREEN_COLOR_FORMAT,
                blend: Some(blend),
                write_mask: wgpu::ColorWrites::ALL,
            })],
        }),
        multiview_mask: None,
        cache: None,
    })
}

fn create_sky_pipeline(
    device: &wgpu::Device,
    shader: &wgpu::ShaderModule,
    layout: &wgpu::PipelineLayout,
) -> wgpu::RenderPipeline {
    device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
        label: Some("bve-sky"),
        layout: Some(layout),
        vertex: wgpu::VertexState {
            module: shader,
            entry_point: Some("vs_sky"),
            compilation_options: Default::default(),
            buffers: &[],
        },
        primitive: Default::default(),
        depth_stencil: Some(wgpu::DepthStencilState {
            format: DEPTH_FORMAT,
            depth_write_enabled: Some(false),
            depth_compare: Some(wgpu::CompareFunction::Always),
            stencil: Default::default(),
            bias: Default::default(),
        }),
        multisample: Default::default(),
        fragment: Some(wgpu::FragmentState {
            module: shader,
            entry_point: Some("fs_sky"),
            compilation_options: Default::default(),
            targets: &[Some(OFFSCREEN_COLOR_FORMAT.into())],
        }),
        multiview_mask: None,
        cache: None,
    })
}

fn create_line_pipeline(
    device: &wgpu::Device,
    shader: &wgpu::ShaderModule,
    layout: &wgpu::PipelineLayout,
    label: &str,
    depth_compare: wgpu::CompareFunction,
) -> wgpu::RenderPipeline {
    device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
        label: Some(label),
        layout: Some(layout),
        vertex: wgpu::VertexState {
            module: shader,
            entry_point: Some("vs_line"),
            compilation_options: wgpu::PipelineCompilationOptions::default(),
            buffers: &[LINE_LAYOUT],
        },
        primitive: wgpu::PrimitiveState {
            topology: wgpu::PrimitiveTopology::LineList,
            strip_index_format: None,
            front_face: wgpu::FrontFace::Ccw,
            cull_mode: None,
            unclipped_depth: false,
            polygon_mode: wgpu::PolygonMode::Fill,
            conservative: false,
        },
        depth_stencil: Some(wgpu::DepthStencilState {
            format: DEPTH_FORMAT,
            depth_write_enabled: Some(false),
            depth_compare: Some(depth_compare),
            stencil: wgpu::StencilState::default(),
            bias: wgpu::DepthBiasState::default(),
        }),
        multisample: wgpu::MultisampleState::default(),
        fragment: Some(wgpu::FragmentState {
            module: shader,
            entry_point: Some("fs_line"),
            compilation_options: wgpu::PipelineCompilationOptions::default(),
            targets: &[Some(wgpu::ColorTargetState {
                format: OFFSCREEN_COLOR_FORMAT,
                blend: Some(wgpu::BlendState::ALPHA_BLENDING),
                write_mask: wgpu::ColorWrites::ALL,
            })],
        }),
        multiview_mask: None,
        cache: None,
    })
}

fn create_material_bind_group(
    device: &wgpu::Device,
    layout: &wgpu::BindGroupLayout,
    material: &MaterialUniform,
) -> wgpu::BindGroup {
    let buffer = device.create_buffer_init(&wgpu::util::BufferInitDescriptor {
        label: Some("bve-material-uniform"),
        contents: bytemuck::bytes_of(material),
        usage: wgpu::BufferUsages::UNIFORM,
    });
    device.create_bind_group(&wgpu::BindGroupDescriptor {
        label: Some("bve-material-bind-group"),
        layout,
        entries: &[wgpu::BindGroupEntry {
            binding: 0,
            resource: buffer.as_entire_binding(),
        }],
    })
}

#[allow(clippy::too_many_arguments)]
fn create_texture_bind_group(
    device: &wgpu::Device,
    queue: &wgpu::Queue,
    layout: &wgpu::BindGroupLayout,
    sampler: &wgpu::Sampler,
    label: &str,
    width: u32,
    height: u32,
    rgba: &[u8],
) -> wgpu::BindGroup {
    let texture = device.create_texture(&wgpu::TextureDescriptor {
        label: Some(label),
        size: wgpu::Extent3d {
            width,
            height,
            depth_or_array_layers: 1,
        },
        mip_level_count: 1,
        sample_count: 1,
        dimension: wgpu::TextureDimension::D2,
        format: wgpu::TextureFormat::Rgba8UnormSrgb,
        usage: wgpu::TextureUsages::TEXTURE_BINDING | wgpu::TextureUsages::COPY_DST,
        view_formats: &[],
    });
    queue.write_texture(
        wgpu::TexelCopyTextureInfo {
            texture: &texture,
            mip_level: 0,
            origin: wgpu::Origin3d::ZERO,
            aspect: wgpu::TextureAspect::All,
        },
        rgba,
        wgpu::TexelCopyBufferLayout {
            offset: 0,
            bytes_per_row: Some(width.saturating_mul(4)),
            rows_per_image: Some(height),
        },
        wgpu::Extent3d {
            width,
            height,
            depth_or_array_layers: 1,
        },
    );
    let view = texture.create_view(&wgpu::TextureViewDescriptor::default());
    device.create_bind_group(&wgpu::BindGroupDescriptor {
        label: Some(label),
        layout,
        entries: &[
            wgpu::BindGroupEntry {
                binding: 0,
                resource: wgpu::BindingResource::TextureView(&view),
            },
            wgpu::BindGroupEntry {
                binding: 1,
                resource: wgpu::BindingResource::Sampler(sampler),
            },
        ],
    })
}

fn build_checkerboard(width: u32, height: u32, cell: u32) -> Vec<u8> {
    let mut rgba = vec![255_u8; width as usize * height as usize * 4];
    for y in 0..height {
        for x in 0..width {
            let index = (y as usize * width as usize + x as usize) * 4;
            let dark = ((x / cell) + (y / cell)) % 2 == 0;
            let color = if dark {
                (62_u8, 42_u8, 74_u8)
            } else {
                (180_u8, 138_u8, 196_u8)
            };
            if let Some(pixel) = rgba.get_mut(index..index + 4) {
                pixel[0] = color.0;
                pixel[1] = color.1;
                pixel[2] = color.2;
                pixel[3] = 255;
            }
        }
    }
    rgba
}

// ---------------------------------------------------------------------------
// Math helpers
// ---------------------------------------------------------------------------

#[cfg(test)]
fn reflection() -> DMat4 {
    DMat4::from_cols(
        DVec4::new(1.0, 0.0, 0.0, 0.0),
        DVec4::new(0.0, 1.0, 0.0, 0.0),
        DVec4::new(0.0, 0.0, -1.0, 0.0),
        DVec4::new(0.0, 0.0, 0.0, 1.0),
    )
}

/// `M_rh_rel = S * T(-camera_lh) * M_lh * S` cast to `f32` for the GPU.
pub(crate) fn camera_relative_rh(world: DMat4, camera_lh: DVec3) -> Mat4 {
    // Fold the two reflections and the eye translation into column
    // operations. These are affine transforms, so only the origin moves.
    let mirror = DVec4::new(1., 1., -1., 1.);
    DMat4::from_cols(
        world.x_axis * mirror,
        world.y_axis * mirror,
        -world.z_axis * mirror,
        (world.w_axis - camera_lh.extend(0.)) * mirror,
    )
    .as_mat4()
}

/// Camera-relative RH point for a world-space LH line vertex.
fn camera_relative_point(point: DVec3, camera_lh: DVec3) -> [f32; 3] {
    let relative = point - camera_lh;
    [relative.x as f32, relative.y as f32, -relative.z as f32]
}

/// Rotation-only view matrix for camera-relative instances. The camera is at
/// the origin; `CameraPose::view_matrix_rh` contains the world-space eye
/// translation, which is removed here.
pub(crate) fn render_view_projection(pose: &CameraPose, aspect: f64) -> Mat4 {
    let mut view = pose.view_matrix_rh();
    view.w_axis = Vec4::new(0.0, 0.0, 0.0, 1.0);
    // Reversed floating-point depth keeps sub-centimetre resolution at
    // kilometre distances. Construct the Z row directly, avoiding 1 - z
    // cancellation. Public camera projection and culling stay unchanged.
    let mut projection = pose.projection_matrix_rh(aspect);
    let scale = pose.near / (pose.far - pose.near);
    projection.z_axis.z = scale as f32;
    projection.w_axis.z = (pose.far * scale) as f32;
    projection * view
}

fn cull_visible(
    aabb: &Aabb,
    pose: &CameraPose,
    frustum: &Frustum,
    settings: &CullSettings,
    stats: &mut FrameStats,
) -> bool {
    if aabb.is_empty() {
        stats.empty_culled += 1;
        return false;
    }
    if is_aabb_visible(aabb, pose, frustum, settings) {
        return true;
    }
    if aabb.distance_to_point(pose.position) > settings.draw_distance_m {
        stats.distance_culled += 1;
    } else {
        stats.frustum_culled += 1;
    }
    false
}

fn append_batches(
    batches: &mut Batches,
    meshes: &[GpuMesh],
    flat_instances: &mut Vec<InstanceRaw>,
    draws: &mut Vec<DrawRecord>,
) {
    for (layer, mesh_id, pipeline, instances) in batches.ordered() {
        let Some(mesh) = meshes.get(mesh_id) else {
            continue;
        };
        let (index_start, index_count) = if mesh.procedural {
            (0, mesh.full_index_count)
        } else {
            // Each GPU mesh has one material and one range per face mode.
            // Ghosts override the blend class, keeping the original index spans.
            match mesh
                .ranges
                .iter()
                .find(|range| range.pipeline.face == pipeline.face)
            {
                Some(range) => (range.start, range.count),
                None => continue,
            }
        };
        if index_count == 0 {
            continue;
        }
        let Some(instance_start) = u32::try_from(flat_instances.len()).ok() else {
            continue;
        };
        let Some(instance_count) = u32::try_from(instances.len()).ok() else {
            continue;
        };
        let rail = matches!(layer, DrawLayer::Rail(_)) && !pipeline.is_translucent();
        flat_instances.extend_from_slice(instances);
        draws.push(DrawRecord {
            rail,
            mesh_id,
            pipeline,
            index_start,
            index_count,
            instance_start,
            instance_count,
        });
    }
}

fn build_grid_lines(camera: DVec3, out: &mut Vec<LineVertex>) {
    let y = camera.y - 1.8;
    let step = GRID_STEP_M;
    let half = GRID_EXTENT_M;
    let min_x = ((camera.x - half) / step).floor() * step;
    let max_x = ((camera.x + half) / step).ceil() * step;
    let min_z = ((camera.z - half) / step).floor() * step;
    let max_z = ((camera.z + half) / step).ceil() * step;
    let minor = [0.34, 0.42, 0.54, 0.38];
    let major = [0.45, 0.55, 0.68, 0.52];
    let mut x = min_x;
    while x <= max_x + 1.0e-6 {
        let is_major = (x / 50.0).round() * 50.0 == x;
        let color = if is_major { major } else { minor };
        out.push(LineVertex {
            position: camera_relative_point(DVec3::new(x, y, min_z), camera),
            color,
        });
        out.push(LineVertex {
            position: camera_relative_point(DVec3::new(x, y, max_z), camera),
            color,
        });
        x += step;
    }
    let mut z = min_z;
    while z <= max_z + 1.0e-6 {
        let is_major = (z / 50.0).round() * 50.0 == z;
        let color = if is_major { major } else { minor };
        out.push(LineVertex {
            position: camera_relative_point(DVec3::new(min_x, y, z), camera),
            color,
        });
        out.push(LineVertex {
            position: camera_relative_point(DVec3::new(max_x, y, z), camera),
            color,
        });
        z += step;
    }
}

/// Appends history samples for FPS smoothing; returns frames-per-second.
///
/// The UI uses a `VecDeque` of frame durations; this helper is kept public so
/// the app and tests share the exact formula.
#[must_use]
pub fn fps_from_history(history: &[f32], frame_count: usize) -> f32 {
    if history.is_empty() || frame_count == 0 {
        return 0.0;
    }
    let seconds: f32 = history
        .iter()
        .copied()
        .filter(|dt| dt.is_finite() && *dt > 0.0)
        .sum();
    if seconds <= 0.0 {
        0.0
    } else {
        (frame_count as f32 / seconds).min(999.0)
    }
}

/// Maximum number of frame history samples kept by the UI.
#[must_use]
pub const fn frame_history_capacity() -> usize {
    FRAME_HISTORY_CAP
}

/// Re-exported rail ribbon length for UI labels/tests.
#[must_use]
pub fn rail_ribbon_length_m() -> f64 {
    RAIL_RIBBON_LENGTH
}

#[cfg(test)]
mod tests {
    use super::{
        build_checkerboard, camera_relative_point, camera_relative_rh, reflection,
        render_view_projection, InstanceRaw, OFFSCREEN_COLOR_FORMAT,
    };
    use crate::camera::{free_fly_pose, FreeFlyState};
    use glam::{DMat4, DVec3};

    #[test]
    fn local_edit_reuses_vertex_buffers_until_material_or_topology_changes() -> anyhow::Result<()> {
        let gpu = crate::headless::create_gpu_context()?;
        let mut renderer = super::RouteRenderer::new(&gpu.device, &gpu.queue);
        let initial = renderer.gpu_meshes.len();
        let path = std::path::Path::new("panel.csv");
        let mut mesh = bve_formats::parse_csv(
            "CreateMeshBuilder\nAddVertex,0,0,0\nAddVertex,1,0,0\nAddVertex,0,1,0\nAddFace,0,1,2\n",
            path,
        )?;
        let preview = |mesh: &bve_formats::Mesh| {
            crate::asset::preview_mesh(path, mesh, &Default::default(), &Default::default())
        };
        let original = preview(&mesh);
        let key = &original.key;
        renderer.upload_edit(&original, None);
        let buffers = |renderer: &super::RouteRenderer| {
            let id = renderer.gpu_assets[key].parts[0].submeshes[0];
            let uploaded = &renderer.gpu_meshes[id];
            (
                uploaded.vertex_buffer.clone(),
                uploaded.index_buffer.clone(),
            )
        };
        let first = buffers(&renderer);
        mesh.submeshes[0].vertices[1].position.x = 2.;
        let moved = preview(&mesh);
        renderer.upload_edit(&moved, Some(&original));
        assert_eq!(first, buffers(&renderer));
        assert_eq!(renderer.gpu_assets[key].bounds.max.x, 2.);
        mesh.submeshes[0].material.color = [0, 100, 255, 255];
        let recoloured = preview(&mesh);
        renderer.upload_edit(&recoloured, Some(&moved));
        let second = buffers(&renderer);
        assert_ne!(first, second);
        mesh.submeshes[0].faces[0].indices.reverse();
        let reversed = preview(&mesh);
        renderer.upload_edit(&reversed, Some(&recoloured));
        assert_ne!(second, buffers(&renderer));
        assert_eq!(renderer.gpu_meshes.len(), initial + 1);
        renderer.retire(std::slice::from_ref(key));
        assert_eq!(renderer.gpu_meshes.len(), initial);
        assert!(!renderer.gpu_assets.contains_key(key));
        Ok(())
    }

    #[test]
    fn pooled_batches_preserve_draw_and_transparency_order_between_frames() {
        use super::{Batches, DrawLayer, FaceMode, PipelineClass, PipelineKey};
        let opaque = PipelineKey::new(PipelineClass::Cutout, FaceMode::Double);
        let alpha = PipelineKey::new(PipelineClass::AlphaBlend, FaceMode::Single);
        let add = PipelineKey::new(PipelineClass::Additive, FaceMode::Single);
        let x = |n: f64| {
            InstanceRaw::from_world(DMat4::from_translation(DVec3::X * n), DVec3::ZERO, [1.; 4])
        };
        let mut b = Batches::default();
        b.begin(3);
        let layer = DrawLayer::Object;
        b.push(layer.blended(add), 1, add, x(2.));
        b.push(layer.blended(alpha), 2, alpha, x(4.));
        b.push(layer.blended(alpha), 1, alpha, x(8.));
        b.push(layer.blended(alpha), 2, alpha, x(10.));
        b.push(layer.blended(alpha), 2, alpha, x(-4.));
        b.push(DrawLayer::Rail(u32::MAX), 2, opaque, x(1.));
        b.push(DrawLayer::Rail(0), 2, opaque, x(2.));
        b.push(layer, 1, alpha, x(10.)); // animated meshes retain authored layer
        b.push(DrawLayer::Ground, 2, opaque, x(1.));
        {
            let mut order = b.ordered();
            assert_eq!(order.next().map(|e| e.0), Some(DrawLayer::Ground));
            assert_eq!(order.next().map(|e| e.0), Some(DrawLayer::Rail(0)));
            assert_eq!(order.next().map(|e| e.0), Some(DrawLayer::Rail(u32::MAX)));
            assert_eq!(order.next().map(|e| e.0), Some(layer));
            let batch = order.next().map(|e| {
                (
                    e.0,
                    e.1,
                    e.3.iter().map(|r| r.model[3][0]).collect::<Vec<_>>(),
                )
            });
            assert_eq!(batch, Some((DrawLayer::Alpha, 2, vec![10., 4., -4.])));
            assert_eq!(
                order.next().map(|e| (e.0, e.1)),
                Some((DrawLayer::Alpha, 1))
            );
            assert_eq!(order.next().map(|e| e.0), Some(DrawLayer::Additive));
            assert!(order.next().is_none());
        }
        b.begin(3);
        b.push(DrawLayer::Rail(0), 2, opaque, x(7.));
        assert_eq!(
            b.ordered()
                .map(|e| (e.1, e.3.len(), e.3[0].model[3][0]))
                .collect::<Vec<_>>(),
            vec![(2, 1, 7.)]
        );
        b.begin(1);
        assert_eq!(b.ordered().count(), 0);
    }

    #[test]
    fn recycled_slots_track_peak_concurrency_not_number_of_rail_edits() {
        use super::{Batches, DrawLayer, FaceMode, PipelineClass, PipelineKey};
        let pipeline = PipelineKey::new(PipelineClass::Cutout, FaceMode::Double);
        let mut b = Batches::default();
        for rail in 1..=1000 {
            b.begin(1);
            for id in [u32::MAX - rail, 0, u32::MAX - rail] {
                b.push(DrawLayer::Rail(id), 0, pipeline, InstanceRaw::default());
            }
            let visible = b
                .ordered()
                .map(|(layer, _, _, instances)| (layer, instances.len()))
                .collect::<Vec<_>>();
            assert_eq!(
                visible,
                [
                    (DrawLayer::Rail(0), 1),
                    (DrawLayer::Rail(u32::MAX - rail), 2)
                ]
            );
            assert_eq!(b.by_mesh[0].len(), 2);
        }
    }

    #[test]
    fn affine_fast_path_matches_full_matrix_conjugation() {
        let camera = DVec3::new(41234.999, 12.001, 52345.222);
        let world = DMat4::from_scale_rotation_translation(
            DVec3::new(2.5, 0.82, -1.01),
            glam::DQuat::from_euler(glam::EulerRot::YXZ, -0.97, 0.123, 0.75),
            camera + DVec3::new(0.0001, -0.3, 0.004),
        );
        let s = reflection();
        let reference = (s * (DMat4::from_translation(-camera) * world) * s).as_mat4();
        assert_eq!(camera_relative_rh(world, camera), reference);
    }

    #[test]
    fn reflection_conjugation_mirrors_z_and_translation() {
        let world = DMat4::from_translation(DVec3::new(45_000.0, -3.0, 32_000.0));
        let camera = DVec3::new(44_900.0, 1.0, 31_990.0);
        let result = camera_relative_rh(world, camera);
        let origin = result.transform_point3(glam::Vec3::ZERO);
        assert!((origin.x - 100.0).abs() < 1e-4);
        assert!((origin.y + 4.0).abs() < 1e-4);
        // Native forward +Z is reflected to camera-relative -Z.
        assert!((origin.z + 10.0).abs() < 1e-4);
        let s = reflection();
        assert!(s.determinant() < 0.0);
    }

    #[test]
    fn instance_contains_camera_relative_translation_only() {
        let world = DMat4::from_translation(DVec3::new(500.0, 2.0, 100.0));
        let raw = InstanceRaw::from_world(world, DVec3::new(450.0, 0.0, 90.0), [1.0; 4]);
        assert_eq!(raw.model[3][0], 50.0);
        assert_eq!(raw.model[3][1], 2.0);
        assert_eq!(raw.model[3][2], -10.0);
        assert_eq!(raw.model[3][3], 1.0);
    }

    #[test]
    fn line_points_mirror_z() {
        let point = DVec3::new(1.0, 2.0, 3.0);
        let camera = DVec3::new(1.0, 2.0, 2.0);
        assert_eq!(camera_relative_point(point, camera), [0.0, 0.0, -1.0]);
    }

    #[test]
    fn camera_relative_render_projection_matches_world_projection() {
        // Verify the rotation-only view + camera-relative instance matrices
        // produce the same clip-space position as the full world view-proj.
        let state = FreeFlyState {
            position: DVec3::new(44_950.0, 3.0, 31_980.0),
            yaw: 0.3,
            pitch: 0.12,
        };
        let pose = free_fly_pose(&state, 1.0, 0.15, 120_000.0);
        let aspect = 16.0 / 9.0;
        let full = pose.view_projection_rh(aspect);
        let relative_vp = render_view_projection(&pose, aspect);
        let point = DVec3::new(45_000.0, 5.0, 32_000.0);
        // `view_matrix_rh` consumes S-reflected render-space positions.
        let world_clip =
            full * glam::Vec4::new(point.x as f32, point.y as f32, -point.z as f32, 1.0);
        let relative = camera_relative_point(point, pose.position);
        let relative_clip =
            relative_vp * glam::Vec4::new(relative[0], relative[1], relative[2], 1.0);
        let a = world_clip.truncate() / world_clip.w;
        let mut b = relative_clip.truncate() / relative_clip.w;
        b.z = 1.0 - b.z; // GPU uses reversed Z.
                         // The world-space leg is f32 and loses mm precision at 45 km; the
                         // camera-relative path is the precise one. 2e-4 NDC (~0.1 px at 1080p)
                         // is tight enough to prove the two paths describe the same camera.
        assert!((a - b).length() < 2.0e-4, "NDC mismatch: {a:?} vs {b:?}");
        assert_eq!(
            OFFSCREEN_COLOR_FORMAT,
            eframe::wgpu::TextureFormat::Rgba8UnormSrgb
        );
    }

    #[test]
    fn checkerboard_is_rgba_and_alternating() {
        let rgba = build_checkerboard(32, 32, 4);
        assert_eq!(rgba.len(), 32 * 32 * 4);
        assert_ne!(&rgba[0..4], &rgba[4 * 4..4 * 5]);
    }

    #[test]
    fn relative_transform_round_trips_at_45km() {
        let world = DMat4::from_translation(DVec3::new(45_000.0, 10.0, 32_000.0));
        let camera = DVec3::new(44_990.0, 1.5, 31_990.0);
        let relative = camera_relative_rh(world, camera);
        let origin = relative.transform_point3(glam::Vec3::ZERO);
        let expected = camera_relative_point(DVec3::new(45_000.0, 10.0, 32_000.0), camera);
        assert!((origin - glam::Vec3::from_array(expected)).length() < 1e-4);
    }
}
