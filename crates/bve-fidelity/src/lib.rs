//! Single-threaded FSR 3.1 port for Studio, adapted from bevy_framegen.
//! See LICENSE and THIRD_PARTY_LICENSES.md. Keep contexts on the GUI thread.
mod textures;
#[derive(Debug, thiserror::Error)]
pub enum FrameGenError {
    #[error("{what}: {message}")]
    Fsr { what: &'static str, message: String },
    #[error("Missing GPU features: {0:?}")]
    MissingFeatures(wgpu::Features),
    #[error("FSR command list unavailable")]
    MissingEncoder,
}
mod backend;
mod frame_generation;
mod upscaler;

pub use frame_generation::{FsrFrameGenerator, FsrGenerateInputs};
pub use upscaler::{FsrUpscaleInputs, FsrUpscaler};

use std::cell::RefCell;
use std::rc::Rc;

use sp_fidelity::error::FfxErrorCode;
use sp_fidelity::interface::FfxInterfaceRef;

use backend::FfxWgpuBackend;

/// The wgpu features FSR needs.
///
/// On DirectX 12, subgroup operations need the DXC shader compiler.
pub fn required_features() -> wgpu::Features {
    use wgpu::Features as F;
    // Wave operations; typed storage beyond WebGPU's core formats; `InterlockedMin` on a texture;
    // the Lanczos lookup table; linear sampling of 32-bit floats.
    F::SUBGROUP
        | F::TEXTURE_ADAPTER_SPECIFIC_FORMAT_FEATURES
        | F::TEXTURE_ATOMIC
        | F::TEXTURE_FORMAT_16BIT_NORM
        | F::FLOAT32_FILTERABLE
}

type Backend = Rc<RefCell<FfxWgpuBackend>>;

/// A backend of its own for one effect.
fn new_backend(device: &wgpu::Device) -> (Backend, FfxInterfaceRef) {
    backend::ffx_get_interface_wgpu(device)
}

fn ffx(what: &'static str) -> impl Fn(FfxErrorCode) -> FrameGenError {
    move |code| FrameGenError::Fsr {
        what,
        message: format!("error {:#010x}", code as u32),
    }
}

/// Creates something on `device`, which may not be able to.
fn create<T>(
    device: &wgpu::Device,
    what: &'static str,
    create: impl FnOnce() -> Result<T, FrameGenError>,
) -> Result<T, FrameGenError> {
    use wgpu::ErrorFilter::{Internal, OutOfMemory, Validation};
    let mut scopes =
        [Validation, OutOfMemory, Internal].map(|filter| device.push_error_scope(filter));
    // The last one pushed has to be the first one popped, also if this panics.
    scopes.reverse();
    let created = create();
    let mut error = None;
    for scope in scopes {
        error = backend::resolved(scope.pop()).or(error);
    }
    match error {
        // What went wrong first says more than what came of it.
        Some(error) => Err(FrameGenError::Fsr {
            what,
            message: error.to_string(),
        }),
        None => created,
    }
}

/// The error that stopped the jobs recorded since the last call, which dispatching does not report.
fn check_jobs(backend: &Backend, what: &'static str) -> Result<(), FrameGenError> {
    match backend.borrow_mut().take_job_error() {
        None => Ok(()),
        Some(error) => Err(FrameGenError::Fsr {
            what,
            message: error.message,
        }),
    }
}

/// Fails if `device` lacks one of the [`required_features`].
fn check_features(device: &wgpu::Device) -> Result<(), FrameGenError> {
    let missing = required_features() - device.features();
    if missing.is_empty() {
        Ok(())
    } else {
        Err(FrameGenError::MissingFeatures(missing))
    }
}

/// Enable effects only on adapters with the complete storage and wave support.
/// Other devices keep the spatial and native paths.
pub fn configure(adapter: &wgpu::Adapter, desc: &mut wgpu::DeviceDescriptor<'_>) {
    let limits = adapter.limits();
    if adapter.features().contains(required_features())
        && limits.max_storage_textures_per_shader_stage >= 12
    {
        desc.required_features |= required_features();
        desc.required_limits.max_storage_textures_per_shader_stage =
            limits.max_storage_textures_per_shader_stage.min(16);
        desc.required_limits.max_storage_buffers_per_shader_stage =
            limits.max_storage_buffers_per_shader_stage.min(16);
        desc.required_limits.max_sampled_textures_per_shader_stage =
            limits.max_sampled_textures_per_shader_stage.min(32);
    }
}
