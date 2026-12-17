//! Display-only route effects. The editor, hit tests, mesh editor and captures remain native.
use super::*;
use crate::renderer::{render_view_projection, OffscreenTarget};
use eframe::egui_wgpu::{RenderState, WgpuSetup};
use glam::Mat4;
use serde::{Deserialize, Serialize};
#[cfg(all(
    feature = "dlss",
    target_arch = "x86_64",
    any(target_os = "windows", target_os = "linux")
))]
pub(super) mod ngx;

#[derive(Default, Copy, Clone, PartialEq, Eq, Serialize, Deserialize, Debug)]
enum Api {
    #[default]
    Auto,
    Vulkan,
    Dx12,
    Metal,
}
impl Api {
    fn backend(self) -> Option<wgpu::Backends> {
        match self {
            Self::Auto => None,
            Self::Dx12 if cfg!(windows) => Some(wgpu::Backends::DX12),
            Self::Vulkan if !cfg!(target_os = "macos") => Some(wgpu::Backends::VULKAN),
            Self::Metal if cfg!(target_os = "macos") => Some(wgpu::Backends::METAL),
            _ => None,
        }
    }
}

#[derive(Default, Copy, Clone, PartialEq, Eq, Serialize, Deserialize, Debug)]
pub(super) enum Upscale {
    #[default]
    Native,
    Fsr,
    Spatial,
    Dlss,
}
#[derive(Default, Copy, Clone, PartialEq, Eq, Serialize, Deserialize, Debug)]
pub(super) enum Quality {
    #[default]
    High,
    Balanced,
    Performance,
}
#[derive(Default, Copy, Clone, PartialEq, Eq, Serialize, Deserialize, Debug)]
#[serde(default)]
pub(super) struct Options {
    api: Api,
    pub(super) upscale: Upscale,
    pub(super) quality: Quality,
    pub(super) generate: bool,
}
impl Options {
    fn size(self, size: [u32; 2]) -> [u32; 2] {
        if self.upscale == Upscale::Native {
            return size;
        }
        let ratio = match self.quality {
            Quality::High => 1.5,
            Quality::Balanced => 1.7,
            Quality::Performance => 2.0,
        };
        size.map(|s| ((s as f32 / ratio).round() as u32).max(1))
    }

    pub(super) fn configure(self, setup: &mut WgpuSetup) -> Viewport {
        if let WgpuSetup::CreateNew(create) = setup {
            if let Some(api) = self.api.backend() {
                // Probe before committing a saved preference on a different GPU.
                let instance = wgpu::Instance::new(wgpu::InstanceDescriptor {
                    backends: api,
                    ..wgpu::InstanceDescriptor::new_without_display_handle()
                });
                if pollster::block_on(instance.request_adapter(&Default::default())).is_ok() {
                    create.instance_descriptor.backends = api;
                } else {
                    logging::record(
                        Level::Warn,
                        "gpu",
                        format!("Unavailable {api:?}, using automatic selection"),
                    );
                }
            }
            #[cfg(all(
                feature = "dlss",
                target_arch = "x86_64",
                any(target_os = "windows", target_os = "linux")
            ))]
            if create
                .instance_descriptor
                .backends
                .contains(wgpu::Backends::VULKAN)
                && self.api != Api::Dx12
            {
                match ngx::setup(create) {
                    Ok((existing, sdk)) => {
                        *setup = WgpuSetup::Existing(existing);
                        return Viewport {
                            sdk: Some(sdk),
                            ..Default::default()
                        };
                    }
                    Err(e) => {
                        logging::record(Level::Warn, "gpu", format!("DLSS initialization: {e:#}"))
                    }
                }
            }
        }
        Viewport::default()
    }

    pub(super) fn panel(
        &mut self,
        ui: &mut egui::Ui,
        l: Locale,
        distance: &mut f64,
        g: &Viewport,
        state: &RenderState,
    ) {
        let t = |a, b| tr(l, a, b);
        let info = state.adapter.get_info();
        ui.label(format!("{} · {:?}", info.name, info.backend));
        ui.horizontal_wrapped(|ui| {
            ui.label(t("Graphics API", "圖形 API"));
            for (api, name) in [
                (Api::Auto, t("Auto", "自動")),
                (Api::Vulkan, "Vulkan"),
                (Api::Dx12, "DirectX 12"),
                (Api::Metal, "Metal"),
            ] {
                if api == Api::Auto || api.backend().is_some() {
                    ui.selectable_value(&mut self.api, api, name);
                }
            }
        });
        ui.weak(t(
            "Save and restart to change API.",
            "儲存設定並重新啟動後切換圖形 API。",
        ));
        ui.separator();
        ui.horizontal_wrapped(|ui| {
            ui.label(t("Scene detail", "場景細節"));
            for (label, d) in [
                (t("Low", "低"), 1500.),
                (t("Standard", "標準"), DEFAULT_DRAW_DISTANCE_M),
                (t("High", "高"), 6000.),
            ] {
                ui.selectable_value(distance, d, format!("{label} · {:.1} km", d / 1000.));
            }
        });
        ui.weak(t(
            "Sets render distance. Fine-tune in Overlays.",
            "設定顯示距離，可於疊加層微調。",
        ));
        let dlss = g.available() && self.api != Api::Dx12;
        ui.horizontal_wrapped(|ui| {
            ui.label(t("Upscaling", "解像度提升"));
            ui.selectable_value(&mut self.upscale, Upscale::Native, t("Native", "原生"));
            ui.selectable_value(&mut self.upscale, Upscale::Spatial, "FSR 1.0");
            ui.add_enabled_ui(supports_fsr(&state.device), |ui| {
                ui.selectable_value(&mut self.upscale, Upscale::Fsr, "FSR 3.1");
            });
            ui.add_enabled_ui(dlss, |ui| {
                ui.selectable_value(&mut self.upscale, Upscale::Dlss, dlss_label())
                    .on_hover_text(t(
                        "Super Resolution · the NVIDIA driver can override the requested model",
                        "超解像度 · NVIDIA 驅動程式可能會覆寫所選模型",
                    ));
            });
        });
        if !dlss {
            if self.upscale == Upscale::Dlss {
                self.upscale = Upscale::Native;
            }
            ui.weak(t(
                "DLSS needs the DLSS build, Vulkan and a supported RTX GPU.",
                "DLSS 需要支援 DLSS 的版本、Vulkan 及相容的 RTX 顯示卡。",
            ));
        }
        ui.add_enabled_ui(self.upscale != Upscale::Native, |ui| {
            ui.horizontal_wrapped(|ui| {
                ui.label(t("Preset", "畫質設定"));
                ui.selectable_value(&mut self.quality, Quality::High, t("Quality", "高畫質"));
                ui.selectable_value(&mut self.quality, Quality::Balanced, t("Balanced", "平衡"));
                ui.selectable_value(
                    &mut self.quality,
                    Quality::Performance,
                    t("Performance", "高效能"),
                );
            });
        });
        let available = supports_fsr(&state.device);
        if !available {
            self.generate = false;
            if self.upscale == Upscale::Fsr {
                self.upscale = Upscale::Spatial;
            }
        }
        ui.add_enabled_ui(available, |ui| {
            ui.checkbox(
                &mut self.generate,
                t(
                    "FSR 3.1 Frame Generation (experimental)",
                    "FSR 3.1 畫格生成（實驗功能）",
                ),
            );
        });
        if available {
            ui.weak(t("Optical flow inserts a frame between camera views. Adds latency and may ghost. Paused during editing, playback and loading.",
                "使用光流在兩個鏡頭畫面之間插入一幀，會增加延遲，邊緣或有殘影。編輯、播放及載入期間暫停。"));
        } else if info.backend == wgpu::Backend::Dx12 {
            ui.weak(t("FSR 3.1 requires shader model 6 and DXC. Install DXC or switch to Vulkan and restart.",
                "FSR 3.1 需要 Shader Model 6 和 DXC。請安裝 DXC，或切換至 Vulkan 並重新啟動。"));
        } else {
            ui.weak(t(
                "FSR 3.1 needs GPU subgroup and texture support. Try Vulkan or FSR 1.0.",
                "FSR 3.1 需要顯示卡支援子群組及紋理功能。請嘗試 Vulkan 或 FSR 1.0。",
            ));
        }
        if let Some(message) = &g.error {
            ui.colored_label(egui::Color32::YELLOW, message);
        }
        if ui.button(t("Reset graphics", "重設圖形設定")).clicked() {
            *distance = DEFAULT_DRAW_DISTANCE_M;
            *self = Default::default();
        }
    }
}

struct Pass {
    pipeline: wgpu::ComputePipeline,
    group: wgpu::BindGroup,
    size: [u32; 2],
}
impl Pass {
    fn new(
        device: &wgpu::Device,
        shader: &wgpu::ShaderModule,
        entry: &str,
        size: [u32; 2],
        resources: &[(u32, wgpu::BindingResource<'_>)],
    ) -> Self {
        let pipeline = device.create_compute_pipeline(&wgpu::ComputePipelineDescriptor {
            label: Some(entry),
            layout: None,
            module: shader,
            entry_point: Some(entry),
            compilation_options: Default::default(),
            cache: None,
        });
        let entries = resources
            .iter()
            .map(|(binding, resource)| wgpu::BindGroupEntry {
                binding: *binding,
                resource: resource.clone(),
            })
            .collect::<Vec<_>>();
        let group = device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some(entry),
            layout: &pipeline.get_bind_group_layout(0),
            entries: &entries,
        });
        Self {
            pipeline,
            group,
            size,
        }
    }
    fn run(&self, encoder: &mut wgpu::CommandEncoder) {
        let mut pass = encoder.begin_compute_pass(&Default::default());
        pass.set_pipeline(&self.pipeline);
        pass.set_bind_group(0, &self.group, &[]);
        pass.dispatch_workgroups(self.size[0].div_ceil(8), self.size[1].div_ceil(8), 1);
    }
}

fn texture(
    device: &wgpu::Device,
    size: [u32; 2],
    format: wgpu::TextureFormat,
) -> wgpu::TextureView {
    device
        .create_texture(&wgpu::TextureDescriptor {
            label: Some("Studio display pass"),
            size: wgpu::Extent3d {
                width: size[0],
                height: size[1],
                depth_or_array_layers: 1,
            },
            mip_level_count: 1,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format,
            usage: wgpu::TextureUsages::RENDER_ATTACHMENT
                | wgpu::TextureUsages::STORAGE_BINDING
                | wgpu::TextureUsages::TEXTURE_BINDING
                | wgpu::TextureUsages::COPY_SRC
                | wgpu::TextureUsages::COPY_DST,
            view_formats: &[],
        })
        .create_view(&Default::default())
}

fn transform(old: CameraPose, new: CameraPose, size: [u32; 2]) -> Mat4 {
    let aspect = size[0] as f64 / size[1] as f64;
    let mut delta = (new.position - old.position).as_vec3();
    delta.z = -delta.z;
    render_view_projection(&old, aspect)
        * Mat4::from_translation(delta)
        * render_view_projection(&new, aspect).inverse()
}

fn dlss_label() -> &'static str {
    if option_env!("BVE_DLSS_PRESET") == Some("M") {
        "DLSS 4.5 SR · M"
    } else {
        "NVIDIA DLSS SR"
    }
}

pub(super) fn supports_fsr(device: &wgpu::Device) -> bool {
    device
        .features()
        .contains(bve_fidelity::required_features())
        && device.limits().max_storage_textures_per_shader_stage >= 12
}

struct Temporal {
    color: wgpu::TextureView,
    depth: wgpu::TextureView,
    motion: wgpu::TextureView,
    upscale: Option<(bve_fidelity::FsrUpscaler, wgpu::TextureView, Pass)>,
    interpolate: Option<(bve_fidelity::FsrFrameGenerator, wgpu::TextureView)>,
    frame: u64,
    last: Instant,
    origin: Option<DVec3>,
}

impl Temporal {
    fn new(
        state: &RenderState,
        target: &OffscreenTarget,
        options: Options,
        size: [u32; 2],
        shader: &wgpu::ShaderModule,
        matrix: &wgpu::Buffer,
        current: &wgpu::TextureView,
    ) -> Result<(Self, Pass)> {
        use wgpu::{BindingResource::TextureView as V, TextureFormat::*};
        let d = &state.device;
        let internal = [target.width(), target.height()];
        anyhow::ensure!(
            supports_fsr(d) && internal.into_iter().all(|n| n >= 64),
            "FSR 3.1 unavailable for this device or viewport size"
        );
        let color = texture(d, internal, Rgba16Float);
        let depth = texture(d, internal, R32Float);
        let motion = texture(d, internal, Rg16Float);
        let prepare = Pass::new(
            d,
            shader,
            "prepare_fsr",
            internal,
            &[
                (0, V(target.color_view())),
                (2, V(&target.depth_view)),
                (3, matrix.as_entire_binding()),
                (5, V(&color)),
                (6, V(&depth)),
                (7, V(&motion)),
            ],
        );
        let upscale = if options.upscale == Upscale::Fsr {
            let sr = bve_fidelity::FsrUpscaler::new(d, internal, size)?;
            let linear = texture(d, size, Rgba16Float);
            let encode = Pass::new(
                d,
                shader,
                "encode_sdr",
                size,
                &[(0, V(&linear)), (1, V(current))],
            );
            Some((sr, linear, encode))
        } else {
            None
        };
        let interpolate = if options.generate {
            let fg = bve_fidelity::FsrFrameGenerator::new(d, internal, size, false)?;
            Some((fg, texture(d, size, Rgba8Unorm)))
        } else {
            None
        };
        Ok((
            Self {
                color,
                depth,
                motion,
                upscale,
                interpolate,
                frame: 0,
                last: Instant::now(),
                origin: None,
            },
            prepare,
        ))
    }

    fn apply(
        &mut self,
        mut encoder: wgpu::CommandEncoder,
        current: &wgpu::TextureView,
        pose: CameraPose,
        jitter: [f32; 2],
        reset: bool,
        generate: bool,
    ) -> Result<wgpu::CommandEncoder> {
        let delta_ms = (self.last.elapsed().as_secs_f32() * 1000.).clamp(0.1, 100.);
        self.last = Instant::now();
        if let Some((sr, out, encode)) = &mut self.upscale {
            encoder = sr.record(
                encoder,
                &bve_fidelity::FsrUpscaleInputs {
                    color: self.color.texture(),
                    depth: self.depth.texture(),
                    motion_vectors: self.motion.texture(),
                    output: out.texture(),
                    motion_vector_scale: [1.; 2],
                    jitter,
                    sharpness: 0.25,
                    delta_ms,
                    near: pose.near as f32,
                    far: pose.far as f32,
                    fov_y: pose.fov_y as f32,
                    reset,
                },
            )?;
            encode.run(&mut encoder);
        }
        if !generate {
            self.origin = None;
        } else if let Some((fg, out)) = &mut self.interpolate {
            let reset = reset || self.origin.is_none();
            if reset {
                self.origin = Some(pose.position);
            }
            let right_handed =
                |v: DVec3| glam::vec3(v.x as f32, v.y as f32, -v.z as f32).to_array();
            encoder = fg.record(
                encoder,
                &bve_fidelity::FsrGenerateInputs {
                    color: current.texture(),
                    hudless: None,
                    depth: self.depth.texture(),
                    motion_vectors: self.motion.texture(),
                    output: out.texture(),
                    motion_vector_scale: [1.; 2],
                    jitter,
                    delta_ms,
                    near: pose.near as f32,
                    far: pose.far as f32,
                    fov_y: pose.fov_y as f32,
                    camera_position: right_handed(
                        pose.position - self.origin.unwrap_or(pose.position),
                    ),
                    camera_axes: [pose.up, pose.right, pose.forward].map(right_handed),
                    frame_id: self.frame,
                    reset,
                    debug_view: false,
                },
            )?;
        }
        self.frame = self.frame.wrapping_add(1);
        Ok(encoder)
    }
}

struct Chain {
    options: Options,
    current: wgpu::TextureView,
    temporal: Option<Temporal>,
    eligible: bool,
    settle: u8,
    view: wgpu::TextureView,
    matrix: wgpu::Buffer,
    passes: Vec<Pass>,
    previous: Option<CameraPose>,
    generated: bool,
    #[cfg(all(
        feature = "dlss",
        target_arch = "x86_64",
        any(target_os = "windows", target_os = "linux")
    ))]
    dlss: Option<ngx::Session>,
}
#[derive(Default)]
pub(super) struct Viewport {
    chain: Option<Chain>,
    key: Option<(Options, [u32; 2], u64)>,
    pub(super) error: Option<String>,
    #[cfg(all(
        feature = "dlss",
        target_arch = "x86_64",
        any(target_os = "windows", target_os = "linux")
    ))]
    pub(super) sdk: Option<ngx::Sdk>,
}
impl Viewport {
    #[cfg(test)]
    pub(super) fn generated(&self) -> bool {
        self.chain.as_ref().is_some_and(|c| c.generated)
    }
    pub(super) fn active(&self) -> bool {
        self.chain.is_some()
    }
    // Keep the current textures while dragging a dock splitter. Rebuild
    // temporal pipelines once on release instead of for each pixel moved.
    pub(super) fn during_drag(&self, size: [u32; 2], dragging: bool) -> [u32; 2] {
        match self.key {
            Some((options, old, _))
                if dragging
                    && (options.generate
                        || matches!(options.upscale, Upscale::Fsr | Upscale::Dlss)) =>
            {
                old
            }
            _ => size,
        }
    }
    pub(super) fn reset(&mut self) {
        self.key = None;
        self.chain = None;
    }
    pub(super) fn available(&self) -> bool {
        #[cfg(all(
            feature = "dlss",
            target_arch = "x86_64",
            any(target_os = "windows", target_os = "linux")
        ))]
        {
            self.sdk.is_some()
        }
        #[cfg(not(all(
            feature = "dlss",
            target_arch = "x86_64",
            any(target_os = "windows", target_os = "linux")
        )))]
        {
            false
        }
    }
    pub(super) fn prepare(
        &mut self,
        state: &RenderState,
        renderer: &mut RouteRenderer,
        mut options: Options,
        size: [u32; 2],
    ) -> bool {
        if self.key == Some((options, size, renderer.target_generation())) {
            return false;
        }
        self.chain = None;
        self.key = Some((options, size, renderer.target_generation()));
        self.error = None;
        if !supports_fsr(&state.device) && (options.upscale == Upscale::Fsr || options.generate) {
            self.error = Some("FSR 3.1 unavailable · 請檢查圖形設定 / Check Graphics".into());
            if options.upscale == Upscale::Fsr {
                options.upscale = Upscale::Spatial;
            }
            options.generate = false;
        }
        if options.upscale == Upscale::Dlss && !self.available() {
            self.error = Some("DLSS unavailable · 原生 / Native".into());
            options = Options::default();
        }
        #[cfg(all(
            feature = "dlss",
            target_arch = "x86_64",
            any(target_os = "windows", target_os = "linux")
        ))]
        let dlss = if options.upscale == Upscale::Dlss {
            match self
                .sdk
                .as_ref()
                .context("NGX")
                .and_then(|sdk| ngx::Session::new(sdk, state, size, options.quality))
            {
                Ok(s) => Some(s),
                Err(e) => {
                    self.error = Some(format!("DLSS → Native · {e}"));
                    options = Options::default();
                    None
                }
            }
        } else {
            None
        };
        let internal = options.size(size);
        #[cfg(all(
            feature = "dlss",
            target_arch = "x86_64",
            any(target_os = "windows", target_os = "linux")
        ))]
        let internal = dlss.as_ref().map_or(internal, ngx::Session::size);
        renderer.ensure_target(internal[0], internal[1]);
        renderer.invalidate_view();
        if let Some(key) = &mut self.key {
            key.2 = renderer.target_generation();
        }
        if options.upscale == Upscale::Native && !options.generate {
            return true;
        }
        let Some(target) = renderer.target() else {
            return true;
        };
        let device = &state.device;
        let shader = device.create_shader_module(wgpu::ShaderModuleDescriptor {
            label: Some("Studio viewport"),
            source: wgpu::ShaderSource::Wgsl(include_str!("viewport.wgsl").into()),
        });
        let matrix = device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("camera reprojection"),
            size: 64,
            usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });
        let mut passes = Vec::new();
        let mut view = gamma(target);
        use wgpu::BindingResource::TextureView as V;
        let image = |extent| texture(device, extent, wgpu::TextureFormat::Rgba8Unorm);
        if options.upscale == Upscale::Spatial {
            for entry in ["easu", "rcas"] {
                let out = image(size);
                passes.push(Pass::new(
                    device,
                    &shader,
                    entry,
                    size,
                    &[(0, V(&view)), (1, V(&out))],
                ));
                view = out;
            }
        }
        #[cfg(all(
            feature = "dlss",
            target_arch = "x86_64",
            any(target_os = "windows", target_os = "linux")
        ))]
        if let Some(session) = &dlss {
            view = image(size);
            passes.push(Pass::new(
                device,
                &shader,
                "motion",
                internal,
                &[
                    (2, V(&target.depth_view)),
                    (3, matrix.as_entire_binding()),
                    (4, V(&session.motion)),
                ],
            ));
        }
        if matches!(options.upscale, Upscale::Fsr | Upscale::Native) {
            view = image(size);
        }
        let temporal = if options.upscale == Upscale::Fsr || options.generate {
            match Temporal::new(state, target, options, size, &shader, &matrix, &view) {
                Ok((temporal, prepare)) => {
                    passes.push(prepare);
                    Some(temporal)
                }
                Err(e) => {
                    self.fallback(renderer, format!("FSR → Native · {e}"));
                    return true;
                }
            }
        } else {
            None
        };
        self.chain = Some(Chain {
            options,
            current: view.clone(),
            view: if options.generate { image(size) } else { view },
            temporal,
            eligible: false,
            settle: 0,
            matrix,
            passes,
            previous: None,
            generated: false,
            #[cfg(all(
                feature = "dlss",
                target_arch = "x86_64",
                any(target_os = "windows", target_os = "linux")
            ))]
            dlss,
        });
        true
    }
    fn fallback(&mut self, renderer: &mut RouteRenderer, message: String) {
        logging::record(Level::Warn, "gpu", &message);
        self.error = Some(message);
        self.chain = None;
        if let Some((_, size, generation)) = &mut self.key {
            renderer.ensure_target(size[0], size[1]);
            renderer.invalidate_view();
            *generation = renderer.target_generation();
        }
    }

    pub(super) fn view(&self, target: &OffscreenTarget) -> wgpu::TextureView {
        self.chain
            .as_ref()
            .map_or_else(|| gamma(target), |p| p.view.clone())
    }

    pub(super) fn draw(
        &mut self,
        state: &RenderState,
        renderer: &mut RouteRenderer,
        input: &FrameInput<'_>,
        continuous: bool,
        can_generate: bool,
    ) -> Option<FrameStats> {
        let ordinary = |renderer: &mut RouteRenderer| {
            if continuous {
                Some(renderer.render(input))
            } else {
                renderer.paused_frame(input)
            }
        };
        let Some(chain) = &mut self.chain else {
            return ordinary(renderer);
        };
        match chain.render(state, renderer, input, continuous, can_generate) {
            Ok(stats) => stats,
            Err(e) => {
                self.fallback(renderer, format!("GPU → Native · {e:#}"));
                Some(renderer.render(input))
            }
        }
    }
}

fn copy(encoder: &mut wgpu::CommandEncoder, src: &wgpu::Texture, dst: &wgpu::TextureView) {
    encoder.copy_texture_to_texture(
        src.as_image_copy(),
        dst.texture().as_image_copy(),
        src.size(),
    );
}

impl Chain {
    fn render(
        &mut self,
        state: &RenderState,
        renderer: &mut RouteRenderer,
        input: &FrameInput<'_>,
        continuous: bool,
        can_generate: bool,
    ) -> Result<Option<FrameStats>> {
        let options = self.options;
        let pose = *input.pose;
        let old = self.previous;
        let cut = old.is_none_or(|p| {
            p.position.distance(pose.position) > 10.
                || p.forward.dot(pose.forward) < 0.9
                || p.up.dot(pose.up) < 0.9
                || p.near != pose.near
                || p.far != pose.far
                || p.fov_y != pose.fov_y
        });
        // Present the second real frame on the repaint following its midpoint.
        // Never hold back a camera cut, edit, or streaming update.
        if std::mem::take(&mut self.generated) && can_generate && !cut {
            let mut encoder = state.device.create_command_encoder(&Default::default());
            copy(&mut encoder, self.current.texture(), &self.view);
            state.queue.submit([encoder.finish()]);
            return Ok(None);
        }
        let jitter = self
            .temporal
            .as_ref()
            .and_then(|t| t.upscale.as_ref().map(|(s, _, _)| s.jitter(t.frame)))
            .unwrap_or_default();
        #[cfg(all(
            feature = "dlss",
            target_arch = "x86_64",
            any(target_os = "windows", target_os = "linux")
        ))]
        let jitter = self.dlss.as_mut().map_or(jitter, ngx::Session::next_jitter);
        // A paused view still needs a short sequence of real samples to
        // resolve thin wires. Stop accumulating once the view has settled.
        if old != Some(pose) && matches!(options.upscale, Upscale::Dlss | Upscale::Fsr) {
            self.settle = 8;
        } else if self.settle > 0 && !continuous {
            self.settle -= 1;
            renderer.invalidate_view();
        }
        renderer.jitter = jitter;
        let stats = if continuous {
            Some(renderer.render(input))
        } else {
            renderer.paused_frame(input)
        };
        renderer.jitter = [0.; 2];
        if stats.is_none() {
            return Ok(None);
        }
        let target = renderer.target().context("missing frame target")?;
        let size = [target.width(), target.height()];
        let matrix = transform(old.unwrap_or(pose), pose, size);
        state.queue.write_buffer(
            &self.matrix,
            0,
            bytemuck::cast_slice(&matrix.to_cols_array()),
        );
        let mut encoder = state.device.create_command_encoder(&Default::default());
        for pass in &self.passes {
            pass.run(&mut encoder);
        }
        if options.upscale == Upscale::Native {
            copy(&mut encoder, target.color_texture(), &self.current);
        }
        #[cfg(all(
            feature = "dlss",
            target_arch = "x86_64",
            any(target_os = "windows", target_os = "linux")
        ))]
        if let Some(session) = &mut self.dlss {
            session.render(state, encoder, target, &self.current, cut)?;
            if !options.generate {
                self.previous = Some(pose);
                return Ok(stats);
            }
            encoder = state.device.create_command_encoder(&Default::default());
        }
        if let Some(t) = &mut self.temporal {
            encoder = t.apply(encoder, &self.current, pose, jitter, cut, can_generate)?;
            if let Some((_, midpoint)) = &t.interpolate {
                self.generated = can_generate && self.eligible && !cut && old != Some(pose);
                let from = if self.generated {
                    midpoint
                } else {
                    &self.current
                };
                copy(&mut encoder, from.texture(), &self.view);
            }
        }
        state.queue.submit([encoder.finish()]);
        self.previous = Some(pose);
        self.eligible = can_generate;
        Ok(stats)
    }
}

fn gamma(target: &OffscreenTarget) -> wgpu::TextureView {
    target
        .color_texture()
        .create_view(&wgpu::TextureViewDescriptor {
            format: Some(wgpu::TextureFormat::Rgba8Unorm),
            ..Default::default()
        })
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn temporal_resize_is_deferred_until_release() {
        let mut viewport = Viewport::default();
        for upscale in [Upscale::Fsr, Upscale::Dlss] {
            viewport.key = Some((
                Options {
                    upscale,
                    ..Default::default()
                },
                [1911, 1236],
                1,
            ));
            assert_eq!(viewport.during_drag([800, 600], true), [1911, 1236]);
            assert_eq!(viewport.during_drag([800, 600], false), [800, 600]);
        }
        viewport.reset();
        assert_eq!(viewport.during_drag([800, 600], true), [800, 600]);
    }
    #[test]
    fn quality_rounding_and_legacy_defaults() -> Result<()> {
        let mut p: Options = serde_json::from_str("{}")?;
        assert_eq!(p, Options::default());
        assert_eq!(p.size([1920, 1080]), [1920, 1080]);
        p.upscale = Upscale::Fsr;
        assert_eq!(p.size([1920, 1080]), [1280, 720]);
        p.quality = Quality::Performance;
        assert_eq!(p.size([1, 901]), [1, 451]);
        assert_eq!(
            serde_json::from_str::<Options>(&serde_json::to_string(&p)?)?,
            p
        );
        Ok(())
    }
}
