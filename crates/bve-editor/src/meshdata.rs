//! GPU-facing vertex and pipeline-key types shared by the asset loader,
//! procedural geometry, and the renderer.
//!
//! Asset vertices are converted from openBVE's native left-handed coordinates
//! to `wgpu` right-handed coordinates exactly once, when the CPU mesh is
//! prepared: `pos_rh = [x, y, -z]`, `normal_rh = [nx, ny, -nz]`, and triangle
//! winding `[i0, i1, i2] -> [i0, i2, i1]`. All placement transforms remain
//! `f64` and are converted to camera-relative `f32` per frame in the renderer.

use bytemuck::{Pod, Zeroable};

/// A vertex uploaded to the mesh vertex buffer, in already-converted
/// right-handed coordinates.
#[repr(C)]
#[derive(Clone, Copy, Debug, Default, Pod, Zeroable)]
pub struct GpuVertex {
    /// Right-handed local position (`[x, y, -z]` of the native vertex).
    pub position: [f32; 3],
    /// Right-handed local normal (`[nx, ny, -nz]`).
    pub normal: [f32; 3],
    /// openBVE texture coordinate, `v` down (matching wgpu's top-left origin).
    pub uv: [f32; 2],
}

impl GpuVertex {
    /// Byte size of one vertex.
    pub const SIZE: u64 = std::mem::size_of::<Self>() as u64;
}

/// Material family selecting the WGSL fragment behaviour and blend state.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum PipelineClass {
    /// Untextured, fully opaque, depth-writing.
    Opaque,
    /// Textured opaque geometry with `alpha < 0.5` discard, depth-writing.
    Cutout,
    /// Translucent normal alpha blending, depth-tested without depth writes.
    AlphaBlend,
    /// Additive glow blending, depth-tested without depth writes.
    Additive,
}

/// Whether a draw range contains single-sided or double-sided (`AddFace2`)
/// triangles.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum FaceMode {
    /// `CullMode::Back` (`FrontFace::Ccw` after handedness conversion).
    Single,
    /// `CullMode::None` for `AddFace2`.
    Double,
}

/// Complete pipeline key for one instanced draw batch.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct PipelineKey {
    /// Material family.
    pub class: PipelineClass,
    /// Face culling mode.
    pub face: FaceMode,
}

impl PipelineKey {
    /// Creates a pipeline key.
    #[must_use]
    pub const fn new(class: PipelineClass, face: FaceMode) -> Self {
        Self { class, face }
    }

    /// Returns whether this key uses the translucent pass (alpha blend or
    /// additive), which is sorted after opaque geometry.
    #[must_use]
    pub const fn is_translucent(self) -> bool {
        matches!(
            self.class,
            PipelineClass::AlphaBlend | PipelineClass::Additive
        )
    }
}

/// A decoded material prepared for GPU upload.
#[derive(Clone, Debug)]
pub struct RenderMaterial {
    /// Diffuse RGBA, converted to linear-ish float factors from the authored
    /// sRGB bytes (values are simply divided by 255; textures handle their own
    /// sRGB decode).
    pub diffuse: [f32; 4],
    /// Lighting-independent emissive RGB factor.
    pub emissive: [f32; 3],
    /// Material family used to choose the pipeline.
    pub class: PipelineClass,
}

impl Default for RenderMaterial {
    fn default() -> Self {
        Self {
            diffuse: [1.0, 1.0, 1.0, 1.0],
            emissive: [0.0, 0.0, 0.0],
            class: PipelineClass::Opaque,
        }
    }
}

/// CPU triangle source for a procedural mesh, in native left-handed `f64`
/// coordinates. Used for exact ray picking.
#[derive(Clone, Debug, Default)]
pub struct ProcMeshTriangles {
    /// Native local vertex positions.
    pub positions: Vec<glam::DVec3>,
    /// Native triangle indices; both sides are accepted by the picker.
    pub triangles: Vec<[u32; 3]>,
}
