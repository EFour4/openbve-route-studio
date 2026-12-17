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
        anyhow::ensure!(!sr.render_resolution().contains(&0), "invalid DLSS size");
        let motion = texture(
            &state.device,
            sr.render_resolution(),
            wgpu::TextureFormat::Rg32Float,
        );
        Ok(Self {
            color: texture(
                &state.device,
                sr.render_resolution(),
                wgpu::TextureFormat::Rgba8Unorm,
            ),
            sr,
            motion,
            frame: 0,
            jitter: [0.; 2],
        })
    }
    pub(super) fn size(&self) -> [u32; 2] {
        self.sr.render_resolution()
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
