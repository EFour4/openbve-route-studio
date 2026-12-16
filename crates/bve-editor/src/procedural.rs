//! Procedural 3D overlays and fallback geometry.
//!
//! The editor draws small, tinted `UnitBox` markers for beacons, signals,
//! sections, stops, limits and stations, and a two-rail ribbon as a fallback
//! (or optional overlay) wherever a route has no custom rail mesh. All geometry
//! is authored in native openBVE left-handed coordinates and converted to
//! right-handed GPU vertices once, using the same rule as asset meshes.

use glam::{DVec3, Vec2, Vec3};

use crate::geom::Aabb;
use crate::meshdata::{FaceMode, GpuVertex, PipelineClass, PipelineKey};

/// Length of the procedural rail ribbon in metres. Instances scale this along
/// the track when `Options.BlockLength` differs from 25 m.
pub const RAIL_RIBBON_LENGTH: f64 = 25.0;
/// Standard-gauge rail centre spacing in metres.
pub const RAIL_GAUGE: f64 = 1.435;

/// One built-in procedural mesh.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum ProceduralMeshKind {
    /// Unit cube centred on the origin (used for all marker overlays).
    UnitBox,
    /// Two rail profiles spanning `z = 0..RAIL_RIBBON_LENGTH`, centred on the
    /// rail origin and a standard-gauge track width.
    RailRibbon,
}

impl ProceduralMeshKind {
    /// Human-readable label used by diagnostics.
    #[must_use]
    pub const fn label(self) -> &'static str {
        match self {
            Self::UnitBox => "unit box marker",
            Self::RailRibbon => "procedural rail ribbon",
        }
    }
}

/// CPU + GPU geometry for one procedural mesh.
#[derive(Clone, Debug)]
pub struct ProceduralMeshData {
    /// Which procedural mesh this is.
    pub kind: ProceduralMeshKind,
    /// GPU vertices in right-handed local coordinates.
    pub gpu_vertices: Vec<GpuVertex>,
    /// GPU triangle indices with reversed (right-handed) winding.
    pub gpu_indices: Vec<u32>,
    /// Native left-handed vertex positions for CPU picking.
    pub native_positions: Vec<DVec3>,
    /// Native triangle indices for CPU picking.
    pub native_triangles: Vec<[u32; 3]>,
    /// Native local bounds.
    pub bounds: Aabb,
}

/// Whether a procedural instance is always drawn or only as a rail fallback.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum ProceduralVisibility {
    /// Always drawn when its layer is visible.
    Always,
    /// Drawn when custom rail geometry is missing/empty, or when the user
    /// enables the procedural-rail overlay.
    RailFallback,
}

/// One placed procedural overlay. Markers use a tinted unit cube; instance
/// transforms are native left-handed `f64` matrices.
#[derive(Clone, Debug)]
pub struct ProceduralInstance {
    /// Which base mesh to draw.
    pub mesh: ProceduralMeshKind,
    /// Pipeline family and face mode.
    pub pipeline: PipelineKey,
    /// Per-instance RGBA tint multiplied with the material diffuse color.
    pub tint: [f32; 4],
    /// Native left-handed world transform (translation/rotation/uniform or
    /// axis-aligned marker scale).
    pub world: glam::DMat4,
    /// Always-visible marker or rail fallback.
    pub visibility: ProceduralVisibility,
}

impl ProceduralInstance {
    /// Creates an always-visible opaque marker instance.
    #[must_use]
    pub fn marker(mesh: ProceduralMeshKind, world: glam::DMat4, tint: [f32; 4]) -> Self {
        Self {
            mesh,
            pipeline: PipelineKey::new(PipelineClass::Opaque, FaceMode::Single),
            tint,
            world,
            visibility: ProceduralVisibility::Always,
        }
    }

    /// Creates a double-sided translucent marker (used for section gates).
    #[must_use]
    pub fn translucent(mesh: ProceduralMeshKind, world: glam::DMat4, tint: [f32; 4]) -> Self {
        Self {
            mesh,
            pipeline: PipelineKey::new(PipelineClass::AlphaBlend, FaceMode::Double),
            tint,
            world,
            visibility: ProceduralVisibility::Always,
        }
    }

    /// Creates the procedural rail ribbon fallback for one block.
    #[must_use]
    pub fn rail_ribbon(world: glam::DMat4, tint: [f32; 4]) -> Self {
        Self {
            mesh: ProceduralMeshKind::RailRibbon,
            pipeline: PipelineKey::new(PipelineClass::Opaque, FaceMode::Single),
            tint,
            world,
            visibility: ProceduralVisibility::RailFallback,
        }
    }
}

/// Returns the built-in geometry for a procedural mesh kind.
#[must_use]
pub fn procedural_mesh(kind: ProceduralMeshKind) -> ProceduralMeshData {
    let mut builder = MeshBuilder::default();
    match kind {
        ProceduralMeshKind::UnitBox => {
            add_box(&mut builder, DVec3::ZERO, DVec3::new(1.0, 1.0, 1.0));
        }
        ProceduralMeshKind::RailRibbon => {
            let half_gauge = RAIL_GAUGE * 0.5;
            for side in [-1.0, 1.0] {
                add_box(
                    &mut builder,
                    DVec3::new(side * half_gauge, 0.07, RAIL_RIBBON_LENGTH * 0.5),
                    DVec3::new(0.075, 0.14, RAIL_RIBBON_LENGTH),
                );
            }
        }
    }
    builder.finish(kind)
}

/// Returns the native local bounds of a procedural mesh.
#[must_use]
pub fn procedural_bounds(kind: ProceduralMeshKind) -> Aabb {
    match kind {
        ProceduralMeshKind::UnitBox => Aabb::from_corners(DVec3::splat(-0.5), DVec3::splat(0.5)),
        ProceduralMeshKind::RailRibbon => Aabb::from_corners(
            DVec3::new(-RAIL_GAUGE * 0.5 - 0.0375, 0.0, 0.0),
            DVec3::new(RAIL_GAUGE * 0.5 + 0.0375, 0.14, RAIL_RIBBON_LENGTH),
        ),
    }
}

#[derive(Default)]
struct MeshBuilder {
    native_positions: Vec<DVec3>,
    native_normals: Vec<DVec3>,
    uvs: Vec<Vec2>,
    native_triangles: Vec<[u32; 3]>,
}

impl MeshBuilder {
    fn finish(self, kind: ProceduralMeshKind) -> ProceduralMeshData {
        let bounds = Aabb::from_points(self.native_positions.iter().copied());
        let mut gpu_vertices = Vec::with_capacity(self.native_positions.len());
        for ((position, normal), uv) in self
            .native_positions
            .iter()
            .zip(self.native_normals.iter())
            .zip(self.uvs.iter())
        {
            gpu_vertices.push(GpuVertex {
                position: [position.x as f32, position.y as f32, -(position.z as f32)],
                normal: [normal.x as f32, normal.y as f32, -(normal.z as f32)],
                uv: [uv.x, uv.y],
            });
        }
        let mut gpu_indices = Vec::with_capacity(self.native_triangles.len() * 3);
        for triangle in &self.native_triangles {
            // Reverse winding after the LH -> RH reflection.
            gpu_indices.extend_from_slice(&[triangle[0], triangle[2], triangle[1]]);
        }
        ProceduralMeshData {
            kind,
            gpu_vertices,
            gpu_indices,
            native_positions: self.native_positions,
            native_triangles: self.native_triangles,
            bounds,
        }
    }
}

/// Adds an axis-aligned box with flat, outward-pointing normals and 0..1 UVs.
fn add_box(builder: &mut MeshBuilder, center: DVec3, size: DVec3) {
    let half = size * 0.5;
    // (normal, tangent u, tangent v) with u x v = normal.
    let faces = [
        (DVec3::X, DVec3::Y, DVec3::Z),
        (DVec3::NEG_X, DVec3::Z, DVec3::Y),
        (DVec3::Y, DVec3::Z, DVec3::X),
        (DVec3::NEG_Y, DVec3::X, DVec3::Z),
        (DVec3::Z, DVec3::X, DVec3::Y),
        (DVec3::NEG_Z, DVec3::Y, DVec3::X),
    ];
    for (normal, u_axis, v_axis) in faces {
        let base = u32::try_from(builder.native_positions.len()).unwrap_or(u32::MAX);
        let u_extent = u_axis.abs().dot(half);
        let v_extent = v_axis.abs().dot(half);
        let n_extent = normal.abs().dot(half);
        let center_face = center + normal * n_extent;
        let corner = |su: f64, sv: f64| -> DVec3 {
            center_face + u_axis * (su * u_extent) + v_axis * (sv * v_extent)
        };
        let corners = [
            corner(-1.0, -1.0),
            corner(1.0, -1.0),
            corner(1.0, 1.0),
            corner(-1.0, 1.0),
        ];
        let uvs = [
            Vec2::new(0.0, 1.0),
            Vec2::new(1.0, 1.0),
            Vec2::new(1.0, 0.0),
            Vec2::new(0.0, 0.0),
        ];
        for (corner, uv) in corners.into_iter().zip(uvs) {
            builder.native_positions.push(corner);
            builder.native_normals.push(normal);
            builder.uvs.push(uv);
        }
        builder
            .native_triangles
            .push([base, base.saturating_add(1), base.saturating_add(2)]);
        builder
            .native_triangles
            .push([base, base.saturating_add(2), base.saturating_add(3)]);
    }
}

/// Builds the `DMat4` for a tinted `UnitBox` marker centred at `center` in the
/// given parent frame, scaled to `size` metres.
#[must_use]
pub fn marker_box(parent: glam::DMat4, center: DVec3, size: DVec3) -> glam::DMat4 {
    parent * glam::DMat4::from_translation(center) * glam::DMat4::from_scale(size)
}

/// Helper to build a `glam::Vec3` with a uniform value; kept here to avoid
/// repeating casts at call sites.
#[must_use]
pub fn rgb(red: f32, green: f32, blue: f32) -> Vec3 {
    Vec3::new(red, green, blue)
}

#[cfg(test)]
mod tests {
    use super::{
        marker_box, procedural_bounds, procedural_mesh, ProceduralMeshKind, RAIL_RIBBON_LENGTH,
    };
    use glam::{DMat4, DVec3};

    #[test]
    fn unit_box_is_closed_and_outward_facing() {
        let mesh = procedural_mesh(ProceduralMeshKind::UnitBox);
        assert_eq!(mesh.native_positions.len(), 24);
        assert_eq!(mesh.native_triangles.len(), 12);
        assert_eq!(mesh.gpu_indices.len(), 36);
        // Check the native winding of every triangle against its authored
        // corner normals: the cross product must align with the face normal.
        for triangle in &mesh.native_triangles {
            let a = mesh.native_positions[triangle[0] as usize];
            let b = mesh.native_positions[triangle[1] as usize];
            let c = mesh.native_positions[triangle[2] as usize];
            let normal = (b - a).cross(c - a);
            assert!(normal.length() > 1e-9);
            let center = (a + b + c) / 3.0;
            assert!(
                normal.dot(center) > 0.0,
                "triangle {triangle:?} faces inward"
            );
        }
        assert_eq!(mesh.bounds, procedural_bounds(ProceduralMeshKind::UnitBox));
    }

    #[test]
    fn rail_ribbon_matches_block_length_and_gauge() {
        let mesh = procedural_mesh(ProceduralMeshKind::RailRibbon);
        let bounds = mesh.bounds;
        assert!((bounds.min.z - 0.0).abs() < 1e-12);
        assert!((bounds.max.z - RAIL_RIBBON_LENGTH).abs() < 1e-12);
        assert!(bounds.min.x < -0.7 && bounds.max.x > 0.7);
        assert_eq!(bounds, procedural_bounds(ProceduralMeshKind::RailRibbon));
        // GPU conversion mirrors Z and reverses winding.
        for gpu_triangle in mesh.gpu_indices.chunks_exact(3) {
            let a = mesh.gpu_vertices[gpu_triangle[0] as usize];
            let b = mesh.gpu_vertices[gpu_triangle[1] as usize];
            let c = mesh.gpu_vertices[gpu_triangle[2] as usize];
            let pa = DVec3::new(
                f64::from(a.position[0]),
                f64::from(a.position[1]),
                f64::from(a.position[2]),
            );
            let pb = DVec3::new(
                f64::from(b.position[0]),
                f64::from(b.position[1]),
                f64::from(b.position[2]),
            );
            let pc = DVec3::new(
                f64::from(c.position[0]),
                f64::from(c.position[1]),
                f64::from(c.position[2]),
            );
            let normal = (pb - pa).cross(pc - pa);
            let authored = mesh.gpu_vertices[gpu_triangle[0] as usize].normal;
            let authored = DVec3::new(
                f64::from(authored[0]),
                f64::from(authored[1]),
                f64::from(authored[2]),
            );
            assert!(
                normal.dot(authored) > 0.0,
                "GPU triangle winding disagrees with its vertex normal"
            );
        }
    }

    #[test]
    fn marker_box_scales_and_centers() {
        let world = marker_box(
            DMat4::IDENTITY,
            DVec3::new(0.0, 2.0, -3.0),
            DVec3::new(2.0, 4.0, 6.0),
        );
        let bounds = procedural_bounds(ProceduralMeshKind::UnitBox).transformed(world);
        assert!((bounds.min.x + 1.0).abs() < 1e-12);
        assert!((bounds.max.y - 4.0).abs() < 1e-12);
        assert!((bounds.min.z + 6.0).abs() < 1e-12);
    }
}
