//! Two-level `f64` CPU ray picking.
//!
//! A BVH is built over one conservative world-space AABB per placement (asset
//! instance or procedural marker). `Bvh::raycast_filtered` visits candidates
//! near-to-far and prunes using the best exact hit; each candidate is refined
//! with Möller–Trumbore triangle intersection in **native openBVE left-handed
//! local coordinates**, after transforming the `f64` world ray by the inverse
//! of the placement (and animated part) transform. No `f32` values participate
//! in picking, so 45 km+ targets remain accurate.

use std::time::Instant;

use glam::{DMat4, DVec3};

use crate::asset::{AssetKey, AssetLibrary};
use crate::bvh::{Bvh, BvhStats};
use crate::geom::{Aabb, Ray};
use crate::meshdata::PipelineClass;
use crate::procedural::{
    procedural_bounds, procedural_mesh, ProceduralMeshKind, ProceduralVisibility,
};
use crate::scene::{EntityId, RouteScene, VisibilitySettings};

/// Result of a successful pick.
#[derive(Clone, Debug)]
pub struct PickResult {
    /// Picked entity.
    pub entity: EntityId,
    /// Distance along the ray in metres.
    pub distance: f64,
    /// World-space hit point in native openBVE coordinates.
    pub point: DVec3,
    /// World-space hit normal (native LH; not currently used by inspector but
    /// available to future gizmos).
    pub normal: Option<DVec3>,
    /// Which kind of geometry produced the hit.
    pub hit_kind: PickHitKind,
    /// Name of the asset mesh that produced the hit, when applicable.
    pub source: Option<String>,
}

/// Geometry category of a pick hit.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PickHitKind {
    /// An asset mesh instance (static mesh or preview animated part).
    Asset,
    /// A procedural marker (beacon, signal, gate, stop/limit/station marker).
    Marker,
    /// The procedural rail ribbon fallback/overlay.
    RailFallback,
}

#[derive(Clone, Debug)]
enum PickGeometry {
    Asset { key: AssetKey },
    Procedural { kind: ProceduralMeshKind },
}

#[derive(Clone, Debug)]
struct PickShape {
    entity: EntityId,
    world: DMat4,
    geometry: PickGeometry,
}

/// BVH-backed pick index over all placements and procedural overlays.
#[derive(Clone, Debug)]
pub struct PickIndex {
    bvh: Bvh,
    shapes: Vec<PickShape>,
    build_ms: f64,
}

impl PickIndex {
    /// Builds the index from the current scene, loaded assets, and procedural
    /// geometry. Visibility is applied at query time, so toggling layers does
    /// not require a rebuild.
    #[must_use]
    pub fn build(scene: &RouteScene, library: &AssetLibrary) -> Self {
        let mut index = Self {
            bvh: Bvh::default(),
            shapes: Vec::new(),
            build_ms: 0.,
        };
        index.refit(scene, library);
        index
    }

    pub(crate) fn refit(&mut self, scene: &RouteScene, library: &AssetLibrary) {
        let started = Instant::now();
        let shapes = &mut self.shapes;
        shapes.clear();
        let mut bounds = Vec::with_capacity(shapes.capacity());

        for placement in &scene.placements {
            let Some(asset) = library.get(&placement.asset) else {
                continue;
            };
            let aabb = asset.local_bounds().transformed(placement.world);
            if aabb.is_empty() {
                continue;
            }
            shapes.push(PickShape {
                entity: placement.entity,
                world: placement.world,
                geometry: PickGeometry::Asset {
                    key: placement.asset.clone(),
                },
            });
            bounds.push(aabb);
        }
        for entity in &scene.entities {
            for instance in &entity.procedural {
                let aabb = procedural_bounds(instance.mesh).transformed(instance.world);
                if aabb.is_empty() {
                    continue;
                }
                shapes.push(PickShape {
                    entity: entity.id,
                    world: instance.world,
                    geometry: PickGeometry::Procedural {
                        kind: instance.mesh,
                    },
                });
                bounds.push(aabb);
            }
        }
        self.bvh.refit(&bounds);
        self.build_ms = started.elapsed().as_secs_f64() * 1000.;
    }

    /// Number of pickable shapes indexed.
    #[must_use]
    pub fn len(&self) -> usize {
        self.shapes.len()
    }

    /// Returns whether the index contains no shapes.
    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.shapes.is_empty()
    }

    /// BVH statistics for diagnostics.
    #[must_use]
    pub fn stats(&self) -> BvhStats {
        self.bvh.stats()
    }

    /// Build time of this index in milliseconds.
    #[must_use]
    pub fn build_ms(&self) -> f64 {
        self.build_ms
    }

    /// Casts a native-LH world-space `f64` ray and returns the nearest visible
    /// exact triangle hit.
    #[must_use]
    pub fn pick(
        &self,
        ray: &Ray,
        scene: &RouteScene,
        library: &AssetLibrary,
        visibility: &VisibilitySettings,
        max_distance: f64,
    ) -> Option<PickResult> {
        if !max_distance.is_finite() || max_distance <= 0.0 {
            return None;
        }
        // Keep the exact hit from traversal. Repeating the winning mesh's
        // triangle walk is particularly expensive for large station assemblies.
        let mut best: Option<(usize, PickExact)> = None;
        let (item, _) = self.bvh.raycast_filtered(ray, max_distance, |item| {
            let shape = self.shapes.get(item)?;
            let exact = self.exact_hit(shape, scene, library, visibility, ray)?;
            let distance = exact.distance;
            if (0.0..=max_distance).contains(&distance)
                && best.as_ref().is_none_or(|(_, old)| distance < old.distance)
            {
                best = Some((item, exact));
            }
            Some(distance)
        })?;
        let shape = self.shapes.get(item)?;
        let (winner, exact) = best?;
        debug_assert_eq!(item, winner);
        Some(PickResult {
            entity: shape.entity,
            distance: exact.distance,
            point: exact.point,
            normal: exact.normal,
            hit_kind: exact.hit_kind,
            source: exact.source,
        })
    }

    fn exact_hit(
        &self,
        shape: &PickShape,
        scene: &RouteScene,
        library: &AssetLibrary,
        visibility: &VisibilitySettings,
        ray: &Ray,
    ) -> Option<PickExact> {
        let entity = scene.entities.get(shape.entity)?;
        if !visibility.layers.is_visible(entity.layer) {
            return None;
        }
        match &shape.geometry {
            PickGeometry::Asset { key } => {
                let asset = library.get(key)?;
                let (distance, point, normal, source) = hit_asset(asset, shape.world, ray)?;
                Some(PickExact {
                    distance,
                    point,
                    normal,
                    hit_kind: PickHitKind::Asset,
                    source,
                })
            }
            PickGeometry::Procedural { kind } => {
                // Rail ribbons are only pickable when visible: fallback when
                // no custom geometry is loaded, or when the overlay toggle is
                // on. Other procedural markers are always on when their layer
                // is visible.
                if *kind == ProceduralMeshKind::RailRibbon && !visibility.procedural_rails_overlay {
                    let custom_ready = entity
                        .asset
                        .as_ref()
                        .and_then(|asset| asset.key.as_ref())
                        .is_some_and(|key| library.has_geometry(key));
                    if custom_ready {
                        return None;
                    }
                }
                let data = procedural_mesh(*kind);
                let local = local_ray(shape.world, ray)?;
                let (distance, point, normal) = hit_triangles(
                    &data.native_positions,
                    &data.native_triangles,
                    &local,
                    shape.world,
                )?;
                let hit_kind = if *kind == ProceduralMeshKind::RailRibbon {
                    PickHitKind::RailFallback
                } else {
                    PickHitKind::Marker
                };
                Some(PickExact {
                    distance,
                    point,
                    normal,
                    hit_kind,
                    source: Some(kind.label().to_owned()),
                })
            }
        }
    }
}

struct PickExact {
    distance: f64,
    point: DVec3,
    normal: Option<DVec3>,
    hit_kind: PickHitKind,
    source: Option<String>,
}

fn local_ray(world: DMat4, ray: &Ray) -> Option<Ray> {
    let inverse = world.inverse();
    if !inverse.is_finite() {
        return None;
    }
    let origin = inverse.transform_point3(ray.origin);
    let direction = inverse.transform_vector3(ray.direction);
    Ray::new(origin, direction)
}

fn hit_asset(
    asset: &crate::asset::LoadedAsset,
    world: DMat4,
    ray: &Ray,
) -> Option<(f64, DVec3, Option<DVec3>, Option<String>)> {
    let mut best: Option<(f64, DVec3, Option<DVec3>, Option<String>)> = None;
    for part in &asset.parts {
        let part_world = world * part.local;
        let Some(local) = local_ray(part_world, ray) else {
            continue;
        };
        for submesh in &part.submeshes {
            if !submesh.is_drawable() {
                continue;
            }
            if submesh.native_triangles.len() >= 8 {
                let mut bounds = submesh.bounds;
                // Match the triangle edge tolerance for coplanar/sliver meshes.
                let margin = bounds.size().abs() * 4e-9 + DVec3::splat(1e-8);
                bounds.min -= margin;
                bounds.max += margin;
                if bounds.intersects_ray(&local, 0., f64::INFINITY).is_none() {
                    continue;
                }
            }
            let Some((distance, point, normal)) = hit_triangles(
                &submesh.native_positions,
                &submesh.native_triangles,
                &local,
                part_world,
            ) else {
                continue;
            };
            if best
                .as_ref()
                .is_some_and(|(current, ..)| distance >= *current)
            {
                continue;
            }
            best = Some((
                distance,
                point,
                normal,
                Some(submesh.source_path.display().to_string()),
            ));
        }
    }
    best
}

/// Exact Möller–Trumbore intersection over native local triangles. Returns
/// `(distance, world_point, world_normal)`; both triangle sides are accepted
/// because ray picking must work from either side of an `AddFace2` mesh too.
pub(crate) fn hit_triangles(
    positions: &[DVec3],
    triangles: &[[u32; 3]],
    local_ray: &Ray,
    world: DMat4,
) -> Option<(f64, DVec3, Option<DVec3>)> {
    let mut best: Option<(f64, DVec3)> = None;
    for triangle in triangles {
        let (Some(&ia), Some(&ib), Some(&ic)) =
            (triangle.first(), triangle.get(1), triangle.get(2))
        else {
            continue;
        };
        let (Some(a), Some(b), Some(c)) = (
            positions.get(ia as usize).copied(),
            positions.get(ib as usize).copied(),
            positions.get(ic as usize).copied(),
        ) else {
            continue;
        };
        let edge1 = b - a;
        let edge2 = c - a;
        let pvec = local_ray.direction.cross(edge2);
        let determinant = edge1.dot(pvec);
        if determinant.abs() < 1.0e-12 {
            continue;
        }
        let inverse = 1.0 / determinant;
        let tvec = local_ray.origin - a;
        let u = tvec.dot(pvec) * inverse;
        if !(-1.0e-9..=1.0 + 1.0e-9).contains(&u) {
            continue;
        }
        let qvec = tvec.cross(edge1);
        let v = local_ray.direction.dot(qvec) * inverse;
        if v < -1.0e-9 || u + v > 1.0 + 1.0e-9 {
            continue;
        }
        let distance = edge2.dot(qvec) * inverse;
        if distance < 0.0 || !distance.is_finite() {
            continue;
        }
        if best.as_ref().is_none_or(|(current, _)| distance < *current) {
            let normal = edge1.cross(edge2);
            best = Some((distance, normal.normalize_or_zero()));
        }
    }
    let (distance, normal_local) = best?;
    let world_point = world.transform_point3(local_ray.point_at(distance));
    // Ray::new normalizes in local space. Chord fitting scales Z, so local
    // distances cannot be compared across placements or to the world BVH.
    let world_distance = world
        .transform_vector3(local_ray.direction * distance)
        .length();
    let world_normal = world
        .inverse()
        .transpose()
        .transform_vector3(normal_local)
        .try_normalize();
    Some((world_distance, world_point, world_normal))
}

#[test]
fn chord_scale_preserves_world_pick_distance_and_normal() -> anyhow::Result<()> {
    let world = DMat4::from_scale(DVec3::new(1.0, 1.0, 1.2));
    let ray = Ray::new(DVec3::ZERO, DVec3::Z).ok_or_else(|| anyhow::anyhow!("world ray"))?;
    let local = local_ray(world, &ray).ok_or_else(|| anyhow::anyhow!("local ray"))?;
    let (distance, point, normal) = hit_triangles(
        &[
            DVec3::new(-1.0, -1.0, 24.0),
            DVec3::new(1.0, -1.0, 26.0),
            DVec3::new(0.0, 1.0, 25.0),
        ],
        &[[0, 1, 2]],
        &local,
        world,
    )
    .ok_or_else(|| anyhow::anyhow!("missing triangle"))?;
    assert!((distance - 30.0).abs() < 1e-10);
    assert!(point.distance(ray.point_at(distance)) < 1e-10);
    assert!(normal.is_some_and(|n| n.dot(DVec3::new(1.0, 0.0, 1.2)).abs() < 1e-10));
    Ok(())
}

/// Human-readable pick hit kind for diagnostics.
#[must_use]
pub fn hit_kind_label(kind: PickHitKind) -> &'static str {
    match kind {
        PickHitKind::Asset => "asset mesh",
        PickHitKind::Marker => "procedural marker",
        PickHitKind::RailFallback => "procedural rail ribbon",
    }
}

/// Draws a wireframe AABB as 24 line endpoints (native LH world).
#[must_use]
pub fn aabb_wireframe(bounds: Aabb) -> Vec<DVec3> {
    if bounds.is_empty() {
        return Vec::new();
    }
    let c = bounds.corners();
    let edges = [
        (0, 1),
        (2, 3),
        (4, 5),
        (6, 7),
        (0, 2),
        (1, 3),
        (4, 6),
        (5, 7),
        (0, 4),
        (1, 5),
        (2, 6),
        (3, 7),
    ];
    let mut lines = Vec::with_capacity(24);
    for (a, b) in edges {
        lines.push(c[a]);
        lines.push(c[b]);
    }
    lines
}

/// Returns whether a procedural instance belongs to the rail-fallback family.
#[must_use]
pub fn is_rail_fallback(visibility: ProceduralVisibility) -> bool {
    visibility == ProceduralVisibility::RailFallback
}

/// Returns whether a material class is translucent (used by inspector text and
/// debug overlays; the renderer has the authoritative pass split).
#[must_use]
pub fn is_translucent_class(class: PipelineClass) -> bool {
    matches!(class, PipelineClass::AlphaBlend | PipelineClass::Additive)
}
