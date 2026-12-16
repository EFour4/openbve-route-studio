//! In-editor mesh editing primitives and track-spline lofting.
//!
//! This crate operates on [`bve_formats::Mesh`] in openBVE's native
//! left-handed coordinates (`+X` right, `+Y` up, `+Z` forward) and never applies
//! renderer handedness conversion. Positions and normals are `f64`; the lofting
//! engine evaluates `bve-core` track frames in `f64` so long-route geometry
//! retains millimetre precision until the Milestone 3 GPU boundary.

#![forbid(unsafe_code)]
#![deny(clippy::unwrap_used, clippy::expect_used)]
#![warn(missing_docs)]

pub mod edit;
pub mod error;
pub mod loft;
mod subdivision;
pub use subdivision::subdivide_z;

pub use edit::{
    create_box, create_cylinder, create_plane, face_normal, flip_faces, offset_uv, project_box_uv,
    project_planar_uv, recompute_normals, rotate, scale, scale_uv, set_double_sided, set_uv,
    toggle_double_sided, translate, FaceId, ProjectionAxis, Selection, VertexId,
};
pub use error::{MeshOpError, Result};
pub use loft::{loft_blocks, loft_track_spline, LoftOptions};

/// A 2D cross-section coordinate in native openBVE local axes.
///
/// Milestone 2 uses `f64` (`glam::DVec2`) even for profile coordinates so
/// lofted geometry satisfies the workspace 64-bit precision invariant.
pub type Vec2 = glam::DVec2;

/// Native-coordinate 3D vector alias used by editing and lofting APIs.
pub type Vec3 = glam::DVec3;
