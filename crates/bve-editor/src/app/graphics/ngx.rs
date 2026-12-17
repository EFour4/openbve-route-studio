//! Optional native Vulkan / NGX support, kept out of portable builds.
use super::*;
use dlss_wgpu::{
    self as dlss,
    super_resolution::{
        DlssSuperResolution as Sr, DlssSuperResolutionExposure as Exposure,
        DlssSuperResolutionRenderParameters as Params,
    },
    DlssFeatureFlags as Flags, DlssPerfQualityMode as Mode,
};
use eframe::egui_wgpu::{WgpuSetupCreateNew, WgpuSetupExisting};
pub(super) type Sdk = std::sync::Arc<std::sync::Mutex<dlss::DlssSdk>>;
const PROJECT: uuid::Uuid = uuid::Uuid::from_u128(0xe48042e7_298d_40f9_9271_9b787c91284c);
pub(in crate::app) fn setup(create: &WgpuSetupCreateNew) -> Result<(WgpuSetupExisting, Sdk)> {
    let mut support = dlss::FeatureSupport::default();
    let instance = dlss::create_instance(PROJECT, &create.instance_descriptor, &mut support)?;
    let adapter = pollster::block_on(instance.request_adapter(&wgpu::RequestAdapterOptions {
        power_preference: wgpu::PowerPreference::HighPerformance,
        ..Default::default()
    }))?;
    anyhow::ensure!(adapter.get_info().vendor == 0x10de, "DLSS requires NVIDIA");
    let mut desc = (create.device_descriptor)(&adapter);
    bve_fidelity::configure(&adapter, &mut desc);
    desc.required_limits.max_texture_dimension_2d = adapter.limits().max_texture_dimension_2d;
    let (device, queue) = dlss::request_device(PROJECT, &adapter, &desc, &mut support, None)?;
    anyhow::ensure!(
        support.super_resolution_supported,
        "DLSS unsupported by adapter/driver"
    );
    let sdk = dlss::DlssSdk::new(PROJECT, device.clone())?;
    Ok((
        WgpuSetupExisting {
            instance,
            adapter,
            device,
            queue,
        },
        sdk,
    ))
}
pub(super) struct Session {
    sr: Sr,
    internal: [u32; 2],
    color: wgpu::TextureView,
    pub(super) motion: wgpu::TextureView,
    frame: u32,
    jitter: [f32; 2],
}
impl Session {
    pub(super) fn new(
        sdk: &Sdk,
        state: &RenderState,
        size: [u32; 2],
        quality: Quality,
    ) -> Result<Self> {
        let mode = match quality {
            Quality::High => Mode::Quality,
            Quality::Balanced => Mode::Balanced,
            Quality::Performance => Mode::Performance,
        };
        let sr = Sr::new(
            size,
            mode,
            Flags::LowResolutionMotionVectors | Flags::InvertedDepth | Flags::AutoExposure,
            sdk.clone(),
            &state.device,
            &state.queue,
        )?;
        // dlss_wgpu 4 returns the *minimum* dynamic size for render_resolution().
        // Use Studio's actual preset ratio within NGX's per-axis size bounds.
        let bounds = sr.render_resolution_range();
        let mut internal = Options {
            upscale: Upscale::Dlss,
            quality,
            ..Default::default()
        }
        .size(size);
        for (i, axis) in internal.iter_mut().enumerate() {
            let (min, max) = (bounds.start()[i], bounds.end()[i]);
            anyhow::ensure!(min > 0 && min <= max, "invalid DLSS range {bounds:?}");
            *axis = (*axis).clamp(min, max);
        }
        let motion = texture(&state.device, internal, wgpu::TextureFormat::Rg32Float);
        Ok(Self {
            color: texture(&state.device, internal, wgpu::TextureFormat::Rgba8Unorm),
            internal,
            sr,
            motion,
            frame: 0,
            jitter: [0.; 2],
        })
    }
    pub(super) fn size(&self) -> [u32; 2] {
        self.internal
    }
    pub(super) fn next_jitter(&mut self) -> [f32; 2] {
        self.jitter = self.sr.suggested_jitter(self.frame, self.size());
        self.jitter
    }
    pub(super) fn render(
        &mut self,
        state: &RenderState,
        mut encoder: wgpu::CommandEncoder,
        target: &OffscreenTarget,
        out: &wgpu::TextureView,
        reset: bool,
    ) -> Result<()> {
        // NGX uses the underlying texture format. Preserve display-space SDR
        // bytes without the implicit sRGB decoding of the scene target.
        encoder.copy_texture_to_texture(
            target.color_texture().as_image_copy(),
            self.color.texture().as_image_copy(),
            target.color_texture().size(),
        );
        // NGX writes through Vulkan outside wgpu's initialization tracking.
        // Without a tracked write, sampling clears the first frame and the
        // paused-frame cache keeps presenting black until the camera moves.
        if self.frame == 0 {
            drop(encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
                label: Some("Initialize NGX output"),
                color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                    view: out,
                    depth_slice: None,
                    resolve_target: None,
                    ops: wgpu::Operations {
                        load: wgpu::LoadOp::Clear(wgpu::Color::BLACK),
                        store: wgpu::StoreOp::Store,
                    },
                })],
                ..Default::default()
            }));
        }
        let params = Params {
            color: &self.color,
            depth: &target.depth_view,
            motion_vectors: &self.motion,
            exposure: Exposure::Automatic,
            bias: None,
            dlss_output: out,
            reset,
            jitter_offset: self.jitter,
            partial_texture_size: Some(self.size()),
            motion_vector_scale: None,
        };
        let commands = self.sr.render(params, &mut encoder, &state.adapter)?;
        state.queue.submit([encoder.finish(), commands]);
        self.frame = self.frame.wrapping_add(1);
        Ok(())
    }
}
