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
            ui.selectable_value(&mut self.upscale, Upscale::Fsr, "AMD FSR 1.0");
            ui.add_enabled_ui(dlss, |ui| {
                ui.selectable_value(&mut self.upscale, Upscale::Dlss, "NVIDIA DLSS SR")
                    .on_hover_text(t(
                        "Super Resolution · SDK 310.5.3 · automatic model selection",
                        "超解像度 · SDK 310.5.3 · 自動選擇模型",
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
        if self.upscale == Upscale::Dlss {
            self.generate = false;
        }
        ui.add_enabled_ui(self.upscale != Upscale::Dlss, |ui| {
            ui.checkbox(
                &mut self.generate,
                t(
                    "Frame Gen · camera reprojection (experimental)",
                    "畫格生成 · 鏡頭重投影（實驗功能）",
                ),
            );
        });
        ui.weak(t(
            "Studio reprojects every other frame during small camera moves. Edges may smear. Disabled with DLSS.",
            "鏡頭小幅移動時，工作室每隔一幀會以重投影生成畫面。邊緣或有拖影。使用 DLSS 時停用。",
        ));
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
            usage: wgpu::TextureUsages::STORAGE_BINDING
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

struct Chain {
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
    error: Option<String>,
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
    #[cfg(test)]
    pub(super) fn active(&self) -> bool {
        self.chain.is_some() && self.error.is_none()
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
        if options.generate && options.upscale != Upscale::Dlss {
            let out = image(internal);
            passes.push(Pass::new(
                device,
                &shader,
                "warp",
                internal,
                &[
                    (0, V(&view)),
                    (1, V(&out)),
                    (2, V(&target.depth_view)),
                    (3, matrix.as_entire_binding()),
                ],
            ));
            view = out;
        }
        if options.upscale == Upscale::Fsr {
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
        self.chain = Some(Chain {
            view,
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
        let (options, _, _) = self.key?;
        let target = renderer.target()?;
        let size = [target.width(), target.height()];
        let pose = *input.pose;
        let old = chain.previous;
        let generate = options.generate
            && options.upscale != Upscale::Dlss
            && can_generate
            && !chain.generated
            && old.is_some_and(|p| {
                p != pose
                    && p.position.distance(pose.position) < 0.6
                    && p.forward.dot(pose.forward) > 0.999
                    && p.up.dot(pose.up) > 0.999
                    && p.fov_y == pose.fov_y
            });
        let mut matrix = Mat4::IDENTITY;
        let stats = if generate {
            matrix = transform(old?, pose, size);
            renderer.invalidate_view();
            None
        } else {
            #[cfg(all(
                feature = "dlss",
                target_arch = "x86_64",
                any(target_os = "windows", target_os = "linux")
            ))]
            if let Some(session) = &mut chain.dlss {
                matrix = transform(old.unwrap_or(pose), pose, size);
                renderer.jitter = session.next_jitter();
            }
            let stats = ordinary(renderer);
            renderer.jitter = [0.; 2];
            stats.as_ref()?;
            chain.previous = Some(pose);
            stats
        };
        chain.generated = generate;
        state.queue.write_buffer(
            &chain.matrix,
            0,
            bytemuck::cast_slice(&matrix.to_cols_array()),
        );
        let mut encoder = state.device.create_command_encoder(&Default::default());
        for pass in &chain.passes {
            pass.run(&mut encoder);
        }
        #[cfg(all(
            feature = "dlss",
            target_arch = "x86_64",
            any(target_os = "windows", target_os = "linux")
        ))]
        if let Some(session) = &mut chain.dlss {
            let reset = old.is_none_or(|p| {
                p.position.distance(pose.position) > 10. || p.forward.dot(pose.forward) < 0.9
            });
            if let Err(e) = session.render(state, encoder, renderer.target()?, &chain.view, reset) {
                self.error = Some(format!("DLSS → Native · {e}"));
                self.sdk = None;
                self.reset();
            }
            return stats;
        }
        state.queue.submit([encoder.finish()]);
        stats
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
